//! Create and open databases.

use anyhow::{Context, Result, ensure};
use pogdb_runtime::engine::{PGliteSession, run_initdb};
use pogdb_runtime::{Engine, Module};
use pogdb_vfs::{MemVfs, Storage};
use std::path::Path;

const AUTO_CONF: &str = "/tmp/pglite/base/postgresql.auto.conf";

pub struct Loader {
    pub engine: Engine,
    pub initdb: Module,
    pub pglite: Module,
    /// PostgreSQL files without a database.
    pub template: MemVfs,
}

impl Loader {
    fn init(&self) -> Result<MemVfs> {
        let vfs = self.template.snapshot_clean();
        Ok(run_initdb(&self.engine, &self.initdb, &self.pglite, vfs)?.0)
    }

    pub fn boot(&self, vfs: MemVfs) -> Result<PGliteSession> {
        PGliteSession::boot(&self.engine, &self.pglite, vfs)
    }

    /// A new database that is never saved.
    pub fn fresh(&self) -> Result<PGliteSession> {
        self.boot(self.init()?)
    }

    fn load(&self, storage: &mut Storage, detached: bool) -> Result<Option<MemVfs>> {
        let mut vfs = self.template.snapshot_clean();
        if !storage.load(&mut vfs)? {
            return Ok(None);
        }
        if !detached {
            vfs.journal = Some(storage.journal(&vfs)?);
        }
        Ok(Some(vfs))
    }

    /// Open the database in `path`, creating it if there is none. With
    /// `detached`, it must exist and later changes are not saved to `path`.
    pub fn open(&self, path: &Path, detached: bool) -> Result<PGliteSession> {
        let mut storage = Storage::open(path)?;
        let vfs = match self.load(&mut storage, detached)? {
            Some(vfs) => vfs,
            None => {
                ensure!(!detached, "Missing snapshot");
                let mut vfs = self.init()?;
                vfs.journal = Some(storage.save(&vfs)?);
                vfs
            }
        };
        let mut session = match self.boot(vfs) {
            Ok(session) => session,
            Err(error) => {
                // A bad ALTER SYSTEM value would otherwise lock the user out.
                let mut vfs = self
                    .load(&mut storage, detached)?
                    .context("database file disappeared")?;
                let bad = vfs.read_file(AUTO_CONF).unwrap_or_default();
                vfs.write_file(&format!("{AUTO_CONF}.bad"), bad);
                vfs.write_file(AUTO_CONF, Vec::new());
                let Ok(session) = self.boot(vfs) else {
                    return Err(error.context(format!("cannot start database {}", path.display())));
                };
                eprintln!(
                    "pogdb: {} did not start with its ALTER SYSTEM settings. They were ignored.",
                    path.display()
                );
                session
            }
        };
        if !detached {
            session.attach_storage(storage)?;
        }
        Ok(session)
    }
}
