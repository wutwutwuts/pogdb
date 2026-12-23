//! Minimal WebAssembly `dylink.0` dynamic-library loader for PGlite `.so`
//! side modules (`dict_snowball.so`, `pgcrypto.so`, `pg_trgm.so`, etc.).

use std::collections::HashMap;

use anyhow::{Result, anyhow};
use wasmtime::{
    Caller, Engine, Extern, ExternType, Func, Global, GlobalType, ImportType, Instance, Linker,
    Module, Mutability, Ref, Val, ValType,
};

use crate::host::HostState;

/// Memory/table requirements parsed from a `dylink.0` custom section.
#[derive(Debug, Clone, Copy, Default)]
pub struct DylinkInfo {
    pub mem_size: u32,
    pub mem_align: u32,
    pub table_size: u32,
    pub table_align: u32,
}

/// Handle to a loaded side module and its exported function table indices.
#[derive(Debug, Default)]
pub struct LoadedLib {
    pub path: String,
    pub symbols: HashMap<String, i32>,
}

/// Read an unsigned LEB128 integer from `bytes` starting at `*pos`.
fn read_uleb(bytes: &[u8], pos: &mut usize) -> Option<u32> {
    let mut result = 0u32;
    let mut shift = 0u32;
    loop {
        let b = *bytes.get(*pos)?;
        *pos += 1;
        result |= ((b & 0x7F) as u32) << shift;
        if b & 0x80 == 0 {
            return Some(result);
        }
        shift += 7;
        if shift >= 35 {
            return None;
        }
    }
}

/// Parse subsection 1 (`WASM_DYLINK_MEM_INFO`) from a side module's `dylink.0` section.
pub fn parse_dylink_info(wasm: &[u8]) -> DylinkInfo {
    let mut info = DylinkInfo::default();
    if wasm.len() < 8 || &wasm[0..4] != b"\0asm" {
        return info;
    }
    let mut pos = 8usize;
    while pos < wasm.len() {
        let id = wasm[pos];
        pos += 1;
        let Some(sec_size) = read_uleb(wasm, &mut pos) else {
            break;
        };
        let sec_end = pos.saturating_add(sec_size as usize).min(wasm.len());
        if id == 0 {
            let Some(name_len) = read_uleb(wasm, &mut pos) else {
                break;
            };
            let name_end = pos.saturating_add(name_len as usize).min(sec_end);
            if &wasm[pos..name_end] == b"dylink.0" {
                pos = name_end;
                while pos < sec_end {
                    let sub_id = wasm[pos];
                    pos += 1;
                    let Some(sub_size) = read_uleb(wasm, &mut pos) else {
                        break;
                    };
                    let sub_end = pos.saturating_add(sub_size as usize).min(sec_end);
                    if sub_id == 1 {
                        info.mem_size = read_uleb(wasm, &mut pos).unwrap_or(0);
                        info.mem_align = read_uleb(wasm, &mut pos).unwrap_or(0);
                        info.table_size = read_uleb(wasm, &mut pos).unwrap_or(0);
                        info.table_align = read_uleb(wasm, &mut pos).unwrap_or(0);
                        return info;
                    }
                    pos = sub_end;
                }
            }
        }
        pos = sec_end;
    }
    info
}

