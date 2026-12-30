//! Minimal in-memory POSIX virtual filesystem for PGlite WASM (`DESIGN.md` §8).
//!
//! Backs the Emscripten `env::__syscall_*` and `wasi_snapshot_preview1::fd_*`
//! imports with zero JS glue and no OS path-separator issues on Windows.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::Deserialize;
mod file;
mod journal;
mod storage;
pub use file::FileData;
use journal::Change;
pub use journal::Journal;
pub use storage::Storage;

/// Embedded file-table manifest matching `pglite.data` for PGlite 0.5.17.
const PGLITE_DATA_MANIFEST: &str = include_str!("../pglite-data-manifest.json");

#[derive(Debug, Deserialize)]
struct DataManifest {
    files: Vec<DataFileEntry>,
    remote_package_size: usize,
}

#[derive(Debug, Deserialize)]
struct DataFileEntry {
    filename: String,
    start: usize,
    end: usize,
}

/// Emscripten / WASI errno constants (wasm32 ABI values).
pub mod errno {
    pub const EPERM: i32 = 63;
    pub const ENOENT: i32 = 44;
    pub const EIO: i32 = 29;
    pub const EBADF: i32 = 8;
    pub const EEXIST: i32 = 20;
    pub const ENOTDIR: i32 = 54;
    pub const EISDIR: i32 = 31;
    pub const EINVAL: i32 = 28;
    pub const ENOTEMPTY: i32 = 55;
    pub const ENOSYS: i32 = 52;
    pub const ELOOP: i32 = 32;
}

/// POSIX open flags (Linux/Emscripten ABI values).
pub mod oflags {
    pub const O_WRONLY: i32 = 1;
    pub const O_RDWR: i32 = 2;
    pub const O_ACCMODE: i32 = 3;
    pub const O_CREAT: i32 = 0o100;
    pub const O_EXCL: i32 = 0o200;
    pub const O_TRUNC: i32 = 0o1000;
    pub const O_APPEND: i32 = 0o2000;
    pub const O_DIRECTORY: i32 = 0o200000;
}

pub const S_IFMT: u32 = 0o170000;
pub const S_IFDIR: u32 = 0o040000;
pub const S_IFCHR: u32 = 0o020000;
pub const S_IFREG: u32 = 0o100000;
pub const S_IFLNK: u32 = 0o120000;

#[derive(Debug, Clone)]
pub enum NodeKind {
    File(std::sync::Arc<FileData>),
    Dir,
    Symlink(String),
}

#[derive(Debug, Clone)]
pub struct Node {
    pub ino: u64,
    pub mode: u32,
    pub kind: NodeKind,
}

impl Node {
    pub fn size(&self) -> u64 {
        match &self.kind {
            NodeKind::File(data) => data.len() as u64,
            NodeKind::Dir => 4096,
            NodeKind::Symlink(target) => target.len() as u64,
        }
    }

    pub fn is_dir(&self) -> bool {
        matches!(self.kind, NodeKind::Dir)
    }

    pub fn is_file(&self) -> bool {
        matches!(self.kind, NodeKind::File(_))
    }
}

#[derive(Debug, Clone)]
pub struct OpenFile {
    pub path: String,
    pub flags: i32,
    pub offset: u64,
    pub is_stdio: Option<u32>,
}

/// In-memory POSIX VFS with integer file descriptors.
#[derive(Debug)]
pub struct MemVfs {
    nodes: BTreeMap<String, Node>,
    fds: HashMap<i32, OpenFile>,
    next_fd: i32,
    next_ino: u64,
    cwd: String,
    umask: u32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub stdin: Vec<u8>,
    pub stdin_pos: usize,
    /// Records changes under PGDATA for a saved workspace.
    pub journal: Option<Journal>,
}

impl Default for MemVfs {
    fn default() -> Self {
        Self::new()
    }
}

