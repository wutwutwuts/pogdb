//! High-level PGlite engine lifecycle: AOT `.cwasm` caching, `initdb`,
//! protocol callback registration, and raw Postgres v3 exchange.

use std::path::Path;
use std::time::Instant;

use anyhow::{Result, anyhow};
use pogdb_vfs::MemVfs;
use wasmtime::{Caller, Engine, Func, Instance, Module, Ref, Store, TypedFunc};

use crate::host::HostState;
use crate::{extract_exit_code, instantiate_module};

/// Load a module from its `.cwasm` AOT cache if present, otherwise compile
/// and write the cache file atomically.
pub fn load_or_compile_module(
    engine: &Engine,
    wasm_path: &Path,
    cache_dir: &Path,
) -> Result<(Module, bool, u64)> {
    let stem = wasm_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("module");
    let cwasm_path = cache_dir.join(format!("{stem}.cwasm"));
    let started = Instant::now();

    if cwasm_path.exists() {
        // SAFETY: cache files are generated exclusively by this binary/engine in cache_dir.
        if let Ok(module) = unsafe { Module::deserialize_file(engine, &cwasm_path) } {
            return Ok((module, true, started.elapsed().as_millis() as u64));
        }
    }

    let module = Module::from_file(engine, wasm_path)
        .map_err(|e| anyhow!("failed to compile {}: {e}", wasm_path.display()))?;
    let compile_ms = started.elapsed().as_millis() as u64;

    if std::fs::create_dir_all(cache_dir).is_ok()
        && let Ok(bytes) = module.serialize()
    {
        let tmp = cwasm_path.with_extension("cwasm.tmp");
        if std::fs::write(&tmp, bytes).is_ok() {
            let _ = std::fs::rename(&tmp, &cwasm_path);
        }
    }

    Ok((module, false, compile_ms))
}

/// Allocate argv in guest memory via `malloc` and call `__wasm_call_ctors` +
/// `__main_argc_argv(argc, argv)`. Returns exit code if the guest called `exit(code)`.
pub fn call_main(
    store: &mut Store<HostState>,
    instance: &Instance,
    args: &[&str],
) -> Result<i32> {
    if let Ok(ctors) = instance.get_typed_func::<(), ()>(&mut *store, "__wasm_call_ctors") {
        let _ = ctors.call(&mut *store, ());
    }

    let malloc = instance
        .get_typed_func::<(i32,), i32>(&mut *store, "malloc")
        .map_err(|e| anyhow!("missing malloc export: {e}"))?;
    let main_fn = instance
        .get_typed_func::<(i32, i32), i32>(&mut *store, "__main_argc_argv")
        .map_err(|e| anyhow!("missing __main_argc_argv export: {e}"))?;

    let argc = args.len() as i32;
    let argv_ptr = malloc
        .call(&mut *store, (((args.len() + 1) * 4) as i32,))
        .map_err(|e| anyhow!("malloc(argv) failed: {e}"))?;

    let mem = store
        .data()
        .memory
        .ok_or_else(|| anyhow!("missing guest linear memory"))?;
    for (i, arg) in args.iter().enumerate() {
        let mut bytes = arg.as_bytes().to_vec();
        bytes.push(0);
        let arg_ptr = malloc
            .call(&mut *store, (bytes.len() as i32,))
            .map_err(|e| anyhow!("malloc(arg) failed: {e}"))?;
        let data = mem.data_mut(&mut *store);
        let start = arg_ptr as usize;
        data[start..start + bytes.len()].copy_from_slice(&bytes);
        let slot = (argv_ptr + (i * 4) as i32) as usize;
        data[slot..slot + 4].copy_from_slice(&(arg_ptr as u32).to_le_bytes());
    }
    let end_slot = (argv_ptr + (args.len() * 4) as i32) as usize;
    mem.data_mut(&mut *store)[end_slot..end_slot + 4].copy_from_slice(&0u32.to_le_bytes());

    // Also check Debug formatting in case the sentinel is wrapped in a backtrace.
    match main_fn.call(&mut *store, (argc, argv_ptr)) {
        Ok(code) => Ok(code),
        Err(err) => {
            if let Some(code) = extract_exit_code(&err) {
                Ok(code)
            } else {
                Err(anyhow!("guest main trapped: {err:?}"))
            }
        }
    }
}

