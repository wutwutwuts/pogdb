//! Build script for `pogdb-bundle`.
//!
//! Reads `pglite.toml`, makes sure the pinned upstream artifacts are in the
//! local artifact cache (downloading and checksum-verifying the npm tarball on
//! first use), zstd-compresses them, and emits `$OUT_DIR/embedded.rs` with
//! `include_bytes!` entries so the compressed payloads ship inside the binary.
//!
//! Environment:
//! - `POGDB_ARTIFACT_CACHE` overrides the cache directory (default:
//!   `<workspace>/target/pogdb-artifacts`).
//! - `POGDB_OFFLINE=1` forbids downloading; a cold cache is then a build error.

use std::env;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use flate2::read::GzDecoder;
use serde::Deserialize;
use sha2::{Digest, Sha256};

#[derive(Debug, Deserialize)]
struct Manifest {
    schema: u32,
    pglite_version: String,
    source: String,
    source_sha256: String,
    source_size: u64,
    files: Vec<ArtifactFile>,
}

#[derive(Debug, Deserialize)]
struct ArtifactFile {
    name: String,
    archive_path: String,
    sha256: String,
    size: u64,
}

fn main() {
    let manifest_dir =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let manifest_path = manifest_dir.join("pglite.toml");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", manifest_path.display());
    println!("cargo:rerun-if-env-changed=POGDB_ARTIFACT_CACHE");
    println!("cargo:rerun-if-env-changed=POGDB_OFFLINE");

    let manifest_text = fs::read_to_string(&manifest_path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", manifest_path.display()));
    let manifest: Manifest = toml::from_str(&manifest_text)
        .unwrap_or_else(|err| panic!("failed to parse {}: {err}", manifest_path.display()));
    assert_eq!(manifest.schema, 1, "unsupported pglite.toml schema");
    assert!(
        !manifest.files.is_empty(),
        "pglite.toml must list at least one artifact"
    );

    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    let artifacts_out = out_dir.join("artifacts");
    fs::create_dir_all(&artifacts_out).expect("create OUT_DIR/artifacts");

    let cache_dir = cache_dir(&manifest_dir);
    fs::create_dir_all(&cache_dir).expect("create artifact cache directory");

    let mut missing = Vec::new();
    for file in &manifest.files {
        let cached = cache_dir.join(&file.name);
        if !is_valid(&cached, &file.sha256, file.size) {
            missing.push(file);
        }
    }

    if !missing.is_empty() {
        if env::var_os("POGDB_OFFLINE").is_some() {
            panic!(
                "pogdb-bundle: cached artifacts are missing or corrupt in {} and POGDB_OFFLINE is set",
                cache_dir.display()
            );
        }
        let tarball = cache_dir.join(format!("pglite-{}.tgz", manifest.pglite_version));
        if !is_valid(&tarball, &manifest.source_sha256, manifest.source_size) {
            eprintln!(
                "pogdb-bundle: downloading {} (first build only)",
                manifest.source
            );
            download(&manifest.source, &tarball)
                .unwrap_or_else(|err| panic!("failed to download {}: {err}", manifest.source));
            let (actual, actual_size) = sha256_file(&tarball).expect("hash downloaded tarball");
            assert_eq!(
                actual, manifest.source_sha256,
                "sha256 mismatch for downloaded {}",
                manifest.source
            );
            assert_eq!(
                actual_size, manifest.source_size,
                "size mismatch for downloaded {}",
                manifest.source
            );
        }
        extract_missing(&tarball, &manifest, &cache_dir).unwrap_or_else(|err| {
            panic!(
                "failed to extract artifacts from {}: {err}",
                tarball.display()
            )
        });
    }

    let mut generated = String::from("pub(crate) static EMBEDDED: &[EmbeddedFile] = &[\n");
    for file in &manifest.files {
        let source = cache_dir.join(&file.name);
        let bytes = fs::read(&source)
            .unwrap_or_else(|err| panic!("failed to read {}: {err}", source.display()));
        let compressed = zstd::bulk::compress(&bytes, 12)
            .unwrap_or_else(|err| panic!("failed to compress {}: {err}", file.name));
        let out_path = artifacts_out.join(format!("{}.zst", file.name));
        fs::write(&out_path, &compressed).expect("write compressed artifact");
        let out_path_str = out_path.to_str().expect("artifact path is valid UTF-8");
        generated.push_str(&format!(
            "    EmbeddedFile {{ name: {name:?}, sha256: {sha:?}, size: {size}, compressed_size: {csize}, data: include_bytes!({path:?}) }},\n",
            name = file.name,
            sha = file.sha256,
            size = file.size,
            csize = compressed.len() as u64,
            path = out_path_str,
        ));
    }
    generated.push_str("];\n");
    fs::write(out_dir.join("embedded.rs"), generated).expect("write embedded.rs");
}

fn cache_dir(manifest_dir: &Path) -> PathBuf {
    if let Some(dir) = env::var_os("POGDB_ARTIFACT_CACHE") {
        return PathBuf::from(dir);
    }
    let workspace_root = manifest_dir
        .parent()
        .and_then(Path::parent)
        .unwrap_or(manifest_dir);
    workspace_root.join("target").join("pogdb-artifacts")
}

fn is_valid(path: &Path, expected_sha: &str, expected_size: u64) -> bool {
    matches!(verify(path, expected_sha, expected_size), Ok(true))
}

fn verify(path: &Path, expected_sha: &str, expected_size: u64) -> std::io::Result<bool> {
    let (sha, size) = match sha256_file(path) {
        Ok(result) => result,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(err),
    };
    Ok(size == expected_size && sha == expected_sha)
}

fn sha256_file(path: &Path) -> std::io::Result<(String, u64)> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    Ok((hex(&hasher.finalize()), total))
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn download(url: &str, dest: &Path) -> Result<(), String> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(30))
        .timeout_read(Duration::from_secs(120))
        .build();
    let response = agent.get(url).call().map_err(|err| err.to_string())?;
    let partial = dest.with_extension("tgz.part");
    let mut out = File::create(&partial).map_err(|err| err.to_string())?;
    std::io::copy(&mut response.into_reader(), &mut out).map_err(|err| err.to_string())?;
    drop(out);
    if dest.exists() {
        fs::remove_file(dest).map_err(|err| err.to_string())?;
    }
    fs::rename(&partial, dest).map_err(|err| err.to_string())?;
    Ok(())
}

