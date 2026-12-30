//! Emscripten `env::*` and `wasi_snapshot_preview1::*` linker bindings.

use pogdb_vfs::{S_IFDIR, S_IFMT, errno};
use wasmtime::{Caller, Linker, Val};

use crate::host::{EXIT_SENTINEL_PREFIX, HostState, LONGJMP_SENTINEL, unix_nanos, unix_seconds};

/// Register every import required by `initdb.wasm` and `pglite.wasm` (0.5.17).
pub fn register_all(linker: &mut Linker<HostState>) -> anyhow::Result<()> {
    linker.allow_shadowing(true);
    register_wasi(linker)?;
    register_emscripten_env(linker)?;
    register_syscalls(linker)?;
    register_invokes(linker)?;
    Ok(())
}

fn map_err<T>(res: wasmtime::Result<T>) -> anyhow::Result<T> {
    res.map_err(|e| anyhow::anyhow!("{e}"))
}

fn register_wasi(linker: &mut Linker<HostState>) -> anyhow::Result<()> {
    // proc_exit(code)
    map_err(linker.func_wrap(
        "wasi_snapshot_preview1",
        "proc_exit",
        |mut caller: Caller<'_, HostState>, code: i32| -> wasmtime::Result<()> {
            caller.data_mut().exit_code = Some(code);
            Err(wasmtime::Error::msg(format!(
                "{EXIT_SENTINEL_PREFIX}{code}"
            )))
        },
    ))?;

    // environ_sizes_get(count_ptr, buf_size_ptr) -> errno
    map_err(linker.func_wrap(
        "wasi_snapshot_preview1",
        "environ_sizes_get",
        |mut caller: Caller<'_, HostState>, count_ptr: i32, buf_size_ptr: i32| -> i32 {
            let env = caller.data().env.clone();
            let count = env.len() as u32;
            let total: u32 = env
                .iter()
                .map(|(k, v)| (k.len() + 1 + v.len() + 1) as u32)
                .sum();
            let state = caller.data().clone_mem();
            write_u32_raw(state, &mut caller, count_ptr, count);
            write_u32_raw(state, &mut caller, buf_size_ptr, total);
            0
        },
    ))?;

    // environ_get(environ_ptr, buf_ptr) -> errno
    map_err(linker.func_wrap(
        "wasi_snapshot_preview1",
        "environ_get",
        |mut caller: Caller<'_, HostState>, mut environ_ptr: i32, mut buf_ptr: i32| -> i32 {
            let env = caller.data().env.clone();
            let mem = caller.data().memory;
            for (k, v) in env {
                let entry = format!("{k}={v}\0");
                let bytes = entry.as_bytes();
                write_u32_raw(mem, &mut caller, environ_ptr, buf_ptr as u32);
                write_bytes_raw(mem, &mut caller, buf_ptr, bytes);
                environ_ptr += 4;
                buf_ptr += bytes.len() as i32;
            }
            0
        },
    ))?;

    // clock_time_get(clock_id, precision, out_ptr) -> errno
    map_err(linker.func_wrap(
        "wasi_snapshot_preview1",
        "clock_time_get",
        |mut caller: Caller<'_, HostState>, _clock_id: i32, _prec: i64, out_ptr: i32| -> i32 {
            let mem = caller.data().memory;
            write_bytes_raw(mem, &mut caller, out_ptr, &unix_nanos().to_le_bytes());
            0
        },
    ))?;

    // random_get(buf, buf_len) -> errno
    map_err(linker.func_wrap(
        "wasi_snapshot_preview1",
        "random_get",
        |mut caller: Caller<'_, HostState>, buf: i32, buf_len: i32| -> i32 {
            let mem = caller.data().memory;
            let len = buf_len.max(0) as usize;
            let mut out = vec![0u8; len];
            if getrandom::fill(&mut out).is_err() {
                return 29; // EIO
            }
            write_bytes_raw(mem, &mut caller, buf, &out);
            0
        },
    ))?;

    // fd_close(fd) -> errno
    map_err(linker.func_wrap(
        "wasi_snapshot_preview1",
        "fd_close",
        |mut caller: Caller<'_, HostState>, fd: i32| -> i32 {
            match caller.data_mut().vfs.close(fd) {
                Ok(()) => 0,
                Err(e) => e,
            }
        },
    ))?;

    // fd_sync(fd) -> errno
    map_err(linker.func_wrap(
        "wasi_snapshot_preview1",
        "fd_sync",
        |_caller: Caller<'_, HostState>, _fd: i32| -> i32 { 0 },
    ))?;

    // fd_fdstat_get(fd, stat_ptr) -> errno
    map_err(linker.func_wrap(
        "wasi_snapshot_preview1",
        "fd_fdstat_get",
        |mut caller: Caller<'_, HostState>, fd: i32, out_ptr: i32| -> i32 {
            let node = match caller.data().vfs.fstat(fd) {
                Ok(n) => n,
                Err(e) => return e,
            };
            let filetype: u8 = match node.mode & S_IFMT {
                S_IFDIR => 3,
                0o020000 => 2, // char device
                _ => 4,        // regular file
            };
            let mut buf = [0u8; 24];
            buf[0] = filetype;
            buf[8..16].copy_from_slice(&u64::MAX.to_le_bytes());
            buf[16..24].copy_from_slice(&u64::MAX.to_le_bytes());
            let mem = caller.data().memory;
            write_bytes_raw(mem, &mut caller, out_ptr, &buf);
            0
        },
    ))?;

    // fd_seek(fd, offset, whence, out_ptr) -> errno
    map_err(linker.func_wrap(
        "wasi_snapshot_preview1",
        "fd_seek",
        |mut caller: Caller<'_, HostState>,
         fd: i32,
         offset: i64,
         whence: i32,
         out_ptr: i32|
         -> i32 {
            let pos = match caller.data_mut().vfs.seek(fd, offset, whence) {
                Ok(p) => p,
                Err(e) => return e,
            };
            let mem = caller.data().memory;
            write_bytes_raw(mem, &mut caller, out_ptr, &pos.to_le_bytes());
            0
        },
    ))?;

    // fd_read(fd, iovs, iovs_len, nread_ptr) -> errno
    map_err(linker.func_wrap(
        "wasi_snapshot_preview1",
        "fd_read",
        |mut caller: Caller<'_, HostState>,
         fd: i32,
         iovs_ptr: i32,
         iovs_len: i32,
         nread_ptr: i32|
         -> i32 {
            let mem = caller.data().memory;
            let mut total = 0usize;
            for i in 0..iovs_len.max(0) {
                let base = read_u32_raw(mem, &caller, iovs_ptr + i * 8) as i32;
                let len = read_u32_raw(mem, &caller, iovs_ptr + i * 8 + 4) as usize;
                let mut tmp = vec![0u8; len];
                match caller.data_mut().vfs.read(fd, &mut tmp) {
                    Ok(n) => {
                        write_bytes_raw(mem, &mut caller, base, &tmp[..n]);
                        total += n;
                        if n < len {
                            break;
                        }
                    }
                    Err(e) => return e,
                }
            }
            write_u32_raw(mem, &mut caller, nread_ptr, total as u32);
            0
        },
    ))?;

    // fd_write(fd, iovs, iovs_len, nwritten_ptr) -> errno
    map_err(linker.func_wrap(
        "wasi_snapshot_preview1",
        "fd_write",
        |mut caller: Caller<'_, HostState>,
         fd: i32,
         iovs_ptr: i32,
         iovs_len: i32,
         nwritten_ptr: i32|
         -> i32 {
            let mem = caller.data().memory;
            let mut total = 0usize;
            for i in 0..iovs_len.max(0) {
                let base = read_u32_raw(mem, &caller, iovs_ptr + i * 8) as i32;
                let len = read_u32_raw(mem, &caller, iovs_ptr + i * 8 + 4) as usize;
                let chunk = read_bytes_raw(mem, &caller, base, len);
                match caller.data_mut().vfs.write(fd, &chunk) {
                    Ok(n) => total += n,
                    Err(e) => return e,
                }
            }
            write_u32_raw(mem, &mut caller, nwritten_ptr, total as u32);
            0
        },
    ))?;

    // fd_pread(fd, iovs, iovs_len, offset, nread_ptr) -> errno
    map_err(linker.func_wrap(
        "wasi_snapshot_preview1",
        "fd_pread",
        |mut caller: Caller<'_, HostState>,
         fd: i32,
         iovs_ptr: i32,
         iovs_len: i32,
         offset: i64,
         nread_ptr: i32|
         -> i32 {
            let mem = caller.data().memory;
            let mut cur = offset.max(0) as u64;
            let mut total = 0usize;
            for i in 0..iovs_len.max(0) {
                let base = read_u32_raw(mem, &caller, iovs_ptr + i * 8) as i32;
                let len = read_u32_raw(mem, &caller, iovs_ptr + i * 8 + 4) as usize;
                let mut tmp = vec![0u8; len];
                match caller.data().vfs.pread(fd, cur, &mut tmp) {
                    Ok(n) => {
                        write_bytes_raw(mem, &mut caller, base, &tmp[..n]);
                        cur += n as u64;
                        total += n;
                        if n < len {
                            break;
                        }
                    }
                    Err(e) => return e,
                }
            }
            write_u32_raw(mem, &mut caller, nread_ptr, total as u32);
            0
        },
    ))?;

    // fd_pwrite(fd, iovs, iovs_len, offset, nwritten_ptr) -> errno
    map_err(linker.func_wrap(
        "wasi_snapshot_preview1",
        "fd_pwrite",
        |mut caller: Caller<'_, HostState>,
         fd: i32,
         iovs_ptr: i32,
         iovs_len: i32,
         offset: i64,
         nwritten_ptr: i32|
         -> i32 {
            let mem = caller.data().memory;
            let mut cur = offset.max(0) as u64;
            let mut total = 0usize;
            for i in 0..iovs_len.max(0) {
                let base = read_u32_raw(mem, &caller, iovs_ptr + i * 8) as i32;
                let len = read_u32_raw(mem, &caller, iovs_ptr + i * 8 + 4) as usize;
                let chunk = read_bytes_raw(mem, &caller, base, len);
                match caller.data_mut().vfs.pwrite(fd, cur, &chunk) {
                    Ok(n) => {
                        cur += n as u64;
                        total += n;
                    }
                    Err(e) => return e,
                }
            }
            write_u32_raw(mem, &mut caller, nwritten_ptr, total as u32);
            0
        },
    ))?;

    Ok(())
}