impl MemVfs {
    pub fn new() -> Self {
        let mut vfs = Self {
            nodes: BTreeMap::new(),
            fds: HashMap::new(),
            next_fd: 3,
            next_ino: 1,
            cwd: "/".to_owned(),
            umask: 0o022,
            stdout: Vec::new(),
            stderr: Vec::new(),
            stdin: Vec::new(),
            stdin_pos: 0,
            journal: None,
        };
        vfs.insert_dir("/");
        vfs.mkdir_all("/tmp");
        vfs.mkdir_all("/dev");
        vfs.mkdir_all("/home/postgres");
        vfs.mkdir_all("/pglite");
        vfs.fds.insert(
            0,
            OpenFile {
                path: "/dev/stdin".to_owned(),
                flags: 0,
                offset: 0,
                is_stdio: Some(0),
            },
        );
        vfs.fds.insert(
            1,
            OpenFile {
                path: "/dev/stdout".to_owned(),
                flags: oflags::O_WRONLY,
                offset: 0,
                is_stdio: Some(1),
            },
        );
        vfs.fds.insert(
            2,
            OpenFile {
                path: "/dev/stderr".to_owned(),
                flags: oflags::O_WRONLY,
                offset: 0,
                is_stdio: Some(2),
            },
        );
        vfs
    }

    /// Clone all filesystem nodes into a fresh `MemVfs` suitable for booting a
    /// read-only snapshot `PGliteSession` (resets open FDs and strips `postmaster.pid`).
    pub fn snapshot_clean(&self) -> Self {
        let mut snap = Self::new();
        snap.nodes = self.nodes.clone();
        snap.nodes.remove("/tmp/pglite/base/postmaster.pid");
        snap.next_ino = self.next_ino;
        snap
    }

    /// Unpack `pglite.data` into the VFS using the embedded 0.5.17 manifest.
    pub fn load_pglite_data_file(&mut self, data_path: &Path) -> Result<usize> {
        let blob = std::fs::read(data_path)
            .with_context(|| format!("failed to read {}", data_path.display()))?;
        self.load_pglite_data(&blob)
    }

    /// Unpack a `pglite.data` byte slice into the VFS.
    pub fn load_pglite_data(&mut self, blob: &[u8]) -> Result<usize> {
        let manifest: DataManifest =
            serde_json::from_str(PGLITE_DATA_MANIFEST).context("invalid pglite-data manifest")?;
        if blob.len() != manifest.remote_package_size {
            bail!(
                "pglite.data size mismatch: got {} bytes, manifest expects {} bytes",
                blob.len(),
                manifest.remote_package_size
            );
        }
        for entry in &manifest.files {
            let slice = blob.get(entry.start..entry.end).with_context(|| {
                format!(
                    "manifest slice {}..{} out of bounds for {}",
                    entry.start, entry.end, entry.filename
                )
            })?;
            self.write_file(&entry.filename, slice.to_vec());
            if entry.filename.starts_with("/pglite/bin/") {
                let _ = self.chmod(&entry.filename, 0o755);
            }
        }
        Ok(manifest.files.len())
    }

    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    pub fn cwd(&self) -> &str {
        &self.cwd
    }

    pub fn set_cwd(&mut self, path: &str) -> Result<(), i32> {
        let norm = self.resolve(path);
        match self.nodes.get(&norm) {
            Some(node) if node.is_dir() => {
                self.cwd = norm;
                Ok(())
            }
            Some(_) => Err(errno::ENOTDIR),
            None => Err(errno::ENOENT),
        }
    }

    pub fn set_umask(&mut self, mask: u32) -> u32 {
        let old = self.umask;
        self.umask = mask & 0o777;
        old
    }