fn extract_missing(tarball: &Path, manifest: &Manifest, cache_dir: &Path) -> Result<(), String> {
    let file = File::open(tarball).map_err(|err| err.to_string())?;
    let mut archive = tar::Archive::new(GzDecoder::new(file));
    let entries = archive.entries().map_err(|err| err.to_string())?;
    for entry in entries {
        let mut entry = entry.map_err(|err| err.to_string())?;
        let path = entry
            .path()
            .map_err(|err| err.to_string())?
            .to_string_lossy()
            .replace('\\', "/");
        let Some(expected) = manifest.files.iter().find(|file| file.archive_path == path) else {
            continue;
        };
        let mut bytes = Vec::with_capacity(expected.size as usize);
        entry
            .read_to_end(&mut bytes)
            .map_err(|err| err.to_string())?;
        if bytes.len() as u64 != expected.size {
            return Err(format!(
                "size mismatch for {} in archive: expected {}, got {}",
                expected.name,
                expected.size,
                bytes.len()
            ));
        }
        let digest = hex(&Sha256::digest(&bytes));
        if digest != expected.sha256 {
            return Err(format!("sha256 mismatch for {} in archive", expected.name));
        }
        let target = cache_dir.join(&expected.name);
        let partial = cache_dir.join(format!("{}.part", expected.name));
        fs::write(&partial, &bytes).map_err(|err| err.to_string())?;
        if target.exists() {
            fs::remove_file(&target).map_err(|err| err.to_string())?;
        }
        fs::rename(&partial, &target).map_err(|err| err.to_string())?;
    }
    for file in &manifest.files {
        let target = cache_dir.join(&file.name);
        if !is_valid(&target, &file.sha256, file.size) {
            return Err(format!(
                "archive did not contain a valid `{}` (expected {})",
                file.archive_path, file.name
            ));
        }
    }
    Ok(())
}