fn register_emscripten_env(linker: &mut Linker<HostState>) -> anyhow::Result<()> {
    map_err(linker.func_wrap(
        "env",
        "exit",
        |mut caller: Caller<'_, HostState>, code: i32| -> wasmtime::Result<()> {
            caller.data_mut().exit_code = Some(code);
            Err(wasmtime::Error::msg(format!(
                "{EXIT_SENTINEL_PREFIX}{code}"
            )))
        },
    ))?;
    map_err(
        linker.func_wrap("env", "_abort_js", || -> wasmtime::Result<()> {
            Err(wasmtime::Error::msg("emscripten _abort_js"))
        }),
    )?;
    map_err(linker.func_wrap(
        "env",
        "__assert_fail",
        |caller: Caller<'_, HostState>,
         cond: i32,
         file: i32,
         line: i32,
         func: i32|
         -> wasmtime::Result<()> {
            let c = caller.data().read_cstr(&caller, cond);
            let f = caller.data().read_cstr(&caller, file);
            let fn_name = caller.data().read_cstr(&caller, func);
            Err(wasmtime::Error::msg(format!(
                "assertion failed: {c} at {f}:{line} ({fn_name})"
            )))
        },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "_emscripten_throw_longjmp",
        || -> wasmtime::Result<()> { Err(wasmtime::Error::msg(LONGJMP_SENTINEL)) },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "setTempRet0",
        |mut caller: Caller<'_, HostState>, val: i32| {
            caller.data_mut().temp_ret0 = val;
        },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "getTempRet0",
        |caller: Caller<'_, HostState>| -> i32 { caller.data().temp_ret0 },
    ))?;
    map_err(linker.func_wrap("env", "emscripten_date_now", || -> f64 {
        // Keep sub-millisecond digits: gettimeofday() reports microseconds.
        unix_nanos() as f64 / 1_000_000.0
    }))?;
    map_err(linker.func_wrap("env", "emscripten_get_now", || -> f64 {
        (unix_nanos() as f64) / 1_000_000.0
    }))?;
    map_err(
        linker.func_wrap("env", "emscripten_get_heap_max", || -> i32 {
            i32::MAX & !0xFFFF
        }),
    )?;
    map_err(linker.func_wrap(
        "env",
        "emscripten_resize_heap",
        |mut caller: Caller<'_, HostState>, requested: i32| -> i32 {
            let Some(mem) = caller.data().memory else {
                return 0;
            };
            let current_pages = mem.size(&caller);
            let requested_pages = (requested as u64).div_ceil(65536);
            if requested_pages <= current_pages {
                return 1;
            }
            let delta = requested_pages - current_pages;
            mem.grow(&mut caller, delta).is_ok() as i32
        },
    ))?;
    map_err(linker.func_wrap(
        "env",
        crate::interrupts::HOOK_IMPORT,
        |mut caller: Caller<'_, HostState>| crate::interrupts::on_process_interrupts(&mut caller),
    ))?;
    map_err(linker.func_wrap(
        "env",
        "__call_sighandler",
        |mut caller: Caller<'_, HostState>, fp: i32, sig: i32| -> wasmtime::Result<()> {
            let table = caller.data().table;
            let handler = table
                .and_then(|t| t.get(&mut caller, fp as u64))
                .and_then(|r| r.as_func().flatten().copied());
            if let Some(handler) = handler {
                handler
                    .typed::<(i32,), ()>(&caller)?
                    .call(&mut caller, (sig,))?;
            }
            Ok(())
        },
    ))?;
    // `interrupts` fires due alarms (statement_timeout and friends).
    map_err(linker.func_wrap(
        "env",
        "_setitimer_js",
        |mut caller: Caller<'_, HostState>, which: i32, ms: f64| -> i32 {
            if let Some(timer) = caller.data_mut().timers.get_mut(which as usize) {
                *timer = (ms > 0.0).then(|| {
                    std::time::Instant::now() + std::time::Duration::from_secs_f64(ms / 1000.0)
                });
            }
            0
        },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "_tzset_js",
        |mut caller: Caller<'_, HostState>,
         tz_ptr: i32,
         dst_ptr: i32,
         _std_ptr: i32,
         _dst_name_ptr: i32| {
            let mem = caller.data().memory;
            write_u32_raw(mem, &mut caller, tz_ptr, 0);
            write_u32_raw(mem, &mut caller, dst_ptr, 0);
        },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "_localtime_js",
        |mut caller: Caller<'_, HostState>, time_t: i64, tm_ptr: i32| -> i32 {
            write_utc_tm(&mut caller, time_t, tm_ptr);
            tm_ptr
        },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "_gmtime_js",
        |mut caller: Caller<'_, HostState>, time_t: i64, tm_ptr: i32| -> i32 {
            write_utc_tm(&mut caller, time_t, tm_ptr);
            tm_ptr
        },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "_mktime_js",
        |_caller: Caller<'_, HostState>, _tm_ptr: i32| -> i64 { unix_seconds() },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "_mmap_js",
        |mut caller: Caller<'_, HostState>,
         len: i32,
         _prot: i32,
         _flags: i32,
         fd: i32,
         off: i64,
         allocated_ptr: i32,
         addr_ptr: i32|
         -> i32 {
            let size = len.max(0) as usize;
            if size == 0 {
                return -errno::EINVAL;
            }
            let Some(malloc) = caller.data().malloc.clone() else {
                return -errno::ENOSYS;
            };
            let Ok(ptr) = malloc.call(&mut caller, (size as i32,)) else {
                return -errno::EIO;
            };
            if ptr == 0 {
                return -errno::EIO;
            }
            let mut buf = vec![0u8; size];
            if fd >= 0 {
                let _ = caller.data().vfs.pread(fd, off.max(0) as u64, &mut buf);
            }
            let mem = caller.data().memory;
            write_bytes_raw(mem, &mut caller, ptr, &buf);
            if allocated_ptr != 0 {
                write_u32_raw(mem, &mut caller, allocated_ptr, 1);
            }
            if addr_ptr != 0 {
                write_u32_raw(mem, &mut caller, addr_ptr, ptr as u32);
            }
            0
        },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "_munmap_js",
        |_addr: i32, _len: i32, _prot: i32, _flags: i32, _fd: i32, _off: i64| -> i32 { 0 },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "_dlopen_js",
        |mut caller: Caller<'_, HostState>, dso_ptr: i32| -> i32 {
            // In Emscripten's `struct dso`, the inline path string starts at offset +36.
            let path = caller.data().read_cstr(&caller, dso_ptr + 36);
            let norm = caller.data().vfs.resolve(&path);
            crate::dylink::dlopen_from_vfs(&mut caller, dso_ptr, &norm)
        },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "_dlsym_js",
        |mut caller: Caller<'_, HostState>, handle: i32, sym_ptr: i32, out_ptr: i32| -> i32 {
            let sym = caller.data().read_cstr(&caller, sym_ptr);
            let idx = crate::dylink::dlsym_lookup(caller.data(), handle, &sym);
            if idx != 0 && out_ptr != 0 {
                let mem = caller.data().memory;
                write_u32_raw(mem, &mut caller, out_ptr, idx as u32);
            }
            idx
        },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "getaddrinfo",
        |_node: i32, _service: i32, _hints: i32, _res: i32| -> i32 { -2 },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "getnameinfo",
        |_sa: i32, _salen: i32, _host: i32, _hl: i32, _serv: i32, _sl: i32, _f: i32| -> i32 { -2 },
    ))?;
    Ok(())
}