/// Register host `read_cb(ptr, len) -> i32` and `write_cb(ptr, len) -> i32` into
/// `__indirect_function_table` and wire them to `pgl_set_rw_cbs`.
pub fn register_rw_callbacks(
    store: &mut Store<HostState>,
    instance: &Instance,
) -> Result<(u64, u64)> {
    let table = store
        .data()
        .table
        .ok_or_else(|| anyhow!("missing __indirect_function_table export"))?;

    let read_fn = Func::wrap(
        &mut *store,
        |mut caller: Caller<'_, HostState>, ptr: i32, max_len: i32| -> i32 {
            let max_len = max_len.max(0) as usize;
            let (chunk, n) = {
                let state = caller.data_mut();
                let avail = state.read_buf.len().saturating_sub(state.read_pos);
                let n = avail.min(max_len);
                let chunk = state.read_buf[state.read_pos..state.read_pos + n].to_vec();
                state.read_pos += n;
                (chunk, n)
            };
            if n > 0
                && let Some(mem) = caller.data().memory
            {
                let data = mem.data_mut(&mut caller);
                let start = ptr as usize;
                if start + n <= data.len() {
                    data[start..start + n].copy_from_slice(&chunk);
                }
            }
            n as i32
        },
    );

    let write_fn = Func::wrap(
        &mut *store,
        |mut caller: Caller<'_, HostState>, ptr: i32, len: i32| -> i32 {
            let len = len.max(0) as usize;
            let chunk = caller.data().read_bytes(&caller, ptr, len);
            let n = chunk.len();
            caller.data_mut().write_buf.extend_from_slice(&chunk);
            n as i32
        },
    );

    let read_idx = table
        .grow(&mut *store, 1, Ref::Func(Some(read_fn)))
        .map_err(|e| anyhow!("failed to grow table for read_cb: {e}"))?;
    let write_idx = table
        .grow(&mut *store, 1, Ref::Func(Some(write_fn)))
        .map_err(|e| anyhow!("failed to grow table for write_cb: {e}"))?;

    let set_rw = instance
        .get_typed_func::<(i32, i32), ()>(&mut *store, "pgl_set_rw_cbs")
        .map_err(|e| anyhow!("missing pgl_set_rw_cbs export: {e}"))?;
    set_rw
        .call(&mut *store, (read_idx as i32, write_idx as i32))
        .map_err(|e| anyhow!("pgl_set_rw_cbs failed: {e}"))?;

    Ok((read_idx, write_idx))
}

/// Live embedded PGlite instance driven directly through `pgl_set_rw_cbs`.
pub struct PGliteSession {
    storage: Option<pogdb_vfs::Storage>,
    failed: bool,
    store: Store<HostState>,
    loop_once: TypedFunc<(), ()>,
    long_jmp: TypedFunc<(), ()>,
    send_rfq: TypedFunc<(), ()>,
    pq_flush: TypedFunc<(), ()>,
    remaining: TypedFunc<(), i32>,
    stack_get: Option<TypedFunc<(), i32>>,
    stack_restore: Option<TypedFunc<(i32,), ()>>,
}