/// Load a `.so` WASM side module from `caller.data().vfs`, storing it under `dso_ptr`.
pub fn dlopen_from_vfs(caller: &mut Caller<'_, HostState>, dso_ptr: i32, path: &str) -> i32 {
    if caller.data().loaded_libs.contains_key(&dso_ptr) {
        return dso_ptr;
    }
    if let Some(&existing) = caller.data().lib_by_path.get(path) {
        return existing;
    }

    let Some(wasm_bytes) = caller.data().vfs.read_file(path).map(|b| b.to_vec()) else {
        return 0;
    };
    let Some(main_inst) = caller.data().main_instance else {
        return 0;
    };
    let Some(mem) = caller.data().memory else {
        return 0;
    };
    let Some(table) = caller.data().table else {
        return 0;
    };
    let Some(malloc) = caller.data().malloc.clone() else {
        return 0;
    };

    let info = parse_dylink_info(&wasm_bytes);
    let align = 1usize << info.mem_align.min(16);
    let alloc_size = (info.mem_size as usize).max(16) + align;
    let Ok(raw_ptr) = malloc.call(&mut *caller, (alloc_size as i32,)) else {
        return 0;
    };
    if raw_ptr == 0 {
        return 0;
    }
    let memory_base = ((raw_ptr as usize) + (align - 1)) & !(align - 1);
    {
        let data = mem.data_mut(&mut *caller);
        let end = memory_base.saturating_add(info.mem_size as usize).min(data.len());
        if memory_base < end {
            data[memory_base..end].fill(0);
        }
    }

    let table_base = if info.table_size > 0 {
        match table.grow(&mut *caller, info.table_size as u64, Ref::Func(None)) {
            Ok(base) => base as i32,
            Err(_) => return 0,
        }
    } else {
        table.size(&*caller) as i32
    };

    let engine: Engine = caller.engine().clone();
    let module = match Module::new(&engine, &wasm_bytes) {
        Ok(m) => m,
        Err(err) => {
            eprintln!("[dylink] compile failed for {path}: {err}");
            return 0;
        }
    };

    let mut linker = Linker::<HostState>::new(&engine);
    linker.allow_shadowing(true);
    // Expose host `env::invoke_*` trampolines and syscalls to side modules (e.g. `plpgsql.so`).
    let _ = crate::syscalls::register_all(&mut linker);
    // Side-module libc helpers not exported on the main instance (e.g. OpenSSL inside `pgcrypto.so`).
    let _ = linker.func_wrap("env", "sleep", |secs: u32| -> u32 {
        std::thread::sleep(std::time::Duration::from_secs(secs.min(5) as u64));
        0
    });

    // Prepare GOT / env imports required by the side module.
    let imports: Vec<ImportType<'_>> = module.imports().collect();
    let mut externs = Vec::with_capacity(imports.len());
    let mut pending_got_funcs: Vec<(String, Global)> = Vec::new();
    let mut pending_got_mems: Vec<(String, Global)> = Vec::new();
    for imp in imports {
        let mod_name = imp.module();
        let name = imp.name();
        let imp_ty = imp.ty();
        // Emscripten interposable C++ symbols may be imported and exported
        // by the same side module. Resolve them against the calling instance
        // after instantiation, including during its static constructors.
        if mod_name == "env"
            && let ExternType::Func(ft) = &imp_ty
            && matches!(module.get_export(name), Some(ExternType::Func(_)))
            && main_inst.get_export(&mut *caller, name).is_none()
        {
            let symbol = name.to_owned();
            let trampoline = Func::new(&mut *caller, ft.clone(), move |mut ctx, args, results| {
                let f = ctx.get_export(&symbol).and_then(Extern::into_func)
                    .ok_or_else(|| wasmtime::Error::msg(format!("missing side module export {symbol}")))?;
                f.call(&mut ctx, args, results)
            });
            externs.push(Extern::Func(trampoline));
            continue;
        }
        let resolved = resolve_import(
            &mut *caller,
            &main_inst,
            &linker,
            mem,
            table,
            memory_base as i32,
            table_base,
            mod_name,
            name,
            &imp_ty,
            &mut pending_got_funcs,
            &mut pending_got_mems,
        );
        match resolved {
            Ok(ext) => externs.push(ext),
            Err(err) => {
                eprintln!("[dylink] unresolved import {mod_name}::{name} for {path}: {err}");
                return 0;
            }
        }
    }

    let instance = match Instance::new(&mut *caller, &module, &externs) {
        Ok(i) => i,
        Err(err) => {
            eprintln!("[dylink] instantiate failed for {path}: {err}");
            return 0;
        }
    };

    // Collect exported functions into the shared indirect function table so `dlsym` returns indices.
    let export_names: Vec<String> = module
        .exports()
        .map(|e| e.name().to_owned())
        .collect();
    let mut symbols = HashMap::new();
    for sym in export_names {
        if let Some(func) = instance.get_func(&mut *caller, &sym)
            && let Ok(idx) = table.grow(&mut *caller, 1, Ref::Func(Some(func)))
        {
            symbols.insert(sym, idx as i32);
        }
    }

    // Back-patch self-referencing GOT.func slots (e.g. `plpgsql_parser_setup` in `plpgsql.so`).
    for (sym, g) in pending_got_funcs {
        if let Some(&idx) = symbols.get(&sym) {
            let _ = g.set(&mut *caller, Val::I32(idx));
        }
    }
    // Back-patch self-referencing GOT.mem slots (e.g. `global_engine_lock` and OpenSSL
    // tables in `pgcrypto.so`). Emscripten side-module global exports are offsets
    // relative to `__memory_base`, so add `memory_base` before running data relocs.
    for (sym, g) in pending_got_mems {
        if let Some(exported) = instance.get_global(&mut *caller, &sym) {
            if let Some(rel) = exported.get(&mut *caller).i32() {
                let _ = g.set(
                    &mut *caller,
                    Val::I32((memory_base as i32).wrapping_add(rel)),
                );
            }
        } else {
            eprintln!("[dylink] missing self GOT.mem export {sym} in {path}");
        }
    }

    if let Ok(relocs) = instance.get_typed_func::<(), ()>(&mut *caller, "__wasm_apply_data_relocs")
        && let Err(err) = relocs.call(&mut *caller, ())
    {
        eprintln!("[dylink] __wasm_apply_data_relocs failed for {path}: {err:?}");
        return 0;
    }
    if let Ok(ctors) = instance.get_typed_func::<(), ()>(&mut *caller, "__wasm_call_ctors")
        && let Err(err) = ctors.call(&mut *caller, ())
    {
        eprintln!("[dylink] __wasm_call_ctors failed for {path}: {err:?}");
        return 0;
    }

    let handle = dso_ptr;
    caller.data_mut().lib_by_path.insert(path.to_owned(), handle);
    caller.data_mut().loaded_libs.insert(
        handle,
        LoadedLib {
            path: path.to_owned(),
            symbols,
        },
    );
    handle
}