fn register_syscalls(linker: &mut Linker<HostState>) -> anyhow::Result<()> {
    map_err(linker.func_wrap(
        "env",
        "__syscall_openat",
        |mut caller: Caller<'_, HostState>,
         dirfd: i32,
         path_ptr: i32,
         flags: i32,
         mode_ptr: i32|
         -> i32 {
            let path = caller.data().read_cstr(&caller, path_ptr);
            let mode = if mode_ptr != 0 {
                let mem = caller.data().memory;
                read_u32_raw(mem, &caller, mode_ptr)
            } else {
                0o644
            };
            match caller.data_mut().vfs.open(dirfd, &path, flags, mode) {
                Ok(fd) => fd,
                Err(e) => -e,
            }
        },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "__syscall_faccessat",
        |caller: Caller<'_, HostState>,
         dirfd: i32,
         path_ptr: i32,
         _mode: i32,
         _flags: i32|
         -> i32 {
            let path = caller.data().read_cstr(&caller, path_ptr);
            let full = caller.data().vfs.resolve_at(dirfd, &path);
            match caller.data().vfs.stat(&full) {
                Ok(_) => 0,
                Err(e) => -e,
            }
        },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "__syscall_stat64",
        |mut caller: Caller<'_, HostState>, path_ptr: i32, buf_ptr: i32| -> i32 {
            let path = caller.data().read_cstr(&caller, path_ptr);
            let node = match caller.data().vfs.stat(&path) {
                Ok(n) => n.clone(),
                Err(e) => return -e,
            };
            let mem = caller.data().memory;
            write_stat64_raw(mem, &mut caller, buf_ptr, &node);
            0
        },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "__syscall_lstat64",
        |mut caller: Caller<'_, HostState>, path_ptr: i32, buf_ptr: i32| -> i32 {
            let path = caller.data().read_cstr(&caller, path_ptr);
            let node = match caller.data().vfs.stat(&path) {
                Ok(n) => n.clone(),
                Err(e) => return -e,
            };
            let mem = caller.data().memory;
            write_stat64_raw(mem, &mut caller, buf_ptr, &node);
            0
        },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "__syscall_fstat64",
        |mut caller: Caller<'_, HostState>, fd: i32, buf_ptr: i32| -> i32 {
            let node = match caller.data().vfs.fstat(fd) {
                Ok(n) => n,
                Err(e) => return -e,
            };
            let mem = caller.data().memory;
            write_stat64_raw(mem, &mut caller, buf_ptr, &node);
            0
        },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "__syscall_newfstatat",
        |mut caller: Caller<'_, HostState>,
         dirfd: i32,
         path_ptr: i32,
         buf_ptr: i32,
         _flags: i32|
         -> i32 {
            let path = caller.data().read_cstr(&caller, path_ptr);
            let full = caller.data().vfs.resolve_at(dirfd, &path);
            let node = match caller.data().vfs.stat(&full) {
                Ok(n) => n.clone(),
                Err(e) => return -e,
            };
            let mem = caller.data().memory;
            write_stat64_raw(mem, &mut caller, buf_ptr, &node);
            0
        },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "__syscall_mkdirat",
        |mut caller: Caller<'_, HostState>, dirfd: i32, path_ptr: i32, mode: i32| -> i32 {
            let path = caller.data().read_cstr(&caller, path_ptr);
            let full = caller.data().vfs.resolve_at(dirfd, &path);
            match caller.data_mut().vfs.mkdir(&full, mode as u32) {
                Ok(()) => 0,
                Err(e) => -e,
            }
        },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "__syscall_unlinkat",
        |mut caller: Caller<'_, HostState>, dirfd: i32, path_ptr: i32, flags: i32| -> i32 {
            let path = caller.data().read_cstr(&caller, path_ptr);
            let full = caller.data().vfs.resolve_at(dirfd, &path);
            let res = if flags & 0x200 != 0 {
                caller.data_mut().vfs.rmdir(&full)
            } else {
                caller.data_mut().vfs.unlink(&full)
            };
            match res {
                Ok(()) => 0,
                Err(e) => -e,
            }
        },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "__syscall_rmdir",
        |mut caller: Caller<'_, HostState>, path_ptr: i32| -> i32 {
            let path = caller.data().read_cstr(&caller, path_ptr);
            match caller.data_mut().vfs.rmdir(&path) {
                Ok(()) => 0,
                Err(e) => -e,
            }
        },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "__syscall_renameat",
        |mut caller: Caller<'_, HostState>,
         old_dir: i32,
         old_ptr: i32,
         new_dir: i32,
         new_ptr: i32|
         -> i32 {
            let old = caller.data().read_cstr(&caller, old_ptr);
            let new = caller.data().read_cstr(&caller, new_ptr);
            let full_old = caller.data().vfs.resolve_at(old_dir, &old);
            let full_new = caller.data().vfs.resolve_at(new_dir, &new);
            match caller.data_mut().vfs.rename(&full_old, &full_new) {
                Ok(()) => 0,
                Err(e) => -e,
            }
        },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "__syscall_getcwd",
        |mut caller: Caller<'_, HostState>, buf_ptr: i32, size: i32| -> i32 {
            let mut cwd = caller.data().vfs.cwd().as_bytes().to_vec();
            cwd.push(0);
            if cwd.len() > size.max(0) as usize {
                return -errno::EINVAL;
            }
            let mem = caller.data().memory;
            write_bytes_raw(mem, &mut caller, buf_ptr, &cwd);
            cwd.len() as i32
        },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "__syscall_chdir",
        |mut caller: Caller<'_, HostState>, path_ptr: i32| -> i32 {
            let path = caller.data().read_cstr(&caller, path_ptr);
            match caller.data_mut().vfs.set_cwd(&path) {
                Ok(()) => 0,
                Err(e) => -e,
            }
        },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "__syscall_getdents64",
        |mut caller: Caller<'_, HostState>, fd: i32, dirp: i32, count: i32| -> i32 {
            let path = match caller.data().vfs.get_fd(fd) {
                Some(f) => f.path.clone(),
                None => return -errno::EBADF,
            };
            let entries = match caller.data().vfs.list_dir(&path) {
                Ok(e) => e,
                Err(e) => return -e,
            };
            let start_idx = caller
                .data()
                .vfs
                .get_fd(fd)
                .map_or(0, |f| f.offset as usize);
            let mem = caller.data().memory;
            let mut written = 0usize;
            let mut idx = start_idx;
            while idx < entries.len() {
                let (name, ino, dtype) = &entries[idx];
                let name_bytes = name.as_bytes();
                let reclen = (19 + name_bytes.len() + 1 + 7) & !7;
                if written + reclen > count.max(0) as usize {
                    break;
                }
                let mut rec = vec![0u8; reclen];
                rec[0..8].copy_from_slice(&ino.to_le_bytes());
                rec[8..16].copy_from_slice(&((idx as i64) + 1).to_le_bytes());
                rec[16..18].copy_from_slice(&(reclen as u16).to_le_bytes());
                rec[18] = *dtype;
                rec[19..19 + name_bytes.len()].copy_from_slice(name_bytes);
                write_bytes_raw(mem, &mut caller, dirp + written as i32, &rec);
                written += reclen;
                idx += 1;
            }
            let _ = caller.data_mut().vfs.seek(fd, idx as i64, 0);
            written as i32
        },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "__syscall_readlinkat",
        |mut caller: Caller<'_, HostState>,
         dirfd: i32,
         path_ptr: i32,
         buf_ptr: i32,
         bufsize: i32|
         -> i32 {
            let path = caller.data().read_cstr(&caller, path_ptr);
            let full = caller.data().vfs.resolve_at(dirfd, &path);
            let target = match caller.data().vfs.readlink(&full) {
                Ok(t) => t,
                Err(e) => return -e,
            };
            let bytes = target.as_bytes();
            let n = bytes.len().min(bufsize.max(0) as usize);
            let mem = caller.data().memory;
            write_bytes_raw(mem, &mut caller, buf_ptr, &bytes[..n]);
            n as i32
        },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "__syscall_symlinkat",
        |mut caller: Caller<'_, HostState>, target_ptr: i32, dirfd: i32, link_ptr: i32| -> i32 {
            let target = caller.data().read_cstr(&caller, target_ptr);
            let link = caller.data().read_cstr(&caller, link_ptr);
            let full = caller.data().vfs.resolve_at(dirfd, &link);
            match caller.data_mut().vfs.symlink(&target, &full) {
                Ok(()) => 0,
                Err(e) => -e,
            }
        },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "__syscall_linkat",
        |_od: i32, _op: i32, _nd: i32, _np: i32, _f: i32| -> i32 { -errno::ENOSYS },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "__syscall_chmod",
        |mut caller: Caller<'_, HostState>, path_ptr: i32, mode: i32| -> i32 {
            let path = caller.data().read_cstr(&caller, path_ptr);
            match caller.data_mut().vfs.chmod(&path, mode as u32) {
                Ok(()) => 0,
                Err(e) => -e,
            }
        },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "__syscall_fchmod",
        |mut caller: Caller<'_, HostState>, fd: i32, mode: i32| -> i32 {
            match caller.data_mut().vfs.fchmod(fd, mode as u32) {
                Ok(()) => 0,
                Err(e) => -e,
            }
        },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "__syscall_fchmodat2",
        |mut caller: Caller<'_, HostState>,
         dirfd: i32,
         path_ptr: i32,
         mode: i32,
         _flags: i32|
         -> i32 {
            let path = caller.data().read_cstr(&caller, path_ptr);
            let full = caller.data().vfs.resolve_at(dirfd, &path);
            match caller.data_mut().vfs.chmod(&full, mode as u32) {
                Ok(()) => 0,
                Err(e) => -e,
            }
        },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "__syscall_fchownat",
        |_d: i32, _p: i32, _u: i32, _g: i32, _f: i32| -> i32 { 0 },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "__syscall_fchown32",
        |_f: i32, _u: i32, _g: i32| -> i32 { 0 },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "__syscall_truncate64",
        |mut caller: Caller<'_, HostState>, path_ptr: i32, len: i64| -> i32 {
            let path = caller.data().read_cstr(&caller, path_ptr);
            match caller.data_mut().vfs.truncate(&path, len.max(0) as u64) {
                Ok(()) => 0,
                Err(e) => -e,
            }
        },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "__syscall_ftruncate64",
        |mut caller: Caller<'_, HostState>, fd: i32, len: i64| -> i32 {
            match caller.data_mut().vfs.ftruncate(fd, len.max(0) as u64) {
                Ok(()) => 0,
                Err(e) => -e,
            }
        },
    ))?;
    map_err(linker.func_wrap("env", "__syscall_fdatasync", |_fd: i32| -> i32 { 0 }))?;
    map_err(linker.func_wrap(
        "env",
        "__syscall_fadvise64",
        |_f: i32, _o: i64, _l: i64, _a: i32| -> i32 { 0 },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "__syscall_fallocate",
        |mut caller: Caller<'_, HostState>, fd: i32, mode: i32, offset: i64, len: i64| -> i32 {
            if mode == 0 && offset >= 0 && len > 0 {
                let target = (offset as u64).saturating_add(len as u64);
                let vfs = &mut caller.data_mut().vfs;
                let cur = match vfs.fstat(fd) {
                    Ok(node) => node.size(),
                    Err(e) => return -e,
                };
                if target > cur {
                    if let Err(e) = vfs.ftruncate(fd, target) {
                        return -e;
                    }
                }
            }
            0
        },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "__syscall_fcntl64",
        |_fd: i32, _cmd: i32, _arg: i32| -> i32 { 0 },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "__syscall_ioctl",
        |_fd: i32, _req: i32, _arg: i32| -> i32 { 0 },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "__syscall_utimensat",
        |_d: i32, _p: i32, _t: i32, _f: i32| -> i32 { 0 },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "__syscall_umask",
        |mut caller: Caller<'_, HostState>, mask: i32| -> i32 {
            caller.data_mut().vfs.set_umask(mask as u32) as i32
        },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "__syscall_dup",
        |mut caller: Caller<'_, HostState>, fd: i32| -> i32 {
            match caller.data_mut().vfs.dup(fd) {
                Ok(n) => n,
                Err(e) => -e,
            }
        },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "__syscall_dup3",
        |mut caller: Caller<'_, HostState>, oldfd: i32, newfd: i32, _flags: i32| -> i32 {
            match caller.data_mut().vfs.dup3(oldfd, newfd) {
                Ok(n) => n,
                Err(e) => -e,
            }
        },
    ))?;
    map_err(linker.func_wrap(
        "env",
        "__syscall_pipe2",
        |mut caller: Caller<'_, HostState>, fds_ptr: i32, _flags: i32| -> i32 {
            let Ok(rfd) = caller.data_mut().vfs.open(-100, "/dev/null", 0, 0o666) else {
                return -errno::ENOSYS;
            };
            let Ok(wfd) = caller.data_mut().vfs.open(-100, "/dev/null", 1, 0o666) else {
                return -errno::ENOSYS;
            };
            let mem = caller.data().memory;
            write_u32_raw(mem, &mut caller, fds_ptr, rfd as u32);
            write_u32_raw(mem, &mut caller, fds_ptr + 4, wfd as u32);
            0
        },
    ))?;
    // Nothing is ever readable. Sleep in short steps so pg_sleep() stays
    // cancellable without spinning. Callers check the clock and wait again.
    map_err(linker.func_wrap(
        "env",
        "__syscall_poll",
        |_fds: i32, _nfds: i32, ms: i32| -> i32 {
            if ms != 0 {
                let step = if ms < 0 { 10 } else { ms.min(10) };
                std::thread::sleep(std::time::Duration::from_millis(step as u64));
            }
            0
        },
    ))?;
    map_err(linker.func_wrap("env", "__syscall_getuid32", || -> i32 { 0 }))?;
    map_err(linker.func_wrap("env", "__syscall_geteuid32", || -> i32 { 0 }))?;
    map_err(linker.func_wrap("env", "__syscall_getgid32", || -> i32 { 0 }))?;
    map_err(linker.func_wrap("env", "__syscall_getegid32", || -> i32 { 0 }))?;
    map_err(linker.func_wrap(
        "env",
        "__syscall_statfs64",
        |mut caller: Caller<'_, HostState>, _path: i32, _size: i32, buf_ptr: i32| -> i32 {
            let mem = caller.data().memory;
            let mut buf = [0u8; 88];
            buf[4..8].copy_from_slice(&4096i32.to_le_bytes()); // f_bsize
            buf[8..16].copy_from_slice(&1_000_000u64.to_le_bytes()); // f_blocks
            buf[16..24].copy_from_slice(&900_000u64.to_le_bytes()); // f_bfree
            buf[24..32].copy_from_slice(&900_000u64.to_le_bytes()); // f_bavail
            write_bytes_raw(mem, &mut caller, buf_ptr, &buf);
            0
        },
    ))?;

    // Unused socket syscalls (PGlite uses pgl_set_rw_cbs instead of real sockets).
    for name in [
        "__syscall_accept4",
        "__syscall_bind",
        "__syscall_connect",
        "__syscall_listen",
        "__syscall_recvfrom",
        "__syscall_sendto",
        "__syscall_socket",
    ] {
        map_err(linker.func_wrap(
            "env",
            name,
            |_a: i32, _b: i32, _c: i32, _d: i32, _e: i32, _f: i32| -> i32 { -errno::ENOSYS },
        ))?;
    }

    Ok(())
}

