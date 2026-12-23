//! Bundled PGlite WASM artifacts.
//!
//! `pglite.toml` pins an upstream `@electric-sql/pglite` release (version,
//! source tarball, SHA-256 and size of every file). `build.rs` verifies and
//! zstd-compresses those files and embeds them into the binary via
//! `include_bytes!`; at runtime [`ensure_installed`] extracts them on first use
//! into `~/.pogdb/bin/pglite-<version>/`, verifying each file's SHA-256.
//!
//! Nothing here executes the engine — see `pogdb-runtime` (M0.3).

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use pogdb_core::PogdbPaths;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Schema version of `pglite.toml` this build understands.
pub const MANIFEST_SCHEMA_VERSION: u32 = 1;

/// Raw `pglite.toml`, embedded so the runtime manifest always matches the
/// artifacts compiled into this binary.
pub const MANIFEST_TOML: &str = include_str!("../pglite.toml");

/// One file that makes up a PGlite runtime payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactFile {
    /// Install name relative to the artifact directory, e.g. `pglite.wasm`.
    pub name: String,
    /// Path of the file inside the upstream npm tarball.
    pub archive_path: String,
    /// Lowercase hex SHA-256 of the uncompressed file.
    pub sha256: String,
    /// Size in bytes after decompression.
    pub size: u64,
}

/// A pinned PGlite release, as shipped inside a pogdb build.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactManifest {
    pub schema: u32,
    /// Upstream PGlite version, e.g. `0.5.17`.
    pub pglite_version: String,
    /// PostgreSQL version compiled into the WASM module, e.g. `18.7`.
    pub postgres_version: String,
    /// Source URL of the upstream release archive.
    pub source: String,
    /// Lowercase hex SHA-256 of the upstream archive.
    pub source_sha256: String,
    /// Size of the upstream archive in bytes.
    pub source_size: u64,
    pub files: Vec<ArtifactFile>,
}

impl ArtifactManifest {
    /// Manifest version this build understands.
    pub fn supported_schema(&self) -> bool {
        self.schema == MANIFEST_SCHEMA_VERSION
    }
}

/// The pinned manifest for this build.
pub fn manifest() -> &'static ArtifactManifest {
    static MANIFEST: OnceLock<ArtifactManifest> = OnceLock::new();
    MANIFEST.get_or_init(|| {
        let parsed: ArtifactManifest =
            toml::from_str(MANIFEST_TOML).expect("embedded pglite.toml is valid TOML");
        assert!(
            parsed.supported_schema(),
            "embedded pglite.toml uses an unsupported schema"
        );
        parsed
    })
}

/// Pinned PGlite version, e.g. `0.5.17`.
pub fn pglite_version() -> &'static str {
    &manifest().pglite_version
}

/// PostgreSQL version compiled into the pinned PGlite module, e.g. `18.7`.
pub fn postgres_version() -> &'static str {
    &manifest().postgres_version
}

struct EmbeddedFile {
    name: &'static str,
    sha256: &'static str,
    size: u64,
    compressed_size: u64,
    data: &'static [u8],
}

mod embedded {
    use super::EmbeddedFile;
    include!(concat!(env!("OUT_DIR"), "/embedded.rs"));
}

/// Metadata of one artifact compiled into this binary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EmbeddedArtifact {
    pub name: &'static str,
    pub sha256: &'static str,
    /// Uncompressed size in bytes.
    pub size: u64,
    /// Size of the zstd payload stored in the binary.
    pub compressed_size: u64,
}

/// Artifacts embedded in this build (in manifest order).
pub fn embedded_artifacts() -> Vec<EmbeddedArtifact> {
    embedded::EMBEDDED
        .iter()
        .map(|file| EmbeddedArtifact {
            name: file.name,
            sha256: file.sha256,
            size: file.size,
            compressed_size: file.compressed_size,
        })
        .collect()
}

/// Directory that holds the extracted artifacts of the pinned release:
/// `~/.pogdb/bin/pglite-<version>/`.
pub fn install_dir(paths: &PogdbPaths) -> PathBuf {
    paths
        .bin_dir()
        .join(format!("pglite-{}", manifest().pglite_version))
}

/// True when every pinned artifact is present and passes its checksum.
pub fn is_installed(paths: &PogdbPaths) -> bool {
    let dir = install_dir(paths);
    manifest()
        .files
        .iter()
        .all(|file| file_matches(&dir.join(&file.name), &file.sha256, file.size))
}

/// Result of [`ensure_installed`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallReport {
    /// Where the artifacts live (`~/.pogdb/bin/pglite-<version>/`).
    pub dir: PathBuf,
    /// Files decompressed and written on this call.
    pub extracted: Vec<String>,
    /// Files that were already present and valid.
    pub skipped: Vec<String>,
}