impl PGliteSession {
    /// Boot `pglite.wasm` over a `MemVfs` that already contains an initialized PGDATA.
    pub fn boot(engine: &Engine, pglite_mod: &Module, mut vfs: MemVfs) -> Result<Self> {
        // Single-user PGlite accepts connections via host wire-protocol hooks;
        // auth for loopback/LAN is terminated by `pogdb-proxy`.
        vfs.write_file(
            "/tmp/pglite/base/pg_hba.conf",
            b"local all all trust\n".to_vec(),
        );
        let (mut store, instance) = instantiate_module(engine, pglite_mod, vfs, true)?;
        register_rw_callbacks(&mut store, &instance)?;

        // Activate PGlite single-user mode so `call_main` returns PGLITE_EXIT_ALIVE (99)
        // instead of shutting down immediately.
        if let Ok(set_active) =
            instance.get_typed_func::<(i32,), i32>(&mut store, "pgl_setPGliteActive")
        {
            let _ = set_active.call(&mut store, (1,));
        }

        // PGlite single-user args matching `@electric-sql/pglite`.
        let args = [
            "/pglite/bin/postgres",
            "--single",
            "-F",
            "-O",
            "-j",
            "-c",
            "io_method=sync",
            "-c",
            "exit_on_error=false",
            "-D",
            "/tmp/pglite/base",
            "postgres",
        ];
        let code = call_main(&mut store, &instance, &args).map_err(|err| {
            let stderr = String::from_utf8_lossy(&store.data().vfs.stderr).into_owned();
            anyhow!("pglite call_main failed: {err}\nstderr:\n{stderr}")
        })?;

        anyhow::ensure!(code == 99, "unexpected postgres exit {code}: {}", String::from_utf8_lossy(&store.data().vfs.stderr));
        let start = instance
            .get_typed_func::<(), ()>(&mut store, "pgl_startPGlite")
            .map_err(|e| anyhow!("missing pgl_startPGlite export: {e}"))?;
        if let Err(err) = start.call(&mut store, ()) {
            let stderr = String::from_utf8_lossy(&store.data().vfs.stderr).into_owned();
            return Err(anyhow!(
                "pgl_startPGlite failed (call_main_code={code}, exit={:?}): {err:?}\nstderr:\n{stderr}",
                store.data().exit_code
            ));
        }

        // Process a minimal Postgres v3 StartupMessage before accepting queries.
        if let (Ok(get_port), Ok(proc_startup)) = (
            instance.get_typed_func::<(), i32>(&mut store, "pgl_getMyProcPort"),
            instance.get_typed_func::<(i32, i32, i32, i32), i32>(&mut store, "ProcessStartupPacket"),
        ) {
            let startup = encode_startup_message("postgres", "postgres");
            let state = store.data_mut();
            state.read_buf.clear();
            state.read_buf.extend_from_slice(&startup);
            state.read_pos = 0;
            state.write_buf.clear();
            let port = get_port.call(&mut store, ()).unwrap_or(0);
            let _ = proc_startup.call(&mut store, (port, 1, 1, 0));
        }

        let loop_once = instance
            .get_typed_func::<(), ()>(&mut store, "PostgresMainLoopOnce")
            .map_err(|e| anyhow!("missing PostgresMainLoopOnce: {e}"))?;
        let long_jmp = instance
            .get_typed_func::<(), ()>(&mut store, "PostgresMainLongJmp")
            .map_err(|e| anyhow!("missing PostgresMainLongJmp: {e}"))?;
        let send_rfq = instance
            .get_typed_func::<(), ()>(&mut store, "PostgresSendReadyForQueryIfNecessary")
            .map_err(|e| anyhow!("missing PostgresSendReadyForQueryIfNecessary: {e}"))?;
        let pq_flush = instance
            .get_typed_func::<(), ()>(&mut store, "pgl_pq_flush")
            .map_err(|e| anyhow!("missing pgl_pq_flush: {e}"))?;
        let remaining = instance
            .get_typed_func::<(), i32>(&mut store, "pq_buffer_remaining_data")
            .map_err(|e| anyhow!("missing pq_buffer_remaining_data: {e}"))?;
        let stack_get = instance
            .get_typed_func::<(), i32>(&mut store, "emscripten_stack_get_current")
            .ok();
        let stack_restore = instance
            .get_typed_func::<(i32,), ()>(&mut store, "_emscripten_stack_restore")
            .ok();

        Ok(Self {
            store,
            loop_once,
            long_jmp,
            send_rfq,
            pq_flush,
            remaining,
            stack_get,
            stack_restore,
            storage: None,
            failed: false,
        })
    }

    pub fn replace_data(&mut self, mut next: Self) -> Result<()> {
        let storage = self.storage.as_ref().ok_or_else(|| anyhow!("No storage"))?;
        storage.save(next.vfs())?;
        next.attach_storage(self.storage.take().unwrap());
        *self = next;
        Ok(())
    }

    pub fn attach_storage(&mut self, storage: pogdb_vfs::Storage) {
        self.store.data_mut().vfs.pgdata_written = false;
        self.storage = Some(storage);
    }

    pub fn release_storage(&mut self) {
        self.storage = None;
    }

    /// Flush any committed dirty shared buffers to `MemVfs` (when idle) and
    /// return a clean in-memory VFS snapshot ready to boot a read-only replica.
    pub fn snapshot_committed_vfs(&mut self) -> Result<MemVfs> {
        if self.vfs().pgdata_written {
            let result = self.execute(&encode_simple_query("CHECKPOINT"))?;
            anyhow::ensure!(
                result.ends_with(b"Z\0\0\0\x05I")
                    && parse_backend_frames(&result)
                        .iter()
                        .any(|(tag, bytes)| *tag == 'C' && bytes == b"CHECKPOINT\0"),
                "snapshot checkpoint failed"
            );
            if let Some(storage) = &self.storage {
                storage.save(self.vfs())?;
            }
            self.store.data_mut().vfs.pgdata_written = false;
        }
        Ok(self.vfs().snapshot_clean())
    }