/// Call an indirect function from `__indirect_function_table`, catching
/// Emscripten's `longjmp` sentinel and invoking `setThrew(1, 0)`.
fn invoke_indirect(
    caller: &mut Caller<'_, HostState>,
    index: i32,
    args: &[Val],
    results: &mut [Val],
) -> wasmtime::Result<()> {
    let table = caller
        .data()
        .table
        .ok_or_else(|| wasmtime::Error::msg("missing __indirect_function_table"))?;
    let elem = table
        .get(&mut *caller, index as u64)
        .ok_or_else(|| wasmtime::Error::msg(format!("table index {index} out of bounds")))?;
    let func = elem
        .unwrap_func()
        .ok_or_else(|| wasmtime::Error::msg(format!("table slot {index} is null")))?;

    match func.call(&mut *caller, args, results) {
        Ok(()) => Ok(()),
        Err(err) => {
            if format!("{err:?}").contains(LONGJMP_SENTINEL) {
                if let Some(set_threw) = caller.data().set_threw.clone() {
                    let _ = set_threw.call(&mut *caller, (1, 0));
                }
                for r in results.iter_mut() {
                    let zero = match &*r {
                        Val::I32(_) => Val::I32(0),
                        Val::I64(_) => Val::I64(0),
                        Val::F32(_) => Val::F32(0),
                        Val::F64(_) => Val::F64(0),
                        other => *other,
                    };
                    *r = zero;
                }
                Ok(())
            } else {
                Err(err)
            }
        }
    }
}

