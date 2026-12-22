use std::path::PathBuf;

/// Environment variable that relocates the whole pogdb home directory.
pub const HOME_ENV: &str = "POGDB_HOME";

/// Resolved locations under the pogdb home directory (`~/.pogdb` by default).
///
/// Layout is documented in `DESIGN.md` §5.2.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PogdbPaths {
    root: PathBuf,
}

impl PogdbPaths {
    /// Resolve the home directory from `POGDB_HOME`, falling back to `~/.pogdb`.
    pub fn discover() -> crate::Result<Self> {
        if let Some(value) = std::env::var_os(HOME_ENV) {
            return Ok(Self::with_root(PathBuf::from(value)));
        }
        let base = directories::BaseDirs::new().ok_or(crate::PogdbError::NoHomeDirectory)?;
        Ok(Self::with_root(base.home_dir().join(".pogdb")))
    }

    /// Build paths from an explicit root (used by tests and `POGDB_HOME`).
    pub fn with_root(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &std::path::Path {
        &self.root
    }

    pub fn config_file(&self) -> PathBuf {
        self.root.join("config.toml")
    }

    pub fn registry_file(&self) -> PathBuf {
        self.root.join("registry.json")
    }

    pub fn bin_dir(&self) -> PathBuf {
        self.root.join("bin")
    }

    pub fn cache_dir(&self) -> PathBuf {
        self.root.join("cache")
    }

    pub fn templates_dir(&self) -> PathBuf {
        self.root.join("templates")
    }

    pub fn workspaces_dir(&self) -> PathBuf {
        self.root.join("workspaces")
    }

    pub fn snapshots_dir(&self) -> PathBuf {
        self.root.join("snapshots")
    }

    pub fn tls_dir(&self) -> PathBuf {
        self.root.join("tls")
    }

    pub fn run_dir(&self) -> PathBuf {
        self.root.join("run")
    }

    pub fn lock_file(&self) -> PathBuf {
        self.run_dir().join("pogdb.lock")
    }

    pub fn state_file(&self) -> PathBuf {
        self.run_dir().join("state.json")
    }

    pub fn ui_token_file(&self) -> PathBuf {
        self.run_dir().join("ui.token")
    }

    /// Create the directories pogdb expects to exist.
    pub fn ensure_layout(&self) -> crate::Result<()> {
        for dir in [
            self.root.clone(),
            self.bin_dir(),
            self.cache_dir(),
            self.templates_dir(),
            self.workspaces_dir(),
            self.snapshots_dir(),
            self.run_dir(),
        ] {
            std::fs::create_dir_all(&dir)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_is_relative_to_root() {
        let paths = PogdbPaths::with_root("/tmp/pogdb-test");
        assert_eq!(
            paths.config_file(),
            PathBuf::from("/tmp/pogdb-test/config.toml")
        );
        assert_eq!(
            paths.workspaces_dir(),
            PathBuf::from("/tmp/pogdb-test/workspaces")
        );
        assert_eq!(
            paths.lock_file(),
            PathBuf::from("/tmp/pogdb-test/run/pogdb.lock")
        );
    }
}
