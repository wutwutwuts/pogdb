//! Wasmtime host runtime for PGlite WASM (`DESIGN.md` §4).
//!
//! Runs the bundled `@electric-sql/pglite@0.5.17` Emscripten/WASI modules
//! (`initdb.wasm` and `pglite.wasm`) directly inside Wasmtime 52 with our own
//! Rust VFS (`pogdb-vfs`) and zero JavaScript runtime.

pub mod dylink;
pub mod engine;
pub mod host;
pub mod interrupts;
mod missing;
pub mod syscalls;

use std::path::Path;
use std::time::Instant;

use anyhow::{Result, anyhow};
use host::{EXIT_SENTINEL_PREFIX, HostState};
use pogdb_vfs::MemVfs;
use wasmtime::{Config as WasmConfig, Linker, Memory, MemoryType, Store};
pub use wasmtime::{Engine, Module};

/// Summary of a compiled PGlite WASM module.
#[derive(Debug, Clone)]
pub struct ModuleInspection {
    pub name: String,
    pub compile_ms: u64,
    pub imports: Vec<(String, String, String)>,
    pub exports: Vec<(String, String)>,
}

/// Tick interval for Wasmtime epoch interruption (used to abort hung WASM queries).
pub const EPOCH_TICK_MS: u64 = 50;

/// Native stack for threads that run the engine. Must exceed `MAX_WASM_STACK`.
pub const ENGINE_THREAD_STACK: usize = 32 * 1024 * 1024;
const MAX_WASM_STACK: usize = 24 * 1024 * 1024;

/// Create a Wasmtime `Engine` configured for PGlite modules with epoch interruption.
pub fn create_engine() -> Result<Engine> {
    let mut cfg = WasmConfig::new();
    cfg.wasm_exceptions(true);
    cfg.wasm_function_references(true);
    cfg.wasm_gc(true);
    cfg.epoch_interruption(true);
    cfg.max_wasm_stack(MAX_WASM_STACK);
    // Unused, but Wasmtime requires it to be at least as large.
    cfg.async_stack_size(ENGINE_THREAD_STACK);
    let engine =
        Engine::new(&cfg).map_err(|err| anyhow!("failed to initialize Wasmtime engine: {err}"))?;
    let ticker_engine = engine.clone();
    std::thread::Builder::new()
        .name("pogdb-epoch-ticker".into())
        .spawn(move || {
            loop {
                std::thread::sleep(std::time::Duration::from_millis(EPOCH_TICK_MS));
                ticker_engine.increment_epoch();
            }
        })
        .ok();
    Ok(engine)
}

/// Compile a WASM file and return its imports/exports and compile duration.
pub fn inspect_module(engine: &Engine, name: &str, path: &Path) -> Result<ModuleInspection> {
    let started = Instant::now();
    let module = Module::from_file(engine, path).map_err(|err| {
        anyhow!(
            "failed to compile WASM module `{name}` from {}: {err}",
            path.display()
        )
    })?;
    let compile_ms = started.elapsed().as_millis() as u64;

    let imports = module
        .imports()
        .map(|imp| {
            (
                imp.module().to_owned(),
                imp.name().to_owned(),
                format!("{:?}", imp.ty()),
            )
        })
        .collect();

    let exports = module
        .exports()
        .map(|exp| (exp.name().to_owned(), format!("{:?}", exp.ty())))
        .collect();

    Ok(ModuleInspection {
        name: name.to_owned(),
        compile_ms,
        imports,
        exports,
    })
}