macro_rules! def_invoke {
    ($linker:expr, $name:expr, ret = void, args = [$($a:ident : $t:ty),*]) => {
        map_err($linker.func_wrap(
            "env",
            $name,
            |mut caller: Caller<'_, HostState>, idx: i32 $(, $a: $t)*| -> wasmtime::Result<()> {
                let args = [$(Val::from($a)),*];
                let mut results = [];
                invoke_indirect(&mut caller, idx, &args, &mut results)
            },
        ))?;
    };
    ($linker:expr, $name:expr, ret = i32, args = [$($a:ident : $t:ty),*]) => {
        map_err($linker.func_wrap(
            "env",
            $name,
            |mut caller: Caller<'_, HostState>, idx: i32 $(, $a: $t)*| -> wasmtime::Result<i32> {
                let args = [$(Val::from($a)),*];
                let mut results = [Val::I32(0)];
                invoke_indirect(&mut caller, idx, &args, &mut results)?;
                Ok(results[0].unwrap_i32())
            },
        ))?;
    };
    ($linker:expr, $name:expr, ret = i64, args = [$($a:ident : $t:ty),*]) => {
        map_err($linker.func_wrap(
            "env",
            $name,
            |mut caller: Caller<'_, HostState>, idx: i32 $(, $a: $t)*| -> wasmtime::Result<i64> {
                let args = [$(Val::from($a)),*];
                let mut results = [Val::I64(0)];
                invoke_indirect(&mut caller, idx, &args, &mut results)?;
                Ok(results[0].unwrap_i64())
            },
        ))?;
    };
    ($linker:expr, $name:expr, ret = f64, args = [$($a:ident : $t:ty),*]) => {
        map_err($linker.func_wrap(
            "env",
            $name,
            |mut caller: Caller<'_, HostState>, idx: i32 $(, $a: $t)*| -> wasmtime::Result<f64> {
                let args = [$(Val::from($a)),*];
                let mut results = [Val::F64(0)];
                invoke_indirect(&mut caller, idx, &args, &mut results)?;
                Ok(results[0].unwrap_f64())
            },
        ))?;
    };
}

