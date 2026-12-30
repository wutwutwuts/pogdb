use super::{FileData, Journal, MemVfs, NodeKind};
use anyhow::{Context, Result, ensure};
use std::fs::{self, File};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};

pub(crate) const ROOT: &str = "/tmp/pglite/base";
/// Present once a workspace has been saved successfully.
const MARKER: &str = "workspace.saved";
/// The generation that ties a change log to its image follows the header.
const HEADER: &[u8] = b"POGDB-2-PG18\n";
/// First format: an image without a change log.
const HEADER_1: &[u8] = b"POGDB-1-PG18\n";
pub const IMAGE: &str = "cluster.zst";
pub const LOG: &str = "changes.log";
/// Rewrite the image once the log is larger than this and than the image.
const MIN_COMPACT: u64 = 32 * 1024 * 1024;

/// Keep the workspace locked for the lifetime of the backend.
pub struct Storage {
    dir: PathBuf,
    /// Image generation, 0 until one was loaded or saved.
    generation: u64,
    /// Committed length of the change log for that image.
    log: Option<u64>,
    _lock: File,
}

impl Storage {
    pub fn open(dir: &Path) -> Result<Self> {
        fs::create_dir_all(dir)?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(dir.join("workspace.lock"))?;
        fs2::FileExt::try_lock_exclusive(&lock)
            .context("workspace already in use or cannot lock")?;
        Ok(Self {
            dir: dir.to_owned(),
            generation: 0,
            log: None,
            _lock: lock,
        })
    }

    pub fn load(&mut self, vfs: &mut MemVfs) -> Result<bool> {
        let path = self.dir.join(IMAGE);
        if !path.try_exists()? {
            // Never replace a database that existed with an empty one.
            ensure!(
                !self.dir.join(MARKER).try_exists()?,
                "database file {} is missing. Restore it from a backup or a folder in {}, or delete {} to start empty",
                path.display(),
                self.dir.join("snapshots").display(),
                self.dir.join(MARKER).display()
            );
            // A temporary file without a database was never acknowledged.
            let _ = fs::remove_file(self.dir.join("cluster.tmp"));
            return Ok(false);
        }
        let mut input = BufReader::new(zstd::Decoder::new(File::open(path)?)?);
        let mut header = [0; HEADER.len()];
        input.read_exact(&mut header)?;
        self.generation = if header == HEADER_1 {
            0
        } else {
            ensure!(header == HEADER, "unsupported cluster format");
            let mut generation = [0; 8];
            input.read_exact(&mut generation)?;
            u64::from_le_bytes(generation)
        };
        loop {
            let mut len = [0; 4];
            input.read_exact(&mut len)?;
            let len = u32::from_le_bytes(len) as usize;
            if len == 0 {
                break;
            }
            ensure!(len <= 65536, "invalid metadata length");
            let mut meta = vec![0; len];
            input.read_exact(&mut meta)?;
            let (path, mode, size, link): (String, u32, Option<u64>, Option<String>) =
                serde_json::from_slice(&meta)?;
            ensure!(
                (path == ROOT || path.starts_with("/tmp/pglite/base/"))
                    && !path.split('/').any(|p| p == ".." || p == ".")
                    && !vfs.nodes.contains_key(&path),
                "invalid cluster path"
            );
            let kind = if let Some(size) = size {
                let mut data = FileData::default();
                let mut rest = size;
                let mut buffer = [0; 65536];
                while rest > 0 {
                    let part = &mut buffer[..rest.min(65536) as usize];
                    input.read_exact(part).context("incomplete cluster file")?;
                    data.write(data.len(), part);
                    rest -= part.len() as u64;
                }
                NodeKind::File(data.into())
            } else if let Some(link) = link {
                NodeKind::Symlink(link)
            } else {
                NodeKind::Dir
            };
            vfs.insert(&path, mode, kind);
        }
        // Read to EOF so zstd verifies the frame checksum.
        ensure!(input.read(&mut [0])? == 0, "trailing cluster data");
        self.log = match self.generation {
            0 => None,
            generation => crate::journal::replay(&self.dir.join(LOG), generation, vfs)?,
        };
        ensure!(
            vfs.read_file("/tmp/pglite/base/PG_VERSION").as_deref() == Some(b"18\n")
                && vfs
                    .read_file("/tmp/pglite/base/global/pg_control")
                    .is_some(),
            "missing or incompatible PGDATA"
        );
        self.mark_saved()?;
        Ok(true)
    }

    /// Continue the change log of the loaded image. Attach it to the VFS before
    /// PostgreSQL starts, because startup already changes files.
    pub fn journal(&mut self, vfs: &MemVfs) -> Result<Journal> {
        if self.generation == 0 {
            // Keep the old file for older versions of pogdb.
            let backup = self.dir.join("snapshots").join("before-upgrade");
            if !backup.try_exists()? {
                fs::create_dir_all(&backup)?;
                fs::copy(self.dir.join(IMAGE), backup.join(IMAGE))?;
            }
            return self.save(vfs);
        }
        match self.log {
            Some(len) => Journal::resume(&self.dir.join(LOG), len),
            None => Journal::create(&self.dir.join(LOG), self.generation),
        }
    }