/// Instantiate and link `initdb.wasm` or `pglite.wasm` against `vfs`.
pub fn instantiate_module(
    engine: &Engine,
    module: &Module,
    vfs: MemVfs,
    provide_memory: bool,
) -> Result<(Store<HostState>, wasmtime::Instance)> {
    let mut store = Store::new(engine, HostState::new(vfs));
    // Unlimited deadline during instantiation / initdb; `exec_protocol_raw` tightens it per query.
    store.set_epoch_deadline(u64::MAX / 2);
    let mut linker = Linker::new(engine);
    syscalls::register_all(&mut linker)?;

    if provide_memory {
        // 128 MB initial (2048 pages), up to 2 GB max (32768 pages) to match pglite.wasm.
        let mem_ty = MemoryType::new(2048, Some(32768))
            .map_err(|e| anyhow!("invalid guest memory type: {e}"))?;
        let mem = Memory::new(&mut store, mem_ty)
            .map_err(|e| anyhow!("failed to create guest memory: {e}"))?;
        store.data_mut().memory = Some(mem);
        linker
            .define(&store, "env", "memory", mem)
            .map_err(|e| anyhow!("failed to define env::memory: {e}"))?;
    }

    let instance = linker
        .instantiate(&mut store, module)
        .map_err(|e| anyhow!("failed to instantiate WASM module: {e}"))?;

    if !provide_memory && let Some(mem) = instance.get_memory(&mut store, "memory") {
        store.data_mut().memory = Some(mem);
    }
    if let Some(table) = instance.get_table(&mut store, "__indirect_function_table") {
        store.data_mut().table = Some(table);
    }
    if let Ok(set_threw) = instance.get_typed_func::<(i32, i32), ()>(&mut store, "setThrew") {
        store.data_mut().set_threw = Some(set_threw);
    }
    if let Ok(malloc) = instance.get_typed_func::<(i32,), i32>(&mut store, "malloc") {
        store.data_mut().malloc = Some(malloc);
    }
    store.data_mut().main_instance = Some(instance);

    Ok((store, instance))
}