fn register_invokes(linker: &mut Linker<HostState>) -> anyhow::Result<()> {
    def_invoke!(linker, "invoke_v", ret = void, args = []);
    def_invoke!(linker, "invoke_vi", ret = void, args = [a0: i32]);
    def_invoke!(linker, "invoke_vii", ret = void, args = [a0: i32, a1: i32]);
    def_invoke!(linker, "invoke_viii", ret = void, args = [a0: i32, a1: i32, a2: i32]);
    def_invoke!(linker, "invoke_viiii", ret = void, args = [a0: i32, a1: i32, a2: i32, a3: i32]);
    def_invoke!(linker, "invoke_viiiii", ret = void, args = [a0: i32, a1: i32, a2: i32, a3: i32, a4: i32]);
    def_invoke!(linker, "invoke_viiiiii", ret = void, args = [a0: i32, a1: i32, a2: i32, a3: i32, a4: i32, a5: i32]);
    def_invoke!(linker, "invoke_viiiiiii", ret = void, args = [a0: i32, a1: i32, a2: i32, a3: i32, a4: i32, a5: i32, a6: i32]);
    def_invoke!(linker, "invoke_viiiiiiii", ret = void, args = [a0: i32, a1: i32, a2: i32, a3: i32, a4: i32, a5: i32, a6: i32, a7: i32]);
    def_invoke!(linker, "invoke_viiiiiiiii", ret = void, args = [a0: i32, a1: i32, a2: i32, a3: i32, a4: i32, a5: i32, a6: i32, a7: i32, a8: i32]);
    def_invoke!(linker, "invoke_viiiiiiiiiiii", ret = void, args = [a0: i32, a1: i32, a2: i32, a3: i32, a4: i32, a5: i32, a6: i32, a7: i32, a8: i32, a9: i32, a10: i32, a11: i32]);
    def_invoke!(linker, "invoke_vj", ret = void, args = [a0: i64]);
    def_invoke!(linker, "invoke_vji", ret = void, args = [a0: i64, a1: i32]);
    def_invoke!(linker, "invoke_vjii", ret = void, args = [a0: i64, a1: i32, a2: i32]);
    def_invoke!(linker, "invoke_vjjii", ret = void, args = [a0: i64, a1: i64, a2: i32, a3: i32]);
    def_invoke!(linker, "invoke_vij", ret = void, args = [a0: i32, a1: i64]);
    def_invoke!(linker, "invoke_viji", ret = void, args = [a0: i32, a1: i64, a2: i32]);
    def_invoke!(linker, "invoke_vijiji", ret = void, args = [a0: i32, a1: i64, a2: i32, a3: i64, a4: i32]);
    def_invoke!(linker, "invoke_vijjii", ret = void, args = [a0: i32, a1: i64, a2: i64, a3: i32, a4: i32]);
    def_invoke!(linker, "invoke_viij", ret = void, args = [a0: i32, a1: i32, a2: i64]);
    def_invoke!(linker, "invoke_viiji", ret = void, args = [a0: i32, a1: i32, a2: i64, a3: i32]);
    def_invoke!(linker, "invoke_viijii", ret = void, args = [a0: i32, a1: i32, a2: i64, a3: i32, a4: i32]);
    def_invoke!(linker, "invoke_viijiiii", ret = void, args = [a0: i32, a1: i32, a2: i64, a3: i32, a4: i32, a5: i32, a6: i32]);
    def_invoke!(linker, "invoke_viiiji", ret = void, args = [a0: i32, a1: i32, a2: i32, a3: i64, a4: i32]);
    def_invoke!(linker, "invoke_vid", ret = void, args = [a0: i32, a1: f64]);

    def_invoke!(linker, "invoke_i", ret = i32, args = []);
    def_invoke!(linker, "invoke_ii", ret = i32, args = [a0: i32]);
    def_invoke!(linker, "invoke_iii", ret = i32, args = [a0: i32, a1: i32]);
    def_invoke!(linker, "invoke_iiii", ret = i32, args = [a0: i32, a1: i32, a2: i32]);
    def_invoke!(linker, "invoke_iiiii", ret = i32, args = [a0: i32, a1: i32, a2: i32, a3: i32]);
    def_invoke!(linker, "invoke_iiiiii", ret = i32, args = [a0: i32, a1: i32, a2: i32, a3: i32, a4: i32]);
    def_invoke!(linker, "invoke_iiiiiii", ret = i32, args = [a0: i32, a1: i32, a2: i32, a3: i32, a4: i32, a5: i32]);
    def_invoke!(linker, "invoke_iiiiiiii", ret = i32, args = [a0: i32, a1: i32, a2: i32, a3: i32, a4: i32, a5: i32, a6: i32]);
    def_invoke!(linker, "invoke_iiiiiiiii", ret = i32, args = [a0: i32, a1: i32, a2: i32, a3: i32, a4: i32, a5: i32, a6: i32, a7: i32]);
    def_invoke!(linker, "invoke_iiiiiiiiii", ret = i32, args = [a0: i32, a1: i32, a2: i32, a3: i32, a4: i32, a5: i32, a6: i32, a7: i32, a8: i32]);
    def_invoke!(linker, "invoke_iiiiiiiiiii", ret = i32, args = [a0: i32, a1: i32, a2: i32, a3: i32, a4: i32, a5: i32, a6: i32, a7: i32, a8: i32, a9: i32]);
    def_invoke!(linker, "invoke_iiiiiiiiiiiiii", ret = i32, args = [a0: i32, a1: i32, a2: i32, a3: i32, a4: i32, a5: i32, a6: i32, a7: i32, a8: i32, a9: i32, a10: i32, a11: i32, a12: i32]);
    // 18-param invoke exceeds Wasmtime's `IntoFunc` tuple limit of 16; bind dynamically via `func_new`.
    {
        let ty = wasmtime::FuncType::new(
            linker.engine(),
            std::iter::repeat_n(wasmtime::ValType::I32, 18),
            [wasmtime::ValType::I32],
        );
        map_err(linker.func_new(
            "env",
            "invoke_iiiiiiiiiiiiiiiiii",
            ty,
            |mut caller: Caller<'_, HostState>, params: &[Val], results: &mut [Val]| {
                let idx = params[0].unwrap_i32();
                invoke_indirect(&mut caller, idx, &params[1..], results)
            },
        ))?;
    }
    def_invoke!(linker, "invoke_ij", ret = i32, args = [a0: i64]);
    def_invoke!(linker, "invoke_ijji", ret = i32, args = [a0: i64, a1: i64, a2: i32]);
    def_invoke!(linker, "invoke_ijiiiii", ret = i32, args = [a0: i64, a1: i32, a2: i32, a3: i32, a4: i32, a5: i32]);
    def_invoke!(linker, "invoke_ijiiiiii", ret = i32, args = [a0: i64, a1: i32, a2: i32, a3: i32, a4: i32, a5: i32, a6: i32]);
    def_invoke!(linker, "invoke_iiji", ret = i32, args = [a0: i32, a1: i64, a2: i32]);
    def_invoke!(linker, "invoke_iijj", ret = i32, args = [a0: i32, a1: i64, a2: i64]);
    def_invoke!(linker, "invoke_iiij", ret = i32, args = [a0: i32, a1: i32, a2: i64]);
    def_invoke!(linker, "invoke_iiiij", ret = i32, args = [a0: i32, a1: i32, a2: i32, a3: i64]);
    def_invoke!(linker, "invoke_iiiiiji", ret = i32, args = [a0: i32, a1: i32, a2: i32, a3: i32, a4: i64, a5: i32]);
    def_invoke!(linker, "invoke_id", ret = i32, args = [a0: f64]);

    def_invoke!(linker, "invoke_j", ret = i64, args = []);
    def_invoke!(linker, "invoke_ji", ret = i64, args = [a0: i32]);
    def_invoke!(linker, "invoke_jii", ret = i64, args = [a0: i32, a1: i32]);
    def_invoke!(linker, "invoke_jij", ret = i64, args = [a0: i32, a1: i64]);
    def_invoke!(linker, "invoke_jiiii", ret = i64, args = [a0: i32, a1: i32, a2: i32, a3: i32]);
    def_invoke!(linker, "invoke_jiiiiii", ret = i64, args = [a0: i32, a1: i32, a2: i32, a3: i32, a4: i32, a5: i32]);
    def_invoke!(linker, "invoke_jiiiiiiiii", ret = i64, args = [a0: i32, a1: i32, a2: i32, a3: i32, a4: i32, a5: i32, a6: i32, a7: i32, a8: i32]);

    def_invoke!(linker, "invoke_di", ret = f64, args = [a0: i32]);
    Ok(())
}