/// Look up a symbol's indirect-function-table index inside a loaded side module.
pub fn dlsym_lookup(state: &HostState, handle: i32, sym: &str) -> i32 {
    state
        .loaded_libs
        .get(&handle)
        .and_then(|lib| lib.symbols.get(sym).copied())
        .unwrap_or(0)
}

#[allow(clippy::too_many_arguments)]
fn resolve_import(
    caller: &mut Caller<'_, HostState>,
    main_inst: &Instance,
    linker: &Linker<HostState>,
    mem: wasmtime::Memory,
    table: wasmtime::Table,
    memory_base: i32,
    table_base: i32,
    mod_name: &str,
    name: &str,
    imp_ty: &ExternType,
    pending_got_funcs: &mut Vec<(String, Global)>,
    pending_got_mems: &mut Vec<(String, Global)>,
) -> Result<Extern> {
    if mod_name == "env" {
        match name {
            "memory" => return Ok(Extern::Memory(mem)),
            "__indirect_function_table" => return Ok(Extern::Table(table)),
            "__memory_base" => {
                let g = Global::new(
                    &mut *caller,
                    GlobalType::new(ValType::I32, Mutability::Const),
                    Val::I32(memory_base),
                )
                .map_err(|e| anyhow!("{e}"))?;
                return Ok(Extern::Global(g));
            }
            "__table_base" => {
                let g = Global::new(
                    &mut *caller,
                    GlobalType::new(ValType::I32, Mutability::Const),
                    Val::I32(table_base),
                )
                .map_err(|e| anyhow!("{e}"))?;
                return Ok(Extern::Global(g));
            }
            _ => {
                if let Some(ext) = main_inst.get_export(&mut *caller, name) {
                    return Ok(ext);
                }
                if let Ok(ext) = linker.get(&mut *caller, mod_name, name) {
                    return Ok(ext);
                }
                // Static libraries inside side modules (e.g. OpenSSL inside `pgcrypto.so`)
                // import POSIX/socket/syslog stubs that PGlite never invokes at runtime.
                if let ExternType::Func(ft) = imp_ty {
                    let ret_err = is_errno_stub(name);
                    let f = Func::new(&mut *caller, ft.clone(), move |_, _, results| {
                        for r in results.iter_mut() {
                            *r = match r {
                                Val::I32(_) => Val::I32(if ret_err { -1 } else { 0 }),
                                Val::I64(_) => Val::I64(if ret_err { -1 } else { 0 }),
                                Val::F32(_) => Val::F32(0),
                                Val::F64(_) => Val::F64(0),
                                _ => Val::I32(0),
                            };
                        }
                        Ok(())
                    });
                    return Ok(Extern::Func(f));
                }
            }
        }
    } else if mod_name == "GOT.mem" {
        if let Some(g) = main_inst.get_global(&mut *caller, name) {
            let val = g.get(&mut *caller);
            let mut_g = Global::new(
                &mut *caller,
                GlobalType::new(ValType::I32, Mutability::Var),
                val,
            )
            .map_err(|e| anyhow!("{e}"))?;
            return Ok(Extern::Global(mut_g));
        }
        // Self-referencing GOT.mem import exported by the side module itself; patch after instantiate.
        let mut_g = Global::new(
            &mut *caller,
            GlobalType::new(ValType::I32, Mutability::Var),
            Val::I32(0),
        )
        .map_err(|e| anyhow!("{e}"))?;
        pending_got_mems.push((name.to_owned(), mut_g));
        return Ok(Extern::Global(mut_g));
    } else if mod_name == "GOT.func" {
        if let Some(func) = main_inst.get_func(&mut *caller, name) {
            let idx = table
                .grow(&mut *caller, 1, Ref::Func(Some(func)))
                .map_err(|e| anyhow!("{e}"))?;
            let mut_g = Global::new(
                &mut *caller,
                GlobalType::new(ValType::I32, Mutability::Var),
                Val::I32(idx as i32),
            )
            .map_err(|e| anyhow!("{e}"))?;
            return Ok(Extern::Global(mut_g));
        }
        // Self-referencing GOT.func import exported by the side module itself; patch after instantiate.
        let mut_g = Global::new(
            &mut *caller,
            GlobalType::new(ValType::I32, Mutability::Var),
            Val::I32(0),
        )
        .map_err(|e| anyhow!("{e}"))?;
        pending_got_funcs.push((name.to_owned(), mut_g));
        return Ok(Extern::Global(mut_g));
    }

    Err(anyhow!("symbol not found on main instance"))
}

fn is_errno_stub(name: &str) -> bool {
    matches!(
        name,
        "accept"
            | "bind"
            | "connect"
            | "getsockname"
            | "getsockopt"
            | "listen"
            | "recvfrom"
            | "select"
            | "sendto"
            | "setsockopt"
            | "shutdown"
            | "socket"
            | "getaddrinfo"
            | "getnameinfo"
            | "dladdr"
            | "tcgetattr"
            | "tcsetattr"
            | "mlock"
            | "mprotect"
    )
}