    pub fn resolve(&self, raw: &str) -> String {
        let combined = if raw.starts_with('/') {
            raw.to_owned()
        } else if self.cwd == "/" {
            format!("/{raw}")
        } else {
            format!("{}/{raw}", self.cwd)
        };
        let mut parts = Vec::new();
        for part in combined.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                other => parts.push(other),
            }
        }
        if parts.is_empty() {
            "/".to_owned()
        } else {
            format!("/{}", parts.join("/"))
        }
    }

    pub fn resolve_at(&self, dirfd: i32, raw: &str) -> String {
        if raw.starts_with('/') || dirfd == -100 {
            return self.resolve(raw);
        }
        if let Some(dir) = self.fds.get(&dirfd) {
            let base = &dir.path;
            let joined = if base == "/" {
                format!("/{raw}")
            } else {
                format!("{base}/{raw}")
            };
            self.resolve(&joined)
        } else {
            self.resolve(raw)
        }
    }

    fn alloc_ino(&mut self) -> u64 {
        let ino = self.next_ino;
        self.next_ino += 1;
        ino
    }

    /// Add a node without recording it.
    fn insert(&mut self, path: &str, mode: u32, kind: NodeKind) {
        let ino = self.alloc_ino();
        self.nodes.insert(path.to_owned(), Node { ino, mode, kind });
    }

    /// Note a change that must survive a restart.
    fn record(&mut self, path: &str, change: Change<'_>) {
        if let Some(journal) = &mut self.journal
            && journal::is_persistent(path)
        {
            journal.record(path, change);
        }
    }

    fn insert_dir(&mut self, path: &str) {
        if !self.nodes.contains_key(path) {
            let mode = S_IFDIR | 0o755;
            self.insert(path, mode, NodeKind::Dir);
            self.record(path, Change::Mkdir(mode));
        }
    }

    pub fn mkdir_all(&mut self, raw: &str) {
        let norm = self.resolve(raw);
        if norm == "/" {
            self.insert_dir("/");
            return;
        }
        let mut cur = String::new();
        for part in norm.trim_start_matches('/').split('/') {
            cur.push('/');
            cur.push_str(part);
            self.insert_dir(&cur);
        }
    }

    pub fn mkdir(&mut self, raw: &str, mode: u32) -> Result<(), i32> {
        let norm = self.resolve(raw);
        if self.nodes.contains_key(&norm) {
            return Err(errno::EEXIST);
        }
        let parent = parent_path(&norm);
        if !matches!(self.nodes.get(parent), Some(n) if n.is_dir()) {
            return Err(errno::ENOENT);
        }
        let mode = S_IFDIR | (mode & 0o777 & !self.umask);
        self.insert(&norm, mode, NodeKind::Dir);
        self.record(&norm, Change::Mkdir(mode));
        Ok(())
    }

    pub fn write_file(&mut self, raw: &str, data: Vec<u8>) {
        let norm = self.resolve(raw);
        let parent = parent_path(&norm).to_owned();
        self.mkdir_all(&parent);
        let kind = NodeKind::File(std::sync::Arc::new(data.as_slice().into()));
        if let Some(node) = self.nodes.get_mut(&norm) {
            node.kind = kind;
            self.record(&norm, Change::Truncate(0));
        } else {
            let mode = S_IFREG | 0o644;
            self.insert(&norm, mode, kind);
            self.record(&norm, Change::Create(mode));
        }
        self.record(&norm, Change::Write(0, &data));
    }

    pub fn read_file(&self, raw: &str) -> Option<Vec<u8>> {
        let norm = self.resolve(raw);
        match self.nodes.get(&norm)?.kind {
            NodeKind::File(ref data) => Some(data.to_vec()),
            _ => None,
        }
    }

    pub fn stat(&self, raw: &str) -> Result<&Node, i32> {
        let norm = self.resolve(raw);
        self.nodes.get(&norm).ok_or(errno::ENOENT)
    }

    pub fn fstat(&self, fd: i32) -> Result<Node, i32> {
        let file = self.fds.get(&fd).ok_or(errno::EBADF)?;
        if file.is_stdio.is_some() {
            return Ok(Node {
                ino: fd as u64 + 1_000_000,
                mode: S_IFCHR | 0o666,
                kind: NodeKind::File(Default::default()),
            });
        }
        self.nodes.get(&file.path).cloned().ok_or(errno::ENOENT)
    }

    pub fn open(&mut self, dirfd: i32, raw: &str, flags: i32, mode: u32) -> Result<i32, i32> {
        let norm = self.resolve_at(dirfd, raw);

        // Minimal /dev/null & /dev/urandom support for Postgres startup.
        if norm == "/dev/null" || norm == "/dev/urandom" || norm == "/dev/random" {
            let fd = self.next_fd;
            self.next_fd += 1;
            self.fds.insert(
                fd,
                OpenFile {
                    path: norm,
                    flags,
                    offset: 0,
                    is_stdio: None,
                },
            );
            return Ok(fd);
        }

        let exists = self.nodes.contains_key(&norm);
        if !exists {
            if flags & oflags::O_CREAT == 0 {
                return Err(errno::ENOENT);
            }
            let parent = parent_path(&norm);
            if !matches!(self.nodes.get(parent), Some(n) if n.is_dir()) {
                return Err(errno::ENOENT);
            }
            let mode = S_IFREG | (mode & 0o777 & !self.umask);
            self.insert(&norm, mode, NodeKind::File(Default::default()));
            self.record(&norm, Change::Create(mode));
        } else if flags & oflags::O_CREAT != 0 && flags & oflags::O_EXCL != 0 {
            return Err(errno::EEXIST);
        }

        let is_dir = self.nodes.get(&norm).is_some_and(Node::is_dir);
        if flags & oflags::O_DIRECTORY != 0 && !is_dir {
            return Err(errno::ENOTDIR);
        }
        if is_dir && (flags & oflags::O_ACCMODE != 0 || flags & oflags::O_TRUNC != 0) {
            return Err(errno::EISDIR);
        }
        if exists && flags & oflags::O_TRUNC != 0 {
            self.truncate(&norm, 0)?;
        }

        let fd = self.next_fd;
        self.next_fd += 1;
        self.fds.insert(
            fd,
            OpenFile {
                path: norm,
                flags,
                offset: 0,
                is_stdio: None,
            },
        );
        Ok(fd)
    }

    /// Move all filesystem nodes (preserving files/dirs) while resetting open FDs & stdio.
    pub fn take_fs_for_child(&mut self) -> MemVfs {
        let mut child = MemVfs::new();
        child.nodes = std::mem::take(&mut self.nodes);
        child.next_ino = self.next_ino;
        child.cwd = self.cwd.clone();
        child.umask = self.umask;
        child
    }

    /// Restore filesystem nodes from a child `MemVfs` after it exits.
    pub fn restore_fs_from_child(&mut self, child: MemVfs) {
        self.nodes = child.nodes;
        self.next_ino = child.next_ino;
    }

    pub fn close(&mut self, fd: i32) -> Result<(), i32> {
        self.fds.remove(&fd).map(|_| ()).ok_or(errno::EBADF)
    }

    pub fn get_fd(&self, fd: i32) -> Option<&OpenFile> {
        self.fds.get(&fd)
    }

    pub fn read(&mut self, fd: i32, buf: &mut [u8]) -> Result<usize, i32> {
        let (path, offset) = {
            let file = self.fds.get(&fd).ok_or(errno::EBADF)?;
            if file.is_stdio == Some(0) {
                let avail = self.stdin.len().saturating_sub(self.stdin_pos);
                let n = avail.min(buf.len());
                if n > 0 {
                    buf[..n].copy_from_slice(&self.stdin[self.stdin_pos..self.stdin_pos + n]);
                    self.stdin_pos += n;
                }
                return Ok(n);
            }
            if file.path == "/dev/null" {
                return Ok(0);
            }
            if file.path == "/dev/urandom" || file.path == "/dev/random" {
                getrandom::fill(buf).map_err(|_| errno::EIO)?;
                return Ok(buf.len());
            }
            (file.path.clone(), file.offset)
        };
        let n = self.pread_path(&path, offset, buf)?;
        if let Some(file) = self.fds.get_mut(&fd) {
            file.offset += n as u64;
        }
        Ok(n)
    }

    pub fn pread(&self, fd: i32, offset: u64, buf: &mut [u8]) -> Result<usize, i32> {
        let file = self.fds.get(&fd).ok_or(errno::EBADF)?;
        if file.path == "/dev/null" {
            return Ok(0);
        }
        if file.path == "/dev/urandom" || file.path == "/dev/random" {
            getrandom::fill(buf).map_err(|_| errno::EIO)?;
            return Ok(buf.len());
        }
        self.pread_path(&file.path, offset, buf)
    }

    fn pread_path(&self, path: &str, offset: u64, buf: &mut [u8]) -> Result<usize, i32> {
        let node = self.nodes.get(path).ok_or(errno::ENOENT)?;
        let NodeKind::File(ref data) = node.kind else {
            return Err(errno::EISDIR);
        };
        Ok(data.read(offset as usize, buf))
    }

    pub fn write(&mut self, fd: i32, data: &[u8]) -> Result<usize, i32> {
        let (path, offset, append, stdio) = {
            let file = self.fds.get(&fd).ok_or(errno::EBADF)?;
            (
                file.path.clone(),
                file.offset,
                file.flags & oflags::O_APPEND != 0,
                file.is_stdio,
            )
        };
        match stdio {
            Some(1) => {
                self.stdout.extend_from_slice(data);
                return Ok(data.len());
            }
            Some(2) => {
                self.stderr.extend_from_slice(data);
                return Ok(data.len());
            }
            Some(_) => return Err(errno::EBADF),
            None => {}
        }
        if path == "/dev/null" {
            return Ok(data.len());
        }
        let write_off = if append {
            match self.nodes.get(&path) {
                Some(Node {
                    kind: NodeKind::File(f),
                    ..
                }) => f.len() as u64,
                _ => 0,
            }
        } else {
            offset
        };
        let n = self.pwrite_path(&path, write_off, data)?;
        if let Some(file) = self.fds.get_mut(&fd) {
            file.offset = write_off + n as u64;
        }
        Ok(n)
    }

    pub fn pwrite(&mut self, fd: i32, offset: u64, data: &[u8]) -> Result<usize, i32> {
        let path = self.fds.get(&fd).ok_or(errno::EBADF)?.path.clone();
        if path == "/dev/null" {
            return Ok(data.len());
        }
        self.pwrite_path(&path, offset, data)
    }

    fn pwrite_path(&mut self, path: &str, offset: u64, data: &[u8]) -> Result<usize, i32> {
        let node = self.nodes.get_mut(path).ok_or(errno::ENOENT)?;
        let NodeKind::File(ref mut file) = node.kind else {
            return Err(errno::EISDIR);
        };
        std::sync::Arc::make_mut(file).write(offset as usize, data);
        self.record(path, Change::Write(offset, data));
        Ok(data.len())
    }

    pub fn seek(&mut self, fd: i32, offset: i64, whence: i32) -> Result<u64, i32> {
        let (path, cur, stdio) = {
            let file = self.fds.get(&fd).ok_or(errno::EBADF)?;
            (file.path.clone(), file.offset, file.is_stdio)
        };
        if stdio.is_some() {
            return Err(errno::EINVAL);
        }
        let size = self.nodes.get(&path).map_or(0, Node::size) as i64;
        let base = match whence {
            0 => 0i64,       // SEEK_SET
            1 => cur as i64, // SEEK_CUR
            2 => size,       // SEEK_END
            _ => return Err(errno::EINVAL),
        };
        let next = base + offset;
        if next < 0 {
            return Err(errno::EINVAL);
        }
        let next_u64 = next as u64;
        if let Some(file) = self.fds.get_mut(&fd) {
            file.offset = next_u64;
        }
        Ok(next_u64)
    }

    pub fn truncate(&mut self, raw: &str, size: u64) -> Result<(), i32> {
        let norm = self.resolve(raw);
        let node = self.nodes.get_mut(&norm).ok_or(errno::ENOENT)?;
        let NodeKind::File(ref mut data) = node.kind else {
            return Err(errno::EISDIR);
        };
        std::sync::Arc::make_mut(data).resize(size as usize);
        self.record(&norm, Change::Truncate(size));
        Ok(())
    }

    pub fn ftruncate(&mut self, fd: i32, size: u64) -> Result<(), i32> {
        let path = self.fds.get(&fd).ok_or(errno::EBADF)?.path.clone();
        self.truncate(&path, size)
    }

    pub fn unlink(&mut self, raw: &str) -> Result<(), i32> {
        let norm = self.resolve(raw);
        match self.nodes.get(&norm) {
            Some(node) if node.is_dir() => Err(errno::EISDIR),
            Some(_) => {
                self.nodes.remove(&norm);
                self.record(&norm, Change::Remove);
                Ok(())
            }
            None => Err(errno::ENOENT),
        }
    }

    pub fn rmdir(&mut self, raw: &str) -> Result<(), i32> {
        let norm = self.resolve(raw);
        if norm == "/" {
            return Err(errno::EPERM);
        }
        match self.nodes.get(&norm) {
            Some(node) if node.is_dir() => {
                let prefix = format!("{norm}/");
                if self.nodes.keys().any(|k| k.starts_with(&prefix)) {
                    return Err(errno::ENOTEMPTY);
                }
                self.nodes.remove(&norm);
                self.record(&norm, Change::Remove);
                Ok(())
            }
            Some(_) => Err(errno::ENOTDIR),
            None => Err(errno::ENOENT),
        }
    }

    pub fn rename(&mut self, old_raw: &str, new_raw: &str) -> Result<(), i32> {
        let old = self.resolve(old_raw);
        let new = self.resolve(new_raw);
        if old == new {
            return Ok(());
        }
        let Some(node) = self.nodes.remove(&old) else {
            return Err(errno::ENOENT);
        };
        let is_dir = node.is_dir();
        match (journal::is_persistent(&old), journal::is_persistent(&new)) {
            (true, true) => self.record(&old, Change::Rename(&new)),
            (true, false) => self.record(&old, Change::Remove),
            (false, true) => {
                self.record(&new, Change::Create(node.mode));
                if let NodeKind::File(data) = &node.kind {
                    self.record(&new, Change::Write(0, &data.to_vec()));
                }
            }
            (false, false) => {}
        }
        self.nodes.insert(new.clone(), node);
        if is_dir {
            let prefix = format!("{old}/");
            let children: Vec<(String, Node)> = self
                .nodes
                .keys()
                .filter(|k| k.starts_with(&prefix))
                .cloned()
                .collect::<Vec<_>>()
                .into_iter()
                .filter_map(|k| self.nodes.remove(&k).map(|v| (k, v)))
                .collect();
            for (k, v) in children {
                let suffix = &k[prefix.len()..];
                self.nodes.insert(format!("{new}/{suffix}"), v);
            }
        }
        Ok(())
    }

    pub fn symlink(&mut self, target: &str, link_raw: &str) -> Result<(), i32> {
        let norm = self.resolve(link_raw);
        if self.nodes.contains_key(&norm) {
            return Err(errno::EEXIST);
        }
        self.insert(&norm, S_IFLNK | 0o777, NodeKind::Symlink(target.to_owned()));
        self.record(&norm, Change::Symlink(target));
        Ok(())
    }

    pub fn readlink(&self, raw: &str) -> Result<String, i32> {
        let norm = self.resolve(raw);
        match self.nodes.get(&norm) {
            Some(Node {
                kind: NodeKind::Symlink(target),
                ..
            }) => Ok(target.clone()),
            Some(_) => Err(errno::EINVAL),
            None => Err(errno::ENOENT),
        }
    }

    pub fn chmod(&mut self, raw: &str, mode: u32) -> Result<(), i32> {
        let norm = self.resolve(raw);
        let node = self.nodes.get_mut(&norm).ok_or(errno::ENOENT)?;
        node.mode = (node.mode & S_IFMT) | (mode & 0o7777);
        self.record(&norm, Change::Chmod(mode));
        Ok(())
    }

    pub fn fchmod(&mut self, fd: i32, mode: u32) -> Result<(), i32> {
        let path = self.fds.get(&fd).ok_or(errno::EBADF)?.path.clone();
        self.chmod(&path, mode)
    }

    pub fn list_dir(&self, raw: &str) -> Result<Vec<(String, u64, u8)>, i32> {
        let norm = self.resolve(raw);
        let Some(node) = self.nodes.get(&norm) else {
            return Err(errno::ENOENT);
        };
        if !node.is_dir() {
            return Err(errno::ENOTDIR);
        }
        let mut entries = vec![
            (".".to_owned(), node.ino, 4u8), // DT_DIR
            ("..".to_owned(), node.ino, 4u8),
        ];
        let prefix = if norm == "/" {
            "/".to_owned()
        } else {
            format!("{norm}/")
        };
        for (path, child) in self.nodes.range(prefix.clone()..) {
            if !path.starts_with(&prefix) {
                break;
            }
            let rest = &path[prefix.len()..];
            if !rest.is_empty() && !rest.contains('/') {
                let dtype = match child.kind {
                    NodeKind::Dir => 4,
                    NodeKind::File(_) => 8,
                    NodeKind::Symlink(_) => 10,
                };
                entries.push((rest.to_owned(), child.ino, dtype));
            }
        }
        Ok(entries)
    }

    pub fn dup(&mut self, oldfd: i32) -> Result<i32, i32> {
        let file = self.fds.get(&oldfd).ok_or(errno::EBADF)?.clone();
        let fd = self.next_fd;
        self.next_fd += 1;
        self.fds.insert(fd, file);
        Ok(fd)
    }

    pub fn dup3(&mut self, oldfd: i32, newfd: i32) -> Result<i32, i32> {
        let file = self.fds.get(&oldfd).ok_or(errno::EBADF)?.clone();
        self.fds.insert(newfd, file);
        if newfd >= self.next_fd {
            self.next_fd = newfd + 1;
        }
        Ok(newfd)
    }
}