/// Extract missing (or corrupt) bundled artifacts into [`install_dir`].
///
/// Safe to call on every start: valid files are skipped, partial files are
/// replaced atomically (temp file + rename) after their SHA-256 is verified.
pub fn ensure_installed(paths: &PogdbPaths) -> Result<InstallReport, BundleError> {
    let dir = install_dir(paths);
    std::fs::create_dir_all(&dir).map_err(|source| BundleError::Io {
        path: dir.clone(),
        source,
    })?;

    let mut extracted = Vec::new();
    let mut skipped = Vec::new();
    for file in &manifest().files {
        let target = dir.join(&file.name);
        if file_matches(&target, &file.sha256, file.size) {
            skipped.push(file.name.clone());
            continue;
        }
        let payload = embedded::EMBEDDED
            .iter()
            .find(|embedded| embedded.name == file.name)
            .ok_or_else(|| BundleError::MissingEmbedded {
                name: file.name.clone(),
            })?;
        let capacity = usize::try_from(file.size).map_err(|_| BundleError::TooLarge {
            name: file.name.clone(),
            size: file.size,
        })?;
        let bytes = zstd::bulk::decompress(payload.data, capacity).map_err(|source| {
            BundleError::Decompress {
                name: file.name.clone(),
                source,
            }
        })?;
        let actual = sha256_hex(&bytes);
        if bytes.len() as u64 != file.size || actual != file.sha256 {
            return Err(BundleError::Corrupt {
                path: PathBuf::from(format!("<embedded:{}>", file.name)),
                expected: file.sha256.clone(),
                actual,
            });
        }
        let partial = dir.join(format!("{}.part", file.name));
        std::fs::write(&partial, &bytes).map_err(|source| BundleError::Io {
            path: partial.clone(),
            source,
        })?;
        if target.exists() {
            std::fs::remove_file(&target).map_err(|source| BundleError::Io {
                path: target.clone(),
                source,
            })?;
        }
        std::fs::rename(&partial, &target).map_err(|source| BundleError::Io {
            path: target.clone(),
            source,
        })?;
        extracted.push(file.name.clone());
    }

    Ok(InstallReport {
        dir,
        extracted,
        skipped,
    })
}

/// Errors surfaced while installing bundled artifacts.
#[derive(Debug, thiserror::Error)]
pub enum BundleError {
    #[error("failed to access {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("embedded artifact `{name}` is missing from this build")]
    MissingEmbedded { name: String },

    #[error("embedded artifact `{name}` is too large ({size} bytes) for this platform")]
    TooLarge { name: String, size: u64 },

    #[error("failed to decompress embedded artifact `{name}`: {source}")]
    Decompress {
        name: String,
        #[source]
        source: std::io::Error,
    },

    #[error("checksum mismatch for {path}: expected {expected}, got {actual}")]
    Corrupt {
        path: PathBuf,
        expected: String,
        actual: String,
    },
}

fn file_matches(path: &Path, expected_sha: &str, expected_size: u64) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    if !metadata.is_file() || metadata.len() != expected_size {
        return false;
    }
    match std::fs::read(path) {
        Ok(bytes) => sha256_hex(&bytes) == expected_sha,
        Err(_) => false,
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_paths(tag: &str) -> PogdbPaths {
        let dir =
            std::env::temp_dir().join(format!("pogdb-bundle-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        PogdbPaths::with_root(dir)
    }

    #[test]
    fn manifest_is_current_and_matches_embedded_payloads() {
        let manifest = manifest();
        assert!(manifest.supported_schema());
        assert_eq!(manifest.pglite_version, "0.5.17");
        assert_eq!(manifest.postgres_version, "18.7");
        assert!(manifest.files.len() >= 17);

        let embedded = embedded_artifacts();
        assert_eq!(embedded.len(), manifest.files.len());
        for (file, payload) in manifest.files.iter().zip(&embedded) {
            assert_eq!(file.name, payload.name);
            assert_eq!(file.sha256, payload.sha256);
            assert_eq!(file.size, payload.size);
            if file.name.ends_with(".gz") {
                assert!(
                    payload.compressed_size > 0,
                    "{} should have a non-empty payload",
                    file.name
                );
            } else {
                assert!(
                    payload.compressed_size < payload.size,
                    "{} should shrink under zstd",
                    file.name
                );
            }
        }
    }

    #[test]
    fn installs_extracts_and_is_idempotent() {
        let paths = temp_paths("install");
        assert!(!is_installed(&paths));

        let expected_count = manifest().files.len();
        let first = ensure_installed(&paths).expect("first install");
        assert_eq!(first.dir, install_dir(&paths));
        assert_eq!(first.extracted.len(), expected_count);
        assert!(first.skipped.is_empty());
        assert!(is_installed(&paths));
        for file in &manifest().files {
            let on_disk = std::fs::read(first.dir.join(&file.name)).expect("artifact on disk");
            assert_eq!(on_disk.len() as u64, file.size);
            assert_eq!(sha256_hex(&on_disk), file.sha256);
        }

        let second = ensure_installed(&paths).expect("second install");
        assert!(second.extracted.is_empty());
        assert_eq!(second.skipped.len(), expected_count);

        let _ = std::fs::remove_dir_all(paths.root());
    }

    #[test]
    fn repairs_corrupt_artifact() {
        let paths = temp_paths("repair");
        let report = ensure_installed(&paths).expect("install");
        let target = report.dir.join("initdb.wasm");
        std::fs::write(&target, b"truncated").expect("corrupt artifact");
        assert!(!is_installed(&paths));

        let repaired = ensure_installed(&paths).expect("repair");
        assert_eq!(repaired.extracted, vec!["initdb.wasm".to_owned()]);
        assert_eq!(repaired.skipped.len(), manifest().files.len() - 1);
        assert!(is_installed(&paths));

        let _ = std::fs::remove_dir_all(paths.root());
    }
}