    /// Whether replaying the log now costs more than writing a new image.
    pub fn should_compact(&self, journal: &Journal) -> bool {
        journal.size() > MIN_COMPACT
            && fs::metadata(self.dir.join(IMAGE)).map_or(true, |m| journal.size() > m.len())
    }

    /// Write a full image and start an empty change log for it.
    pub fn save(&mut self, vfs: &MemVfs) -> Result<Journal> {
        let mut generation = [0; 8];
        getrandom::fill(&mut generation).map_err(|e| anyhow::anyhow!("no random data: {e}"))?;
        let generation = u64::from_le_bytes(generation) | 1;
        let temp = self.dir.join("cluster.tmp");
        let mut output = zstd::Encoder::new(File::create(&temp)?, 1)?;
        output.include_checksum(true)?;
        output.write_all(HEADER)?;
        output.write_all(&generation.to_le_bytes())?;
        for (path, node) in &vfs.nodes {
            if !crate::journal::is_persistent(path) {
                continue;
            }
            let (size, link) = match &node.kind {
                NodeKind::File(bytes) => (Some(bytes.len() as u64), None),
                NodeKind::Symlink(target) => (None, Some(target)),
                NodeKind::Dir => (None, None),
            };
            let meta = serde_json::to_vec(&(path, node.mode, size, link))?;
            ensure!(meta.len() <= 65536, "cluster metadata too large");
            output.write_all(&(meta.len() as u32).to_le_bytes())?;
            output.write_all(&meta)?;
            if let NodeKind::File(bytes) = &node.kind {
                for part in bytes.slices() {
                    output.write_all(part)?;
                }
            }
        }
        output.write_all(&0u32.to_le_bytes())?;
        output.finish()?.sync_all()?;
        fs::rename(temp, self.dir.join(IMAGE))?;
        #[cfg(unix)]
        File::open(&self.dir)?.sync_all()?;
        self.mark_saved()?;
        // A crash before this line leaves a log of another generation, which is ignored.
        self.generation = generation;
        self.log = None;
        Journal::create(&self.dir.join(LOG), generation)
    }

