//! Host state and linear-memory helpers for Emscripten/PGlite WASM instances.

use std::collections::HashMap;
use std::sync::{Arc, atomic::AtomicBool};
use std::time::Instant;

use crate::interrupts::Interrupts;
use pogdb_vfs::{MemVfs, Node};
use wasmtime::{Instance, Memory, Table, TypedFunc};

use crate::dylink::LoadedLib;

/// Sentinel error message used when guest code invokes `_emscripten_throw_longjmp`
/// or `proc_exit` / `exit`.
pub const LONGJMP_SENTINEL: &str = "__POGDB_LONGJMP__";
pub const EXIT_SENTINEL_PREFIX: &str = "__POGDB_EXIT__:";

/// Mutable host state attached to each Wasmtime `Store`.
pub struct HostState {
    pub vfs: MemVfs,
    pub memory: Option<Memory>,
    pub table: Option<Table>,
    pub set_threw: Option<TypedFunc<(i32, i32), ()>>,
    pub malloc: Option<TypedFunc<(i32,), i32>>,
    pub main_instance: Option<Instance>,
    pub loaded_libs: HashMap<i32, LoadedLib>,
    pub lib_by_path: HashMap<String, i32>,
    pub next_lib_handle: i32,
    pub temp_ret0: i32,
    pub env: Vec<(String, String)>,
    pub read_buf: Vec<u8>,
    pub read_pos: usize,
    pub write_buf: Vec<u8>,
    pub exit_code: Option<i32>,
    pub trace_syscalls: bool,
    /// Set by the gateway to cancel the statement currently running for a client.
    pub cancel: Option<Arc<AtomicBool>>,
    /// Pending guest `setitimer` alarms, indexed by timer kind.
    pub timers: [Option<Instant>; 3],
    pub interrupts: Option<Interrupts>,
}

impl HostState {
    pub fn new(vfs: MemVfs) -> Self {
        Self {
            vfs,
            memory: None,
            table: None,
            set_threw: None,
            malloc: None,
            main_instance: None,
            loaded_libs: HashMap::new(),
            lib_by_path: HashMap::new(),
            next_lib_handle: 1,
            temp_ret0: 0,
            env: vec![
                ("PROJ_DATA".to_owned(), "/pglite/share/proj".to_owned()),
                ("PGDATA".to_owned(), "/tmp/pglite/base".to_owned()),
                ("PGDATABASE".to_owned(), "postgres".to_owned()),
                ("PGUSER".to_owned(), "postgres".to_owned()),
                ("USER".to_owned(), "postgres".to_owned()),
                ("LOGNAME".to_owned(), "postgres".to_owned()),
                ("HOME".to_owned(), "/home/postgres".to_owned()),
                ("ICU_DATA".to_owned(), "/pglite/icu".to_owned()),
                ("TZ".to_owned(), "UTC".to_owned()),
                ("LC_ALL".to_owned(), "C".to_owned()),
                ("LANG".to_owned(), "C".to_owned()),
                ("PGLITE_WASM".to_owned(), "1".to_owned()),
            ],
            read_buf: Vec::new(),
            read_pos: 0,
            write_buf: Vec::new(),
            exit_code: None,
            trace_syscalls: false,
            cancel: None,
            timers: [None; 3],
            interrupts: None,
        }
    }

    /// Read a null-terminated UTF-8 C string from WASM linear memory.
    pub fn read_cstr(&self, store: &impl wasmtime::AsContext, ptr: i32) -> String {
        let Some(mem) = self.memory else {
            return String::new();
        };
        let data = mem.data(store);
        let start = ptr as usize;
        if start >= data.len() {
            return String::new();
        }
        let end = data[start..]
            .iter()
            .position(|&b| b == 0)
            .map_or(data.len(), |off| start + off);
        String::from_utf8_lossy(&data[start..end]).into_owned()
    }

    /// Copy bytes out of WASM linear memory.
    pub fn read_bytes(&self, store: &impl wasmtime::AsContext, ptr: i32, len: usize) -> Vec<u8> {
        let Some(mem) = self.memory else {
            return Vec::new();
        };
        let data = mem.data(store);
        let start = ptr as usize;
        let end = start.saturating_add(len).min(data.len());
        if start >= end {
            return Vec::new();
        }
        data[start..end].to_vec()
    }

    /// Write bytes into WASM linear memory.
    pub fn write_bytes(
        &self,
        store: &mut impl wasmtime::AsContextMut,
        ptr: i32,
        bytes: &[u8],
    ) -> bool {
        let Some(mem) = self.memory else {
            return false;
        };
        let data = mem.data_mut(store);
        let start = ptr as usize;
        let end = start.saturating_add(bytes.len());
        if end > data.len() {
            return false;
        }
        data[start..end].copy_from_slice(bytes);
        true
    }

    pub fn read_u32(&self, store: &impl wasmtime::AsContext, ptr: i32) -> u32 {
        let b = self.read_bytes(store, ptr, 4);
        if b.len() < 4 {
            return 0;
        }
        u32::from_le_bytes([b[0], b[1], b[2], b[3]])
    }

    pub fn write_u32(&self, store: &mut impl wasmtime::AsContextMut, ptr: i32, val: u32) {
        self.write_bytes(store, ptr, &val.to_le_bytes());
    }

    pub fn write_u64(&self, store: &mut impl wasmtime::AsContextMut, ptr: i32, val: u64) {
        self.write_bytes(store, ptr, &val.to_le_bytes());
    }

    /// Write Emscripten `SYSCALLS.writeStat` `struct stat64` (96 bytes) into memory.
    pub fn write_stat64(&self, store: &mut impl wasmtime::AsContextMut, ptr: i32, node: &Node) {
        let mut buf = [0u8; 96];
        buf[0..4].copy_from_slice(&1u32.to_le_bytes());
        buf[4..8].copy_from_slice(&node.mode.to_le_bytes());
        let nlink: u32 = if node.is_dir() { 2 } else { 1 };
        buf[8..12].copy_from_slice(&nlink.to_le_bytes());
        buf[24..32].copy_from_slice(&(node.size() as i64).to_le_bytes());
        buf[32..36].copy_from_slice(&4096i32.to_le_bytes());
        let blocks = node.size().div_ceil(4096) as i32;
        buf[36..40].copy_from_slice(&blocks.to_le_bytes());
        let now = unix_seconds();
        for off in [40usize, 56, 72] {
            buf[off..off + 8].copy_from_slice(&now.to_le_bytes());
        }
        buf[88..96].copy_from_slice(&node.ino.to_le_bytes());
        self.write_bytes(store, ptr, &buf);
    }
}

pub fn unix_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

pub fn unix_nanos() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64)
}