    /// Publish a complete image before acknowledging a completed transaction.
    /// A failed save invalidates this backend so later queries cannot silently
    /// publish changes whose acknowledgement failed.
    pub fn exec_protocol_raw(&mut self, request: &[u8]) -> Result<Vec<u8>> {
        anyhow::ensure!(!self.failed, "backend failed, restart pogdb");
        self.failed = true;
        // Interrupt any spinning WASM execution after 30s (300 * 100ms ticks) so
        // the scheduler watchdog can recover the backend cleanly without force-kill.
        const QUERY_EPOCH_DEADLINE: u64 = 300;
        self.store.set_epoch_deadline(QUERY_EPOCH_DEADLINE);
        let reply = self.execute(request);
        self.store.set_epoch_deadline(u64::MAX / 2);
        let reply = reply?;
        // A flushed WAL record is part of PGDATA even if PostgreSQL still
        // holds the corresponding heap page in shared buffers.
        if self.storage.is_some() && self.vfs().pgdata_written {
            let idle = reply.ends_with(b"Z\0\0\0\x05I");
            let complete = matches!(request.first(), Some(b'Q' | b'c' | b'f'))
                || request.ends_with(b"S\0\0\0\x04");
            if idle && complete {
                self.store.set_epoch_deadline(QUERY_EPOCH_DEADLINE);
                let result = self.execute(&encode_simple_query("CHECKPOINT"));
                self.store.set_epoch_deadline(u64::MAX / 2);
                let result = result?;
                anyhow::ensure!(
                    result.ends_with(b"Z\0\0\0\x05I")
                        && parse_backend_frames(&result).iter()
                            .any(|(tag, bytes)| *tag == 'C' && bytes == b"CHECKPOINT\0"),
                    "checkpoint failed: {}", String::from_utf8_lossy(&result)
                );
            }
            if let Some(storage) = &self.storage {
                let save_start = Instant::now();
                storage.save(self.vfs())?;
                let ms = save_start.elapsed().as_millis();
                if ms > 1000 {
                    eprintln!("pogdb: slow cluster.zst save ({ms} ms)");
                }
            }
            self.store.data_mut().vfs.pgdata_written = false;
        }
        self.store.data_mut().vfs.stderr.clear();
        self.failed = false;
        Ok(reply)
    }

    /// Feed raw Postgres v3 frontend message bytes and return backend response bytes.
    fn execute(&mut self, request: &[u8]) -> Result<Vec<u8>> {
        let state = self.store.data_mut();
        state.read_buf.clear();
        state.read_buf.extend_from_slice(request);
        state.read_pos = 0;
        state.write_buf.clear();

        if request.first() == Some(&b'X') {
            return Ok(Vec::new());
        }

        let mut guard = 0usize;
        while self.store.data().read_pos < self.store.data().read_buf.len()
            || self.remaining.call(&mut self.store, ()).unwrap_or(0) > 0
        {
            guard += 1;
            if guard > 10_000 {
                return Err(anyhow!("protocol loop exceeded safety limit"));
            }
            let sp = self
                .stack_get
                .as_ref()
                .and_then(|f| f.call(&mut self.store, ()).ok());
            if let Err(err) = self.loop_once.call(&mut self.store, ()) {
                if let (Some(sp), Some(restore)) = (sp, &self.stack_restore) {
                    let _ = restore.call(&mut self.store, (sp,));
                }
                // PGlite signals POSTGRES_MAIN_LONGJMP via exit(100) on SQL errors.
                if extract_exit_code(&err)==Some(100) || format!("{err:?}").contains("__POGDB_LONGJMP__") {
                    self.store.data_mut().exit_code=None;
                    let _ = self.long_jmp.call(&mut self.store, ());
                } else {
                    let stderr = self.stderr();
                    return Err(anyhow!(
                        "PostgresMainLoopOnce trapped: {err:?}\nstderr:\n{stderr}\nwrote={} bytes",
                        self.store.data().write_buf.len()
                    ));
                }
            }
        }

        let _ = self.send_rfq.call(&mut self.store, ());
        let _ = self.pq_flush.call(&mut self.store, ());

        Ok(std::mem::take(&mut self.store.data_mut().write_buf))
    }

