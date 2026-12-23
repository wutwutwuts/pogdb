use super::*;
use anyhow::{Result, bail, ensure};

use pogdb_proxy::WorkspaceBoot as Boot;
use serde_json::{Value, json};
use std::{fs, path::Path};
pub struct Admin {
    pub(super) gateway: Arc<pogdb_proxy::Gateway>,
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
    pogdb_workspace::validate_label(v.as_str().unwrap_or(""))
}
fn list(root: &Path) -> Result<Vec<String>> {
    pogdb_workspace::list_clusters(root)
}
fn copy(src: &Path, dst: &Path) -> Result<()> {
    pogdb_workspace::copy_cluster(src, dst)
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
        if let Some(requested) = body["workspace"].as_str() {
            ensure!(
                requested == self.workspace && self.branch == "main",
                "Open the requested workspace on main before this operation"
            );
        }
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
                let n = name()?;
                ensure!(n != "postgres", "postgres is an alias for default");
                let target = root.join(&n);
                self.gateway
                    .reserve_project(&n, &target)
                    .context("Workspace already exists or cannot be created")?;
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
                    copy(
                        &active,
                        &snaps.join(pogdb_workspace::timestamp_label("before-restore")),
                    )?;
                }
                if restore {
                    self.gateway
                        .active()
                        .switch((self.boot)(&target, true)?, true)?;
                } else {
                    let project = self
                        .gateway
                        .project(&format!("{w}~{b}"))?
                        .context("Unknown workspace")?;
                    self.gateway.select(project);
                }
                self.revision += 1;
                self.workspace = w;
                self.branch = b;
            }
            "remove" => {
                let target = name()?;
                ensure!(
                    target != self.workspace,
                    "Switch away from `{target}` before deleting it"
                );
                self.gateway.remove_project(&target, || {
                    pogdb_workspace::remove_workspace(paths, &target)
                })?;
            }
            "reset" => {
                ensure!(!sharing, "Stop LAN sharing before resetting the database");
                let hard = body["hard"].as_bool().unwrap_or(false);
                if !hard {
                    copy(
                        &active,
                        &snaps.join(pogdb_workspace::timestamp_label("before-reset")),
                    )?;
                }
                let fresh = (self.boot)(&active, false)?;
                self.gateway.active().switch(fresh, true)?;
                self.revision += 1;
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
    if state.allow_remote {
        if body["action"] != "status" {
            return StatusCode::FORBIDDEN.into_response();
        }
        return axum::Json(json!({
            "revision":admin.revision, "workspace":admin.workspace, "branch":admin.branch,
            "ephemeral":admin.ephemeral, "workspaces":[admin.workspace], "branches":[admin.branch],
            "snapshots":[], "pg":state.config.server.pg_port, "ui":state.port
        })).into_response();
    }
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
