//! Workspace layout, validation, cloning, snapshots, branches, and project links.
//!
//! Each workspace stores a `cluster.zst` file under `~/.pogdb/workspaces/<name>/`.
//! Branches live under `<ws>/branches/<branch>/` and snapshots under
//! `<active>/snapshots/<label>/`.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use pogdb_core::PogdbPaths;
use serde::{Deserialize, Serialize};

/// Name of the project link file written by `pogdb link`.
pub const LINK_FILE: &str = ".pogdb.toml";

/// Validate a workspace, branch, or snapshot label.
///
/// Accepts 1–48 lowercase ASCII letters, digits, underscores, or hyphens.
pub fn validate_label(raw: &str) -> Result<String> {
    ensure!(
        (1..=48).contains(&raw.len())
            && raw
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_'),
        "Use 1–48 lowercase letters, digits, underscores or hyphens"
    );
    Ok(raw.to_owned())
}

/// Path to a workspace root directory.
pub fn workspace_dir(paths: &PogdbPaths, workspace: &str) -> PathBuf {
    paths.workspaces_dir().join(workspace)
}

/// Path to the active cluster directory for a `(workspace, branch)` pair.
pub fn branch_dir(paths: &PogdbPaths, workspace: &str, branch: &str) -> PathBuf {
    let ws = workspace_dir(paths, workspace);
    if branch == "main" {
        ws
    } else {
        ws.join("branches").join(branch)
    }
}

/// Path to a snapshot directory under `(workspace, branch)`.
pub fn snapshot_dir(paths: &PogdbPaths, workspace: &str, branch: &str, label: &str) -> PathBuf {
    branch_dir(paths, workspace, branch)
        .join("snapshots")
        .join(label)
}

/// List sorted directory names under `root` that contain a `cluster.zst` file.
pub fn list_clusters(root: &Path) -> Result<Vec<String>> {
    let mut items = Vec::new();
    if root.try_exists()? {
        for entry in fs::read_dir(root)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() && entry.path().join("cluster.zst").is_file() {
                items.push(entry.file_name().to_string_lossy().into_owned());
            }
        }
    }
    items.sort();
    Ok(items)
}

/// Identity of an image file. It changes when the database compacts its log.
fn image_id(file: &Path) -> Result<(u64, std::time::SystemTime)> {
    let meta = fs::metadata(file)?;
    Ok((meta.len(), meta.modified()?))
}

/// Copy the last committed state of `src` into a new directory `dst`. Works
/// while the database is running.
pub fn copy_cluster(src: &Path, dst: &Path) -> Result<()> {
    let image = src.join("cluster.zst");
    let log = src.join("changes.log");
    ensure!(
        image.is_file(),
        "Missing cluster file at {}",
        image.display()
    );
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::create_dir(dst).context("Name already exists or cannot create directory")?;
    let copy = |from: &Path, to: &Path| -> Result<()> {
        fs::copy(from, to)?;
        fs::File::options().write(true).open(to)?.sync_all()?;
        Ok(())
    };
    let run = || -> Result<()> {
        let tmp = dst.join("cluster.tmp");
        for _ in 0..20 {
            // The log belongs to one image. Start over if that image was
            // replaced meanwhile. A torn log tail is ignored when opened.
            let before = image_id(&image)?;
            copy(&image, &tmp)?;
            if log.try_exists()? {
                copy(&log, &dst.join("changes.log"))?;
            }
            if image_id(&image)? == before {
                return Ok(fs::rename(&tmp, dst.join("cluster.zst"))?);
            }
        }
        bail!("The database is too busy to copy. Try again")
    };
    run().inspect_err(|_| {
        let _ = fs::remove_dir_all(dst);
    })
}

/// Return the size on disk of the database in `dir`, or 0 if absent.
pub fn cluster_bytes(dir: &Path) -> u64 {
    ["cluster.zst", "changes.log"]
        .iter()
        .filter_map(|name| fs::metadata(dir.join(name)).ok())
        .map(|meta| meta.len())
        .sum()
}

/// Remove a workspace directory safely. Refuses to delete `"default"`.
pub fn remove_workspace(paths: &PogdbPaths, name: &str) -> Result<()> {
    let name = validate_label(name)?;
    ensure!(name != "default", "Cannot delete the default workspace");
    let dir = workspace_dir(paths, &name);
    ensure!(dir.try_exists()?, "Workspace `{name}` does not exist");
    fs::remove_dir_all(&dir)?;
    Ok(())
}