    pub fn vfs(&self) -> &MemVfs {
        &self.store.data().vfs
    }

    pub fn stderr(&self) -> String {
        String::from_utf8_lossy(&self.store.data().vfs.stderr).into_owned()
    }
}

/// Execute `initdb.wasm` with `pgl_set_system_fn`, `pgl_set_popen_fn`, and
/// `pgl_set_pclose_fn` wired to run `pglite.wasm` in-process over the shared `MemVfs`.
pub fn run_initdb(
    engine: &Engine,
    initdb_mod: &Module,
    pglite_mod: &Module,
    mut vfs: MemVfs,
) -> Result<(MemVfs, String, String)> {
    vfs.mkdir_all("/tmp/pglite/base");
    vfs.write_file("/tmp/pogdb_pipe_in", Vec::new());
    vfs.write_file("/tmp/pogdb_pipe_out", Vec::new());

    let (mut store, instance) = instantiate_module(engine, initdb_mod, vfs, false)?;
    let table = store
        .data()
        .table
        .ok_or_else(|| anyhow!("initdb.wasm missing __indirect_function_table"))?;
    let mem = store
        .data()
        .memory
        .ok_or_else(|| anyhow!("initdb.wasm missing memory"))?;

    let malloc = instance
        .get_typed_func::<(i32,), i32>(&mut store, "malloc")
        .map_err(|e| anyhow!("initdb missing malloc: {e}"))?;
    let fopen = instance
        .get_typed_func::<(i32, i32), i32>(&mut store, "fopen")
        .map_err(|e| anyhow!("initdb missing fopen: {e}"))?;
    let fflush = instance
        .get_typed_func::<(i32,), i32>(&mut store, "fflush")
        .map_err(|e| anyhow!("initdb missing fflush: {e}"))?;
    let fclose = instance
        .get_typed_func::<(i32,), i32>(&mut store, "fclose")
        .map_err(|e| anyhow!("initdb missing fclose: {e}"))?;
    let pclose_orig = instance
        .get_typed_func::<(i32,), i32>(&mut store, "pclose")
        .map_err(|e| anyhow!("initdb missing pclose: {e}"))?;

    let alloc_cstr = |store: &mut Store<HostState>, s: &str| -> Result<i32> {
        let mut bytes = s.as_bytes().to_vec();
        bytes.push(0);
        let ptr = malloc
            .call(&mut *store, (bytes.len() as i32,))
            .map_err(|e| anyhow!("malloc failed: {e}"))?;
        let data = mem.data_mut(&mut *store);
        data[ptr as usize..ptr as usize + bytes.len()].copy_from_slice(&bytes);
        Ok(ptr)
    };

    let pipe_in_path = alloc_cstr(&mut store, "/tmp/pogdb_pipe_in")?;
    let pipe_out_path = alloc_cstr(&mut store, "/tmp/pogdb_pipe_out")?;
    let mode_r = alloc_cstr(&mut store, "r")?;
    let mode_w = alloc_cstr(&mut store, "w")?;

    #[derive(Default)]
    struct PopState {
        pending_args: Vec<String>,
        pending_write: bool,
        last_fp: i32,
        last_status: i32,
    }
    let pop_state = std::sync::Arc::new(std::sync::Mutex::new(PopState::default()));

    let run_pg_child = {
        let engine = engine.clone();
        let pglite_mod = pglite_mod.clone();
        move |vfs: &mut MemVfs, cmd: &str, stdin_bytes: Vec<u8>| -> (i32, Vec<u8>) {
            let argv = parse_shell_args(cmd);
            if argv.is_empty() {
                return (1, Vec::new());
            }
            let mut child_vfs = vfs.take_fs_for_child();
            child_vfs.stdin = stdin_bytes;
            child_vfs.stdin_pos = 0;

            let exit_code;
            let stdout;
            match instantiate_module(&engine, &pglite_mod, child_vfs, true) {
                Ok((mut child_store, child_inst)) => {
                    // Provide minimal `popen("locale -a", "r")` for `pg_import_system_collations`.
                    let _ = register_child_locale_popen(&mut child_store, &child_inst);
                    let arg_refs: Vec<&str> = argv.iter().map(String::as_str).collect();
                    match call_main(&mut child_store, &child_inst, &arg_refs) {
                        Ok(code) => exit_code = code,
                        Err(err) => {
                            let msg = format!(
                                "child postgres error (exit={:?}): {err:#}\n",
                                child_store.data().exit_code
                            );
                            vfs.stderr.extend_from_slice(msg.as_bytes());
                            exit_code = child_store.data().exit_code.unwrap_or(1);
                        }
                    }
                    stdout = std::mem::take(&mut child_store.data_mut().vfs.stdout);
                    let stderr = std::mem::take(&mut child_store.data_mut().vfs.stderr);
                    if !stderr.is_empty() {
                        vfs.stderr.extend_from_slice(&stderr);
                    }
                    let returned_vfs = std::mem::take(&mut child_store.data_mut().vfs);
                    vfs.restore_fs_from_child(returned_vfs);
                }
                Err(err) => {
                    let msg = format!("failed to instantiate child postgres: {err}\n");
                    vfs.stderr.extend_from_slice(msg.as_bytes());
                    exit_code = 1;
                    stdout = Vec::new();
                }
            }
            (exit_code, stdout)
        }
    };

    // system(cmd_ptr) -> i32
    let run_pg_sys = run_pg_child.clone();
    let system_cb = Func::wrap(
        &mut store,
        move |mut caller: Caller<'_, HostState>, cmd_ptr: i32| -> i32 {
            let cmd = caller.data().read_cstr(&caller, cmd_ptr);
            let (code, _out) = run_pg_sys(&mut caller.data_mut().vfs, &cmd, Vec::new());
            code
        },
    );

    // popen(cmd_ptr, mode_ptr) -> FILE*
    let run_pg_pop = run_pg_child.clone();
    let pop_state_open = pop_state.clone();
    let fopen_pop = fopen.clone();
    let popen_cb = Func::wrap(
        &mut store,
        move |mut caller: Caller<'_, HostState>, cmd_ptr: i32, mode_ptr: i32| -> i32 {
            let cmd = caller.data().read_cstr(&caller, cmd_ptr);
            let mode = caller.data().read_cstr(&caller, mode_ptr);
            if mode.starts_with('r') {
                let (code, out) = run_pg_pop(&mut caller.data_mut().vfs, &cmd, Vec::new());
                caller.data_mut().vfs.write_file("/tmp/pogdb_pipe_out", out);
                let fp = fopen_pop
                    .call(&mut caller, (pipe_out_path, mode_r))
                    .unwrap_or(0);
                if let Ok(mut st) = pop_state_open.lock() {
                    st.pending_write = false;
                    st.last_fp = fp;
                    st.last_status = code;
                }
                fp
            } else if mode.starts_with('w') {
                caller
                    .data_mut()
                    .vfs
                    .write_file("/tmp/pogdb_pipe_in", Vec::new());
                let fp = fopen_pop
                    .call(&mut caller, (pipe_in_path, mode_w))
                    .unwrap_or(0);
                if let Ok(mut st) = pop_state_open.lock() {
                    st.pending_args = parse_shell_args(&cmd);
                    st.pending_write = true;
                    st.last_fp = fp;
                    st.last_status = 0;
                }
                fp
            } else {
                0
            }
        },
    );

    // pclose(fp) -> i32
    let run_pg_close = run_pg_child;
    let pop_state_close = pop_state;
    let pclose_cb = Func::wrap(
        &mut store,
        move |mut caller: Caller<'_, HostState>, fp: i32| -> i32 {
            let (is_ours, pending_write, pending_args, last_status) = match pop_state_close.lock() {
                Ok(mut st) if fp == st.last_fp && fp != 0 => {
                    let pw = st.pending_write;
                    let args = std::mem::take(&mut st.pending_args);
                    st.pending_write = false;
                    st.last_fp = 0;
                    (true, pw, args, st.last_status)
                }
                _ => (false, false, Vec::new(), 0),
            };
            if !is_ours {
                return pclose_orig.call(&mut caller, (fp,)).unwrap_or(-1);
            }
            let _ = fflush.call(&mut caller, (fp,));
            let _ = fclose.call(&mut caller, (fp,));
            if pending_write {
                let stdin_bytes = caller
                    .data()
                    .vfs
                    .read_file("/tmp/pogdb_pipe_in")
                    .map(|b| b.to_vec())
                    .unwrap_or_default();
                let cmd = pending_args.join(" ");
                let (code, _out) = run_pg_close(&mut caller.data_mut().vfs, &cmd, stdin_bytes);
                code
            } else {
                last_status
            }
        },
    );

    let sys_idx = table
        .grow(&mut store, 1, Ref::Func(Some(system_cb)))
        .map_err(|e| anyhow!("grow table system_cb: {e}"))?;
    let pop_idx = table
        .grow(&mut store, 1, Ref::Func(Some(popen_cb)))
        .map_err(|e| anyhow!("grow table popen_cb: {e}"))?;
    let pcl_idx = table
        .grow(&mut store, 1, Ref::Func(Some(pclose_cb)))
        .map_err(|e| anyhow!("grow table pclose_cb: {e}"))?;

    instance
        .get_typed_func::<(i32,), ()>(&mut store, "pgl_set_system_fn")
        .map_err(|e| anyhow!("missing pgl_set_system_fn: {e}"))?
        .call(&mut store, (sys_idx as i32,))
        .map_err(|e| anyhow!("pgl_set_system_fn failed: {e}"))?;
    instance
        .get_typed_func::<(i32,), ()>(&mut store, "pgl_set_popen_fn")
        .map_err(|e| anyhow!("missing pgl_set_popen_fn: {e}"))?
        .call(&mut store, (pop_idx as i32,))
        .map_err(|e| anyhow!("pgl_set_popen_fn failed: {e}"))?;
    instance
        .get_typed_func::<(i32,), ()>(&mut store, "pgl_set_pclose_fn")
        .map_err(|e| anyhow!("missing pgl_set_pclose_fn: {e}"))?
        .call(&mut store, (pcl_idx as i32,))
        .map_err(|e| anyhow!("pgl_set_pclose_fn failed: {e}"))?;

    let code_res = call_main(
        &mut store,
        &instance,
        &[
            "/pglite/bin/initdb",
            "-D",
            "/tmp/pglite/base",
            "-U",
            "postgres",
            "-E",
            "UTF8",
            "--no-locale",
            "-A",
            "trust",
        ],
    );

    let stdout = String::from_utf8_lossy(&store.data().vfs.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&store.data().vfs.stderr).into_owned();
    let code = match code_res {
        Ok(c) => c,
        Err(err) => {
            return Err(anyhow!("{err}\nstderr:\n{stderr}\nstdout:\n{stdout}"));
        }
    };
    if code != 0 {
        return Err(anyhow!("initdb exited with {code}\nstderr:\n{stderr}\nstdout:\n{stdout}"));
    }

    let final_vfs = std::mem::take(&mut store.data_mut().vfs);
    Ok((final_vfs, stdout, stderr))
}