    fn mark_saved(&self) -> Result<()> {
        let marker = self.dir.join(MARKER);
        if !marker.try_exists()? {
            File::create(marker)?.sync_all()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locks_replaces_and_rejects_corruption() -> Result<()> {
        let dir = std::env::temp_dir().join(format!(
            "pogdb-storage-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        let mut store = Storage::open(&dir)?;
        assert!(Storage::open(&dir).is_err());
        let mut vfs = MemVfs::new();
        assert!(!store.load(&mut vfs)?);
        vfs.write_file("/tmp/pglite/base/PG_VERSION", b"18\n".to_vec());
        vfs.write_file("/tmp/pglite/base/global/pg_control", vec![1]);
        vfs.write_file("/tmp/pglite/base/postmaster.pid", vec![42]);
        store.save(&vfs)?;
        vfs.write_file("/tmp/pglite/base/global/pg_control", vec![2]);
        store.save(&vfs)?;
        drop(store);
        let mut store = Storage::open(&dir)?;
        fs::write(dir.join("cluster.tmp"), b"partial")?;
        let mut restored = MemVfs::new();
        assert!(store.load(&mut restored)?);
        assert_eq!(
            restored.read_file("/tmp/pglite/base/global/pg_control"),
            Some(vec![2])
        );
        assert!(
            restored
                .read_file("/tmp/pglite/base/postmaster.pid")
                .is_none()
        );
        let path = dir.join("cluster.zst");
        let mut bytes = fs::read(&path)?;
        *bytes.last_mut().unwrap() ^= 1;
        fs::write(path, bytes)?;
        assert!(store.load(&mut MemVfs::new()).is_err());
        // A lost file must not turn into an empty database.
        fs::remove_file(dir.join("cluster.zst"))?;
        assert!(store.load(&mut MemVfs::new()).is_err());
        // An interrupted first save starts over.
        fs::remove_file(dir.join(MARKER))?;
        fs::write(dir.join("cluster.tmp"), b"partial")?;
        assert!(!store.load(&mut MemVfs::new())?);
        drop(store);
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    const CONTROL: &str = "/tmp/pglite/base/global/pg_control";
    const TABLE: &str = "/tmp/pglite/base/base/5/16384";

    fn cluster(name: &str) -> Result<(PathBuf, Storage, MemVfs)> {
        let dir = std::env::temp_dir().join(format!("pogdb-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut store = Storage::open(&dir)?;
        let mut vfs = MemVfs::new();
        vfs.write_file("/tmp/pglite/base/PG_VERSION", b"18\n".to_vec());
        vfs.write_file(CONTROL, vec![1]);
        vfs.journal = Some(store.save(&vfs)?);
        Ok((dir, store, vfs))
    }

    fn reload(dir: &Path) -> Result<MemVfs> {
        let mut vfs = MemVfs::new();
        let mut store = Storage::open(dir)?;
        assert!(store.load(&mut vfs)?);
        vfs.journal = Some(store.journal(&vfs)?);
        Ok(vfs)
    }

    #[test]
    fn journal_replays_committed_changes_only() -> Result<()> {
        let (dir, store, mut vfs) = cluster("journal")?;
        drop(store);
        vfs.write_file(TABLE, vec![1; 100_000]);
        let fd = vfs.open(-100, TABLE, 2, 0).unwrap();
        vfs.pwrite(fd, 99_990, &[2; 20]).unwrap();
        vfs.ftruncate(fd, 100_005).unwrap();
        vfs.mkdir("/tmp/pglite/base/dir", 0o700).unwrap();
        vfs.write_file("/tmp/pglite/base/dir/a", vec![3]);
        vfs.rename("/tmp/pglite/base/dir", "/tmp/pglite/base/moved")
            .unwrap();
        vfs.write_file("/tmp/pglite/base/gone", vec![4]);
        vfs.unlink("/tmp/pglite/base/gone").unwrap();
        vfs.write_file("/tmp/pglite/base/base/5/t3_1", vec![5]);
        vfs.write_file("/tmp/pglite/base/init.tmp", vec![6]);
        vfs.rename("/tmp/pglite/base/init.tmp", "/tmp/pglite/base/init")
            .unwrap();
        vfs.journal.as_mut().unwrap().commit()?;
        // Larger than one spill, never committed.
        for _ in 0..3 {
            vfs.pwrite(fd, 0, &vec![9; 3 << 20]).unwrap();
        }
        let expected = |vfs: &MemVfs| {
            let mut table = vec![1; 99_990];
            table.extend_from_slice(&[2; 15]);
            assert_eq!(vfs.read_file(TABLE), Some(table));
            assert_eq!(vfs.read_file("/tmp/pglite/base/moved/a"), Some(vec![3]));
            assert_eq!(vfs.read_file("/tmp/pglite/base/init"), Some(vec![6]));
            for path in ["gone", "dir", "dir/a", "init.tmp", "base/5/t3_1"] {
                assert!(
                    vfs.stat(&format!("/tmp/pglite/base/{path}")).is_err(),
                    "{path}"
                );
            }
        };
        drop(vfs);
        let mut vfs = reload(&dir)?;
        expected(&vfs);
        // The log continues after a restart.
        vfs.write_file(CONTROL, vec![7]);
        vfs.journal.as_mut().unwrap().commit()?;
        drop(vfs);
        let vfs = reload(&dir)?;
        expected(&vfs);
        assert_eq!(vfs.read_file(CONTROL), Some(vec![7]));
        drop(vfs);
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn journal_survives_a_torn_tail_and_reports_damage() -> Result<()> {
        let (dir, store, mut vfs) = cluster("torn")?;
        drop(store);
        let log = dir.join(LOG);
        let mut ends = Vec::new();
        for n in 2..5u8 {
            vfs.write_file(CONTROL, vec![n; 500]);
            vfs.journal.as_mut().unwrap().commit()?;
            ends.push(fs::metadata(&log)?.len() as usize);
        }
        drop(vfs);
        let good = fs::read(&log)?;
        for cut in ends[1]..ends[2] {
            fs::write(&log, &good[..cut])?;
            assert_eq!(
                reload(&dir)?.read_file(CONTROL),
                Some(vec![3; 500]),
                "cut {cut}"
            );
        }
        // Damage before a later commit is not a torn write.
        let mut bad = good.clone();
        bad[ends[1] - 1] ^= 1;
        fs::write(&log, &bad)?;
        assert!(reload(&dir).is_err());
        // A log of another image is ignored.
        let mut other = good.clone();
        other[14] ^= 1;
        fs::write(&log, &other)?;
        assert_eq!(reload(&dir)?.read_file(CONTROL), Some(vec![1]));
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn first_format_is_backed_up_and_upgraded() -> Result<()> {
        let (dir, store, vfs) = cluster("upgrade")?;
        drop((store, vfs));
        let raw = zstd::decode_all(File::open(dir.join(IMAGE))?)?;
        let old = [HEADER_1, &raw[HEADER.len() + 8..]].concat();
        let old = zstd::encode_all(&old[..], 1)?;
        fs::write(dir.join(IMAGE), &old)?;
        let mut vfs = reload(&dir)?;
        vfs.write_file(CONTROL, vec![8]);
        vfs.journal.as_mut().unwrap().commit()?;
        drop(vfs);
        assert_eq!(reload(&dir)?.read_file(CONTROL), Some(vec![8]));
        assert_eq!(
            fs::read(dir.join("snapshots/before-upgrade").join(IMAGE))?,
            old
        );
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