trait MemCopy {
    fn clone_mem(&self) -> Option<wasmtime::Memory>;
}
impl MemCopy for HostState {
    fn clone_mem(&self) -> Option<wasmtime::Memory> {
        self.memory
    }
}

fn read_bytes_raw(
    mem: Option<wasmtime::Memory>,
    store: &impl wasmtime::AsContext,
    ptr: i32,
    len: usize,
) -> Vec<u8> {
    let Some(mem) = mem else { return Vec::new() };
    let data = mem.data(store);
    let start = ptr as usize;
    let end = start.saturating_add(len).min(data.len());
    if start >= end {
        Vec::new()
    } else {
        data[start..end].to_vec()
    }
}

fn read_u32_raw(mem: Option<wasmtime::Memory>, store: &impl wasmtime::AsContext, ptr: i32) -> u32 {
    let b = read_bytes_raw(mem, store, ptr, 4);
    if b.len() < 4 {
        0
    } else {
        u32::from_le_bytes([b[0], b[1], b[2], b[3]])
    }
}

fn write_bytes_raw(
    mem: Option<wasmtime::Memory>,
    store: &mut impl wasmtime::AsContextMut,
    ptr: i32,
    bytes: &[u8],
) {
    let Some(mem) = mem else { return };
    let data = mem.data_mut(store);
    let start = ptr as usize;
    let end = start.saturating_add(bytes.len());
    if end <= data.len() {
        data[start..end].copy_from_slice(bytes);
    }
}