/// Wire `pgl_set_popen_fn` / `pgl_set_pclose_fn` on a child `pglite.wasm` so
/// `pg_import_system_collations` (`locale -a`) returns cleanly during `initdb`.
fn register_child_locale_popen(store: &mut Store<HostState>, instance: &Instance) -> Result<()> {
    let table = store
        .data()
        .table
        .ok_or_else(|| anyhow!("missing __indirect_function_table"))?;
    let mem = store
        .data()
        .memory
        .ok_or_else(|| anyhow!("missing memory"))?;
    let malloc = instance
        .get_typed_func::<(i32,), i32>(&mut *store, "malloc")
        .map_err(|e| anyhow!("{e}"))?;
    let fopen = instance
        .get_typed_func::<(i32, i32), i32>(&mut *store, "fopen")
        .map_err(|e| anyhow!("{e}"))?;
    let fclose = instance
        .get_typed_func::<(i32,), i32>(&mut *store, "fclose")
        .map_err(|e| anyhow!("{e}"))?;

    store
        .data_mut()
        .vfs
        .write_file("/tmp/pogdb_locale", b"C\nPOSIX\n".to_vec());

    let alloc = |store: &mut Store<HostState>, s: &str| -> Result<i32> {
        let mut b = s.as_bytes().to_vec();
        b.push(0);
        let p = malloc.call(&mut *store, (b.len() as i32,)).map_err(|e| anyhow!("{e}"))?;
        let d = mem.data_mut(&mut *store);
        d[p as usize..p as usize + b.len()].copy_from_slice(&b);
        Ok(p)
    };
    let locale_path = alloc(store, "/tmp/pogdb_locale")?;
    let mode_r = alloc(store, "r")?;
    let last_fp = std::sync::Arc::new(std::sync::Mutex::new(0i32));
    let last_fp_c = last_fp.clone();

    let popen_cb = Func::wrap(
        &mut *store,
        move |mut caller: Caller<'_, HostState>, _cmd_ptr: i32, _mode_ptr: i32| -> i32 {
            let fp = fopen.call(&mut caller, (locale_path, mode_r)).unwrap_or(0);
            if let Ok(mut g) = last_fp.lock() {
                *g = fp;
            }
            fp
        },
    );
    let pclose_cb = Func::wrap(
        &mut *store,
        move |mut caller: Caller<'_, HostState>, fp: i32| -> i32 {
            if let Ok(mut g) = last_fp_c.lock()
                && *g == fp
                && fp != 0
            {
                *g = 0;
                let _ = fclose.call(&mut caller, (fp,));
                return 0;
            }
            0
        },
    );

    let pop_idx = table.grow(&mut *store, 1, Ref::Func(Some(popen_cb))).map_err(|e| anyhow!("{e}"))?;
    let pcl_idx = table.grow(&mut *store, 1, Ref::Func(Some(pclose_cb))).map_err(|e| anyhow!("{e}"))?;
    instance
        .get_typed_func::<(i32,), ()>(&mut *store, "pgl_set_popen_fn")
        .map_err(|e| anyhow!("{e}"))?
        .call(&mut *store, (pop_idx as i32,))
        .map_err(|e| anyhow!("{e}"))?;
    instance
        .get_typed_func::<(i32,), ()>(&mut *store, "pgl_set_pclose_fn")
        .map_err(|e| anyhow!("{e}"))?
        .call(&mut *store, (pcl_idx as i32,))
        .map_err(|e| anyhow!("{e}"))?;
    Ok(())
}

