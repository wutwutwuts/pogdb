use super::{MemVfs, Node, NodeKind};
use anyhow::{Context, Result, ensure};
use std::fs::{self, File};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};

const ROOT: &str = "/tmp/pglite/base";
const HEADER: &[u8] = b"POGDB-1-PG18\n";

/// Keep the workspace locked for the lifetime of the backend.
pub struct Storage {
    dir: PathBuf,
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
            _lock: lock,
        })
    }

    pub fn load(&self, vfs: &mut MemVfs) -> Result<bool> {
        let path = self.dir.join("cluster.zst");
        if !path.try_exists()? {
            ensure!(
                !self.dir.join("cluster.tmp").try_exists()?,
                "incomplete initial save, inspect workspace before initializing"
            );
            return Ok(false);
        }
        let mut input = BufReader::new(zstd::Decoder::new(File::open(path)?)?);
        let mut header = [0; HEADER.len()];
        input.read_exact(&mut header)?;
        ensure!(header == HEADER, "unsupported cluster format");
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
                let mut data = Vec::new();
                input.by_ref().take(size).read_to_end(&mut data)?;
                ensure!(data.len() as u64 == size, "incomplete cluster file");
                NodeKind::File(data.into())
            } else if let Some(link) = link {
                NodeKind::Symlink(link)
            } else {
                NodeKind::Dir
            };
            let ino = vfs.alloc_ino();
            vfs.nodes.insert(path, Node { ino, mode, kind });
        }
        // Read to EOF so zstd verifies the frame checksum.
        ensure!(input.read(&mut [0])? == 0, "trailing cluster data");
        ensure!(
            vfs.read_file("/tmp/pglite/base/PG_VERSION") == Some(b"18\n")
                && vfs
                    .read_file("/tmp/pglite/base/global/pg_control")
                    .is_some(),
            "missing or incompatible PGDATA"
        );
        Ok(true)
    }

    pub fn save(&self, vfs: &MemVfs) -> Result<()> {
        let temp = self.dir.join("cluster.tmp");
        let mut output = zstd::Encoder::new(File::create(&temp)?, 1)?;
        output.include_checksum(true)?;
        output.write_all(HEADER)?;
        for (path, node) in &vfs.nodes {
            if path != ROOT && !path.starts_with("/tmp/pglite/base/") {
                continue;
            }
            if path == "/tmp/pglite/base/postmaster.pid" {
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
                output.write_all(bytes)?;
            }
        }
        output.write_all(&0u32.to_le_bytes())?;
        output.finish()?.sync_all()?;
        fs::rename(temp, self.dir.join("cluster.zst"))?;
        #[cfg(unix)]
        File::open(&self.dir)?.sync_all()?;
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
        let store = Storage::open(&dir)?;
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
        let store = Storage::open(&dir)?;
        fs::write(dir.join("cluster.tmp"), b"partial")?;
        let mut restored = MemVfs::new();
        assert!(store.load(&mut restored)?);
        assert_eq!(
            restored.read_file("/tmp/pglite/base/global/pg_control"),
            Some(&[2][..])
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
        drop(store);
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
