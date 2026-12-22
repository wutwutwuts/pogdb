use std::path::PathBuf;

/// Errors surfaced by pogdb core.
#[derive(Debug, thiserror::Error)]
pub enum PogdbError {
    #[error("could not determine the user home directory; set POGDB_HOME")]
    NoHomeDirectory,

    #[error("failed to read config at {path}: {source}")]
    ReadConfig {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("failed to parse config at {path}: {source}")]
    ParseConfig {
        path: PathBuf,
        #[source]
        source: Box<toml::de::Error>,
    },

    #[error("failed to serialize config: {0}")]
    SerializeConfig(#[source] toml::ser::Error),

    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Convenience alias used across pogdb crates.
pub type Result<T, E = PogdbError> = std::result::Result<T, E>;