/// Minimal POSIX-like command tokenizer for `initdb`'s `popen`/`system` calls.
/// Strips simple shell redirections like `> /dev/null` or `2>&1`.
pub fn parse_shell_args(cmd: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut skip_next = false;

    let push_tok = |tok: &mut String, out: &mut Vec<String>, skip: &mut bool| {
        if tok.is_empty() {
            return;
        }
        let s = std::mem::take(tok);
        if *skip {
            *skip = false;
            return;
        }
        if s == ">" || s == ">>" || s == "2>" || s == "<" {
            *skip = true;
            return;
        }
        if s == "2>&1" || s.starts_with(">/dev/") || s.starts_with("2>/dev/") {
            return;
        }
        out.push(s);
    };

    for ch in cmd.chars() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => cur.push(ch),
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch.is_whitespace() => push_tok(&mut cur, &mut args, &mut skip_next),
            None => cur.push(ch),
        }
    }
    push_tok(&mut cur, &mut args, &mut skip_next);
    args
}

/// Encode a Postgres v3 `StartupMessage` (protocol 3.0 = 196608).
pub fn encode_startup_message(user: &str, database: &str) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&196_608i32.to_be_bytes());
    body.extend_from_slice(b"user\0");
    body.extend_from_slice(user.as_bytes());
    body.push(0);
    body.extend_from_slice(b"database\0");
    body.extend_from_slice(database.as_bytes());
    body.push(0);
    body.push(0);
    let len = (4 + body.len()) as i32;
    let mut out = Vec::with_capacity(len as usize);
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(&body);
    out
}

/// Encode a Postgres v3 Simple Query (`'Q'`) message.
pub fn encode_simple_query(sql: &str) -> Vec<u8> {
    let len = (4 + sql.len() + 1) as i32;
    let mut out = Vec::with_capacity(1 + len as usize);
    out.push(b'Q');
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(sql.as_bytes());
    out.push(0);
    out
}

/// Parse Postgres v3 backend message tags `(type_char, payload)` for diagnostics/tests.
pub fn parse_backend_frames(mut bytes: &[u8]) -> Vec<(char, Vec<u8>)> {
    let mut frames = Vec::new();
    while bytes.len() >= 5 {
        let tag = bytes[0] as char;
        let len = i32::from_be_bytes([bytes[1], bytes[2], bytes[3], bytes[4]]) as usize;
        if len < 4 || bytes.len() < 1 + len {
            break;
        }
        frames.push((tag, bytes[5..1 + len].to_vec()));
        bytes = &bytes[1 + len..];
    }
    frames
}