fn parent_path(norm: &str) -> &str {
    match norm.rfind('/') {
        Some(0) | None => "/",
        Some(idx) => &norm[..idx],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_writes_are_private() {
        let mut original = MemVfs::new();
        original.write_file("/file", b"abc".to_vec());
        let mut copy = original.snapshot_clean();
        let fd = copy.open(-100, "/file", 2, 0o600).unwrap();
        copy.pwrite(fd, 1, b"z").unwrap();
        copy.ftruncate(fd, 2).unwrap();
        assert_eq!(copy.read_file("/file").unwrap(), b"az");
        assert_eq!(original.read_file("/file").unwrap(), b"abc");
    }

    #[test]
    fn snapshot_clean_strips_postmaster_pid_and_resets_fds() {
        let mut vfs = MemVfs::new();
        vfs.mkdir_all("/tmp/pglite/base");
        vfs.write_file("/tmp/pglite/base/PG_VERSION", b"18\n".to_vec());
        vfs.write_file("/tmp/pglite/base/postmaster.pid", b"123\n".to_vec());
        let fd = vfs
            .open(-100, "/tmp/pglite/base/PG_VERSION", 0, 0o600)
            .unwrap();
        assert!(fd >= 3);

        let snap = vfs.snapshot_clean();
        assert_eq!(
            snap.read_file("/tmp/pglite/base/PG_VERSION"),
            Some(b"18\n".to_vec())
        );
        assert_eq!(snap.read_file("/tmp/pglite/base/postmaster.pid"), None);
        assert!(snap.fstat(fd).is_err());
    }

    #[test]
    fn basic_file_ops_and_dirs() {
        let mut vfs = MemVfs::new();
        let fd = vfs
            .open(
                -100,
                "/tmp/hello.txt",
                oflags::O_CREAT | oflags::O_RDWR,
                0o644,
            )
            .unwrap();
        assert_eq!(vfs.write(fd, b"hello pogdb").unwrap(), 11);
        assert_eq!(vfs.seek(fd, 0, 0).unwrap(), 0);
        let mut buf = [0u8; 32];
        let n = vfs.read(fd, &mut buf).unwrap();
        assert_eq!(&buf[..n], b"hello pogdb");
        vfs.close(fd).unwrap();

        let entries = vfs.list_dir("/tmp").unwrap();
        assert!(entries.iter().any(|(name, _, _)| name == "hello.txt"));
        vfs.unlink("/tmp/hello.txt").unwrap();
        assert_eq!(vfs.stat("/tmp/hello.txt").unwrap_err(), errno::ENOENT);
    }

    #[test]
    fn loads_bundled_pglite_data() {
        let root = std::env::temp_dir().join(format!("pogdb-vfs-data-{}", std::process::id()));
        let paths = pogdb_core::PogdbPaths::with_root(&root);
        let dir = pogdb_bundle::ensure_installed(&paths).unwrap().dir;
        let mut vfs = MemVfs::new();
        let count = vfs.load_pglite_data_file(&dir.join("pglite.data")).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(count, 699);
        assert!(vfs.read_file("/pglite/bin/postgres").is_some());
        assert!(vfs.read_file("/home/postgres/.pgpass").is_some());
    }
}