/// Check whether a Wasmtime error is actually a guest `exit(code)` call.
pub fn extract_exit_code(err: &wasmtime::Error) -> Option<i32> {
    // Use Debug formatting so Wasmtime's error cause chain is included.
    let msg = format!("{err:?}");
    msg.find(EXIT_SENTINEL_PREFIX).and_then(|idx| {
        let rest = &msg[idx + EXIT_SENTINEL_PREFIX.len()..];
        let digits: String = rest
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '-')
            .collect();
        digits.parse::<i32>().ok()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pogdb_core::PogdbPaths;

    #[test]
    fn engine_initializes() {
        assert!(create_engine().is_ok());
    }

    #[test]
    #[ignore = "requires extracted PGlite artifacts and compiles ~9 MB WASM"]
    fn instantiate_both_pglite_modules() {
        let paths = PogdbPaths::discover().expect("discover paths");
        let dir = pogdb_bundle::install_dir(&paths);
        let engine = create_engine().expect("engine");

        let mut vfs_init = MemVfs::new();
        let count = vfs_init
            .load_pglite_data_file(&dir.join("pglite.data"))
            .expect("load pglite.data");
        assert_eq!(count, 699);

        let t0 = Instant::now();
        let initdb_mod = Module::from_file(&engine, dir.join("initdb.wasm")).expect("initdb.wasm");
        let (mut init_store, init_inst) =
            instantiate_module(&engine, &initdb_mod, vfs_init, false).expect("instantiate initdb");
        println!(
            "initdb.wasm instantiated in {} ms (mem={} bytes)",
            t0.elapsed().as_millis(),
            init_store
                .data()
                .memory
                .map_or(0, |m| m.data_size(&init_store))
        );
        if let Ok(ctors) = init_inst.get_typed_func::<(), ()>(&mut init_store, "__wasm_call_ctors")
        {
            let _ = ctors.call(&mut init_store, ());
        }

        let mut vfs_pg = MemVfs::new();
        vfs_pg
            .load_pglite_data_file(&dir.join("pglite.data"))
            .expect("load pglite.data");
        let t1 = Instant::now();
        let pg_mod = Module::from_file(&engine, dir.join("pglite.wasm")).expect("pglite.wasm");
        let (mut pg_store, pg_inst) =
            instantiate_module(&engine, &pg_mod, vfs_pg, true).expect("instantiate pglite");
        println!(
            "pglite.wasm instantiated in {} ms (mem={} MB)",
            t1.elapsed().as_millis(),
            pg_store
                .data()
                .memory
                .map_or(0, |m| m.data_size(&pg_store) / (1024 * 1024))
        );
        assert!(pg_inst.get_func(&mut pg_store, "pgl_set_rw_cbs").is_some());
        assert!(pg_inst.get_func(&mut pg_store, "pgl_startPGlite").is_some());
        assert!(
            pg_inst
                .get_func(&mut pg_store, "PostgresMainLoopOnce")
                .is_some()
        );
    }

    #[test]
    #[ignore = "requires extracted PGlite artifacts; runs full initdb + SELECT 1"]
    fn boot_initdb_and_select_1() {
        use crate::engine::{
            PGliteSession, encode_simple_query, load_or_compile_module, parse_backend_frames,
        };

        let paths = PogdbPaths::discover().expect("discover paths");
        let dir = pogdb_bundle::install_dir(&paths);
        let cache_dir = paths.root().join("cache").join("wasmtime");
        let engine = create_engine().expect("engine");

        let (initdb_mod, init_hit, init_ms) =
            load_or_compile_module(&engine, &dir.join("initdb.wasm"), &cache_dir)
                .expect("load initdb.wasm");
        let (pglite_mod, pg_hit, pg_ms) =
            load_or_compile_module(&engine, &dir.join("pglite.wasm"), &cache_dir)
                .expect("load pglite.wasm");
        println!(
            "load initdb.wasm: {init_ms} ms (cache_hit={init_hit}), pglite.wasm: {pg_ms} ms (cache_hit={pg_hit})"
        );

        let mut vfs = MemVfs::new();
        vfs.load_pglite_data_file(&dir.join("pglite.data"))
            .expect("load pglite.data");

        // Run initdb.wasm with popen/pclose/system dispatching to pglite.wasm.
        let t_init = Instant::now();
        let (initialized_vfs, init_stdout, init_stderr) =
            crate::engine::run_initdb(&engine, &initdb_mod, &pglite_mod, vfs).expect("run_initdb");
        println!("initdb finished OK in {} ms!", t_init.elapsed().as_millis());
        if !init_stderr.is_empty() {
            println!("initdb stderr:\n{init_stderr}");
        }
        if !init_stdout.is_empty() {
            println!(
                "initdb stdout (tail):\n{}",
                init_stdout
                    .chars()
                    .rev()
                    .take(400)
                    .collect::<String>()
                    .chars()
                    .rev()
                    .collect::<String>()
            );
        }

        let t_boot = Instant::now();
        let mut session =
            PGliteSession::boot(&engine, &pglite_mod, initialized_vfs).expect("boot pglite");
        println!("pglite booted in {} ms", t_boot.elapsed().as_millis());

        let t_q = Instant::now();
        let resp = session
            .exec_protocol_raw(&encode_simple_query("SELECT 1 AS ok;"))
            .expect("SELECT 1");
        let q_us = t_q.elapsed().as_micros();
        let frames = parse_backend_frames(&resp);
        println!(
            "SELECT 1 completed in {q_us} us, {} bytes, {} frames: {:?}",
            resp.len(),
            frames.len(),
            frames.iter().map(|(t, _)| *t).collect::<Vec<_>>()
        );
        assert!(
            frames.iter().any(|(t, _)| *t == 'D'),
            "expected DataRow frame in response: {frames:?}"
        );
        assert!(
            frames.iter().any(|(t, _)| *t == 'Z'),
            "expected ReadyForQuery frame in response: {frames:?}"
        );
    }

    #[test]
    fn epoch_interruption_breaks_infinite_loop() {
        let engine = create_engine().expect("engine");
        let wat = r#"(module (func (export "spin") (loop br 0)))"#;
        let module = Module::new(&engine, wat).expect("compile spin");
        let mut store = Store::new(&engine, ());
        store.set_epoch_deadline(3); // ~300ms
        let inst = wasmtime::Instance::new(&mut store, &module, &[]).expect("instantiate");
        let spin = inst
            .get_typed_func::<(), ()>(&mut store, "spin")
            .expect("spin");
        let err = spin.call(&mut store, ()).expect_err("must interrupt");
        assert!(
            format!("{err:?}").to_lowercase().contains("interrupt"),
            "unexpected error: {err:?}"
        );
    }
}
