use std::path::Path;

use serde::{Deserialize, Serialize};

/// Top-level `config.toml` (see `DESIGN.md` §5.4).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub server: ServerConfig,
    pub workspace: WorkspaceConfig,
    pub lan: LanConfig,
    pub clone: CloneConfig,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ServerConfig {
    pub pg_host: String,
    pub pg_port: u16,
    pub ui_host: String,
    pub ui_port: u16,
    /// Idle timeout before a workspace is unloaded, e.g. `"15m"`. `"0"` disables.
    pub idle_timeout: String,
    pub max_open_workspaces: usize,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            pg_host: "127.0.0.1".to_owned(),
            pg_port: 6767,
            ui_host: "127.0.0.1".to_owned(),
            ui_port: 58008,
            idle_timeout: "15m".to_owned(),
            max_open_workspaces: 4,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WorkspaceConfig {
    pub extensions: Vec<String>,
    pub shadow_db: bool,
}

impl Default for WorkspaceConfig {
    fn default() -> Self {
        Self {
            extensions: vec![
                "pgvector".to_owned(),
                "pgcrypto".to_owned(),
                "uuid-ossp".to_owned(),
            ],
            shadow_db: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LanConfig {
    pub enabled: bool,
    /// Wildcard bind host when LAN sharing is enabled so listeners survive IP changes.
    pub bind_host: String,
    /// Custom mDNS hostname without `.local`. Empty means `<hostname>-pogdb`.
    pub mdns_name: String,
    /// `"auto"` to advertise the active local domain / LAN IP, or a fixed IP override.
    pub advertise_ip: String,
    /// Watch network interface / IP changes and re-announce automatically.
    pub network_watch: bool,
    pub mdns: bool,
    pub broadcast_fallback: bool,
    pub port: u16,
    pub require_tls: bool,
}

impl Default for LanConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            bind_host: "0.0.0.0".to_owned(),
            mdns_name: String::new(),
            advertise_ip: "auto".to_owned(),
            network_watch: true,
            mdns: true,
            broadcast_fallback: true,
            port: 53535,
            require_tls: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CloneConfig {
    /// `auto`, `reflink`, `copy`, or `snapshot`.
    pub method: String,
}

impl Default for CloneConfig {
    fn default() -> Self {
        Self {
            method: "auto".to_owned(),
        }
    }
}

impl Config {
    /// Load `config.toml`, returning defaults when the file does not exist.
    pub fn load(path: &Path) -> crate::Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(contents) => Self::parse(path, &contents),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(source) => Err(crate::PogdbError::ReadConfig {
                path: path.to_path_buf(),
                source,
            }),
        }
    }

    /// Parse configuration from a TOML string, keeping the path for error messages.
    pub fn parse(path: &Path, contents: &str) -> crate::Result<Self> {
        toml::from_str(contents).map_err(|source| crate::PogdbError::ParseConfig {
            path: path.to_path_buf(),
            source: Box::new(source),
        })
    }

    /// Serialize back to TOML.
    pub fn to_toml(&self) -> crate::Result<String> {
        toml::to_string_pretty(self).map_err(crate::PogdbError::SerializeConfig)
    }

    /// Write the configuration atomically (temp file + rename).
    pub fn save(&self, path: &Path) -> crate::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, self.to_toml()?)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn defaults_match_design() {
        let config = Config::default();
        assert_eq!(config.server.pg_port, 6767);
        assert_eq!(config.server.ui_port, 58008);
        assert!(!config.lan.enabled);
        assert_eq!(config.lan.bind_host, "0.0.0.0");
        assert!(config.lan.mdns_name.is_empty());
        assert_eq!(config.lan.advertise_ip, "auto");
        assert!(config.lan.network_watch);
        assert!(config.lan.require_tls);
        assert_eq!(config.clone.method, "auto");
    }

    #[test]
    fn missing_file_yields_defaults() {
        let config = Config::load(&PathBuf::from("does/not/exist.toml")).unwrap();
        assert_eq!(config, Config::default());
    }

    #[test]
    fn round_trips_through_toml() {
        let config = Config::default();
        let encoded = config.to_toml().unwrap();
        let decoded = Config::parse(&PathBuf::from("config.toml"), &encoded).unwrap();
        assert_eq!(config, decoded);
    }

    #[test]
    fn rejects_unknown_keys() {
        let err = Config::parse(&PathBuf::from("config.toml"), "[server]\nnope = 1\n").unwrap_err();
        assert!(matches!(err, crate::PogdbError::ParseConfig { .. }));
    }
}