/// Metadata stored in `.pogdb.toml` to bind a project directory to a workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectLink {
    pub workspace: String,
    #[serde(default = "default_branch")]
    pub branch: String,
}

fn default_branch() -> String {
    "main".to_owned()
}

impl ProjectLink {
    pub fn load(dir: &Path) -> Result<Option<Self>> {
        let path = dir.join(LINK_FILE);
        if !path.try_exists()? {
            return Ok(None);
        }
        let raw = fs::read_to_string(&path)
            .with_context(|| format!("failed to read {}", path.display()))?;
        let link: Self =
            toml::from_str(&raw).with_context(|| format!("failed to parse {}", path.display()))?;
        validate_label(&link.workspace)?;
        validate_label(&link.branch)?;
        Ok(Some(link))
    }

    pub fn save(&self, dir: &Path) -> Result<PathBuf> {
        validate_label(&self.workspace)?;
        validate_label(&self.branch)?;
        let path = dir.join(LINK_FILE);
        let content = toml::to_string_pretty(self)?;
        let tmp = dir.join(format!("{LINK_FILE}.tmp"));
        fs::write(&tmp, content)?;
        fs::rename(&tmp, &path)?;
        Ok(path)
    }
}

/// Ensure a valid timestamped snapshot label.
pub fn timestamp_label(prefix: &str) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    format!("{prefix}-{now}")
}

/// Build a canonical Postgres connection URL for a local workspace.
pub fn local_url(host: &str, port: u16, workspace: &str) -> String {
    format!("postgresql://postgres@{host}:{port}/{workspace}?sslmode=disable")
}

/// Fail cleanly if `name` is not an existing workspace.
pub fn ensure_workspace_exists(paths: &PogdbPaths, name: &str) -> Result<PathBuf> {
    let dir = workspace_dir(paths, name);
    if !dir.join("cluster.zst").is_file() {
        bail!("Workspace `{name}` does not exist");
    }
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn label_validation_accepts_valid_and_rejects_bad() {
        assert_eq!(validate_label("my-app_01").unwrap(), "my-app_01");
        for bad in ["", "Upper", "has space", "a/b", "../x", "a.b"] {
            assert!(validate_label(bad).is_err(), "should reject {bad:?}");
        }
        assert!(validate_label(&"a".repeat(49)).is_err());
    }

    #[test]
    fn copy_list_and_remove_cluster_roundtrip() {
        let root = std::env::temp_dir().join(format!("pogdb-ws-test-{}", timestamp_label("t")));
        let _ = fs::remove_dir_all(&root);
        let paths = PogdbPaths::with_root(&root);
        let src = workspace_dir(&paths, "default");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("cluster.zst"), b"fake-cluster-bytes").unwrap();

        let snap = snapshot_dir(&paths, "default", "main", "s1");
        copy_cluster(&src, &snap).unwrap();
        assert_eq!(
            list_clusters(&paths.workspaces_dir()).unwrap(),
            vec!["default"]
        );
        assert_eq!(list_clusters(&src.join("snapshots")).unwrap(), vec!["s1"]);
        assert_eq!(cluster_bytes(&snap), 18);
        assert!(remove_workspace(&paths, "default").is_err());

        let app = workspace_dir(&paths, "app");
        copy_cluster(&src, &app).unwrap();
        assert_eq!(
            list_clusters(&paths.workspaces_dir()).unwrap(),
            vec!["app", "default"]
        );
        remove_workspace(&paths, "app").unwrap();
        assert_eq!(
            list_clusters(&paths.workspaces_dir()).unwrap(),
            vec!["default"]
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn project_link_roundtrip() {
        let dir = std::env::temp_dir().join(format!("pogdb-link-test-{}", timestamp_label("t")));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        assert!(ProjectLink::load(&dir).unwrap().is_none());

        let link = ProjectLink {
            workspace: "myapp".into(),
            branch: "feat-1".into(),
        };
        link.save(&dir).unwrap();
        assert_eq!(ProjectLink::load(&dir).unwrap().unwrap(), link);
        let _ = fs::remove_dir_all(&dir);
    }
}