fn write_u32_raw(
    mem: Option<wasmtime::Memory>,
    store: &mut impl wasmtime::AsContextMut,
    ptr: i32,
    val: u32,
) {
    write_bytes_raw(mem, store, ptr, &val.to_le_bytes());
}

fn write_stat64_raw(
    mem: Option<wasmtime::Memory>,
    store: &mut impl wasmtime::AsContextMut,
    ptr: i32,
    node: &pogdb_vfs::Node,
) {
    // Exact Emscripten `SYSCALLS.writeStat` layout (96 bytes).
    let mut buf = [0u8; 96];
    buf[0..4].copy_from_slice(&1u32.to_le_bytes()); // st_dev
    buf[4..8].copy_from_slice(&node.mode.to_le_bytes()); // st_mode
    let nlink: u32 = if node.is_dir() { 2 } else { 1 };
    buf[8..12].copy_from_slice(&nlink.to_le_bytes()); // st_nlink
    // st_uid (12), st_gid (16), st_rdev (20) = 0
    buf[24..32].copy_from_slice(&(node.size() as i64).to_le_bytes()); // st_size
    buf[32..36].copy_from_slice(&4096i32.to_le_bytes()); // st_blksize
    let blocks = node.size().div_ceil(4096) as i32;
    buf[36..40].copy_from_slice(&blocks.to_le_bytes()); // st_blocks
    let now = unix_seconds();
    for off in [40usize, 56, 72] {
        buf[off..off + 8].copy_from_slice(&now.to_le_bytes());
    }
    buf[88..96].copy_from_slice(&node.ino.to_le_bytes()); // st_ino
    write_bytes_raw(mem, store, ptr, &buf);
}

fn write_utc_tm(caller: &mut Caller<'_, HostState>, time_t: i64, tm_ptr: i32) {
    // Civil date conversion from Unix timestamp (Howard Hinnant's algorithm).
    let days = time_t.div_euclid(86_400);
    let secs = time_t.rem_euclid(86_400);
    let hour = (secs / 3600) as i32;
    let min = ((secs % 3600) / 60) as i32;
    let sec = (secs % 60) as i32;

    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as i32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as i32;
    let year = (if m <= 2 { y + 1 } else { y }) - 1900;
    let wday = ((days + 4).rem_euclid(7)) as i32;
    let yday = ((doy + 59) % 365) as i32;

    let mut buf = [0u8; 44];
    for (i, v) in [sec, min, hour, d, m - 1, year as i32, wday, yday, 0]
        .into_iter()
        .enumerate()
    {
        buf[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    let mem = caller.data().memory;
    write_bytes_raw(mem, caller, tm_ptr, &buf);
}
