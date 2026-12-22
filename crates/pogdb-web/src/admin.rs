use super::*;
use anyhow::{Result, bail, ensure};
use pogdb_runtime::engine::PGliteSession;
use serde_json::{Value, json};
use std::{fs, path::Path};
type Boot = Box<dyn Fn(&Path, bool) -> Result<PGliteSession> + Send + Sync>;
pub struct Admin {
    gateway: Arc<pogdb_proxy::Gateway>,
    boot: Boot,
    workspace: String,
    branch: String,
    ephemeral: bool,
    pub revision: u64,
}
impl std::fmt::Debug for Admin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Studio admin")
    }
}
fn label(v: &Value) -> Result<String> {
    let s = v.as_str().unwrap_or("");
    ensure!(
        (1..=48).contains(&s.len())
            && s.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_'),
        "Use 1–48 lowercase letters, digits, underscores or hyphens"
    );
    Ok(s.to_owned())
}
fn list(root: &Path) -> Result<Vec<String>> {
    let mut items = vec![];
    if root.try_exists()? {
        for entry in fs::read_dir(root)? {
            let e = entry?;
            if e.file_type()?.is_dir() && e.path().join("cluster.zst").is_file() {
                items.push(e.file_name().to_string_lossy().into_owned());
            }
        }
    }
    items.sort();
    Ok(items)
}
fn copy(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst.parent().unwrap())?;
    fs::create_dir(dst).context("Name already exists or cannot create directory")?;
    let tmp = dst.join("cluster.tmp");
    fs::copy(src.join("cluster.zst"), &tmp)?;
    fs::File::options().write(true).open(&tmp)?.sync_all()?;
    fs::rename(tmp, dst.join("cluster.zst"))?;
    Ok(())
}
impl Admin {
    pub fn new(gateway: Arc<pogdb_proxy::Gateway>, ephemeral: bool, boot: Boot) -> Self {
        gateway.log("Database started", 0);
        Self {
            gateway,
            ephemeral,
            revision: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64,
            boot,
            workspace: "default".into(),
            branch: "main".into(),
        }
    }
    fn run(&mut self, paths: &PogdbPaths, body: Value, sharing: bool) -> Result<Value> {
        let root = paths.workspaces_dir();
        let ws = root.join(&self.workspace);
        let branches = ws.join("branches");
        let active = if self.branch == "main" {
            ws.clone()
        } else {
            branches.join(&self.branch)
        };
        let snaps = active.join("snapshots");
        let action = body["action"].as_str().unwrap_or("");
        let name = || label(&body["name"]);
        ensure!(
            body["revision"].as_u64().is_none_or(|v| v == self.revision),
            "Database changed. Reload Studio first."
        );
        match action {
            "status" => {}
            "logs" => return Ok(self.gateway.logs()),
            "settings" => {
                let pg = body["pg"].as_u64().context("Invalid database port")?;
                let ui = body["ui"].as_u64().context("Invalid Studio port")?;
                ensure!(
                    pg != ui && (1..=65535).contains(&pg) && (1..=65535).contains(&ui),
                    "Choose two different ports from 1 to 65535"
                );
                let path = paths.config_file();
                let mut doc = if path.try_exists()? {
                    fs::read_to_string(&path)?.parse::<toml_edit::DocumentMut>()?
                } else {
                    toml_edit::DocumentMut::new()
                };
                doc["server"]["pg_port"] = toml_edit::value(pg as i64);
                doc["server"]["ui_port"] = toml_edit::value(ui as i64);
                let tmp = path.with_extension("toml.tmp");
                fs::write(&tmp, doc.to_string())?;
                fs::rename(tmp, path)?;
            }
            _ if self.ephemeral => {
                bail!("Restart without --ephemeral to manage persistent storage")
            }
            "create" => {
                let target = root.join(name()?);
                fs::create_dir(&target).context("Workspace already exists or cannot be created")?;
                drop((self.boot)(&target, false)?);
            }
            "snapshot" => copy(&active, &snaps.join(name()?))?,
            "branch" => {
                let n = name()?;
                ensure!(n != "main", "Reserved branch name");
                copy(&active, &branches.join(n))?;
            }
            "open" | "checkout" | "restore" => {
                ensure!(!sharing, "Stop LAN sharing before changing databases");
                let (w, b) = match action {
                    "open" => (name()?, "main".into()),
                    "checkout" => (self.workspace.clone(), name()?),
                    _ => (self.workspace.clone(), self.branch.clone()),
                };
                let mut target = root.join(&w);
                if b != "main" {
                    target = target.join("branches").join(&b);
                }
                let restore = action == "restore";
                if restore {
                    target = snaps.join(name()?);
                }
                ensure!(target.join("cluster.zst").is_file(), "Missing cluster file");
                if restore {
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)?
                        .as_millis();
                    copy(&active, &snaps.join(format!("before-restore-{now}")))?;
                }
                self.gateway
                    .switch((self.boot)(&target, restore)?, restore)?;
                self.revision += 1;
                self.workspace = w;
                self.branch = b;
            }
            _ => bail!("Unknown action"),
        }
        if action != "status" {
            self.gateway.log(
                &format!("{} · {}/{}", action, self.workspace, self.branch),
                0,
            );
        }
        let current = root.join(&self.workspace);
        let dir = if self.branch == "main" {
            current.clone()
        } else {
            current.join("branches").join(&self.branch)
        };
        let settings = Config::load(&paths.config_file())?.server;
        Ok(
            json!({"revision":self.revision,"workspace":self.workspace,"branch":self.branch,"ephemeral":self.ephemeral,
 "workspaces":list(&root)?,"branches":list(&current.join("branches"))?,"snapshots":list(&dir.join("snapshots"))?,
 "bytes":if self.ephemeral{0}else{fs::metadata(dir.join("cluster.zst"))?.len()},"pg":settings.pg_port,"ui":settings.ui_port}),
        )
    }
}
pub async fn manage(
    State(state): State<Arc<WebState>>,
    headers: axum::http::HeaderMap,
    axum::Json(body): axum::Json<Value>,
) -> Response {
    if !local_request(&state, &headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let (Some(admin), Some(lan)) = (&state.admin, &state.lan) else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let mut admin = admin.clone().lock_owned().await;
    let lan = lan.clone().lock_owned().await;
    let paths = state.paths.clone();
    let result = tokio::task::spawn_blocking(move || {
        let sharing = lan.status(false)["enabled"] == true;
        admin.run(&paths, body, sharing)
    })
    .await;
    match result {
        Ok(Ok(data)) => axum::Json(data).into_response(),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, format!("{e:#}")).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
