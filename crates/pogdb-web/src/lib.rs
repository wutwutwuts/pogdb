//! Embedded WebUI (pogdb Studio) and HTTP API.
//!
//! Static files are embedded directly from `web/dist/` at compile time using
//! `rust-embed`, so the resulting `pogdb` binary serves Studio with zero
//! external files or Node runtime. Run `npm run build` in `web/` before
//! compiling if you update the frontend.

use std::net::SocketAddr;
use std::sync::Arc;

mod admin;
pub use admin::Admin;
use anyhow::Context;
use axum::Router;
use axum::extract::State;
use axum::http::{StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use pogdb_core::{Config, PogdbPaths};
use rust_embed::RustEmbed;
use serde::Serialize;

#[derive(RustEmbed)]
#[folder = "../../web/dist"]
struct StudioAssets;

/// Runtime metadata exposed to the embedded Studio UI.
#[derive(Clone, Debug)]
pub struct WebState {
    pub version: String,
    pub pid: u32,
    pub host: String,
    pub port: u16,
    pub config: Config,
    pub paths: PogdbPaths,
    pub admin: Option<Arc<tokio::sync::Mutex<Admin>>>,
    pub lan: Option<Arc<tokio::sync::Mutex<pogdb_lan::Manager>>>,
    pub allow_remote: bool,
}

impl WebState {
    pub fn new(host: String, port: u16, config: Config, paths: PogdbPaths) -> Self {
        Self {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            pid: std::process::id(),
            host,
            port,
            config,
            paths,
            admin: None,
            lan: None,
            allow_remote: false,
        }
    }
}

#[derive(Serialize)]
struct HealthResponse {
    status: &'static str,
    version: String,
    pid: u32,
    ui_host: String,
    ui_port: u16,
    pg_host: String,
    pg_port: u16,
    pglite_version: &'static str,
    postgres_version: &'static str,
    artifacts_installed: bool,
    home: String,
    studio_assets: usize,
}

/// Number of embedded frontend files bundled into this binary.
pub fn embedded_asset_count() -> usize {
    StudioAssets::iter().count()
}

/// Build the axum router serving `/api/*` and the embedded Studio SPA.
pub fn router(state: WebState) -> Router {
    let shared = Arc::new(state);
    Router::new()
        .route("/api/health", get(health))
        .route("/api/manage", axum::routing::post(admin::manage))
        .route("/api/activity", get(activity))
        .route("/api/query", axum::routing::post(query))
        .route("/api/lan", get(lan_status).post(lan_change))
        .route("/api/lan/discover", get(nearby))
        .route("/api/config", get(config))
        .fallback(static_or_spa)
        .with_state(shared)
}

/// Bind and serve the embedded Studio HTTP server until Ctrl-C is received.
pub async fn serve(state: WebState, on_ready: impl FnOnce(SocketAddr)) -> anyhow::Result<()> {
    anyhow::ensure!(state.host == "127.0.0.1", "Studio requires 127.0.0.1");
    let addr = format!("{}:{}", state.host, state.port);
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .with_context(|| format!("failed to bind Studio listener on {addr}"))?;
    serve_listener(listener, state, on_ready).await
}

pub async fn serve_listener(
    listener: tokio::net::TcpListener,
    state: WebState,
    on_ready: impl FnOnce(SocketAddr),
) -> anyhow::Result<()> {
    serve_listener_until(listener, state, on_ready, shutdown_signal()).await
}

pub async fn serve_listener_until(
    listener: tokio::net::TcpListener,
    state: WebState,
    on_ready: impl FnOnce(SocketAddr),
    shutdown: impl std::future::Future<Output = ()> + Send + 'static,
) -> anyhow::Result<()> {
    let local_addr = listener.local_addr()?;
    anyhow::ensure!(local_addr.ip().is_loopback(), "Studio requires loopback");
    on_ready(local_addr);

    axum::serve(listener, router(state))
        .with_graceful_shutdown(shutdown)
        .await
        .context("Studio HTTP server exited with an error")?;
    Ok(())
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
}

async fn health(State(state): State<Arc<WebState>>) -> impl IntoResponse {
    let payload = HealthResponse {
        status: "ok",
        version: state.version.clone(),
        pid: state.pid,
        ui_host: state.host.clone(),
        ui_port: state.port,
        pg_host: state.config.server.pg_host.clone(),
        pg_port: state.config.server.pg_port,
        pglite_version: pogdb_bundle::pglite_version(),
        postgres_version: pogdb_bundle::postgres_version(),
        artifacts_installed: pogdb_bundle::is_installed(&state.paths),
        home: if state.allow_remote {
            String::new()
        } else {
            state.paths.root().display().to_string()
        },
        studio_assets: embedded_asset_count(),
    };
    axum::Json(payload)
}

async fn config(State(state): State<Arc<WebState>>) -> impl IntoResponse {
    axum::Json(state.config.clone())
}

async fn static_or_spa(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');

    // Never return index.html for missing API routes.
    if path == "api" || path.starts_with("api/") {
        return (
            StatusCode::NOT_FOUND,
            axum::Json(serde_json::json!({
                "error": "not_found",
                "message": format!("API endpoint `/{path}` is not implemented yet"),
            })),
        )
            .into_response();
    }

    if !path.is_empty()
        && let Some(content) = StudioAssets::get(path)
    {
        return asset_response(path, content.data);
    }

    match StudioAssets::get("index.html") {
        Some(index) => asset_response("index.html", index.data),
        None => (
            StatusCode::INTERNAL_SERVER_ERROR,
            "Embedded Studio assets are missing; run `npm run build` in `web/` and rebuild.",
        )
            .into_response(),
    }
}

fn asset_response(path: &str, bytes: std::borrow::Cow<'static, [u8]>) -> Response {
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    let cache = if path.starts_with("assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, mime.as_ref().to_owned()),
            (header::CACHE_CONTROL, cache.to_owned()),
        ],
        bytes,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};

    fn test_state() -> WebState {
        let paths = PogdbPaths::discover().expect("discover paths");
        WebState::new("127.0.0.1".to_owned(), 0, Config::default(), paths)
    }

    async fn send_get(router: Router, path: &str) -> (u16, String, String) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });

        let mut stream = TcpStream::connect(addr).await.unwrap();
        let req = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
        stream.write_all(req.as_bytes()).await.unwrap();
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).await.unwrap();
        server.abort();

        let text = String::from_utf8_lossy(&raw).into_owned();
        let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
        let status = head
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|c| c.parse::<u16>().ok())
            .unwrap_or(0);
        (status, head.to_owned(), body.to_owned())
    }

    #[test]
    fn studio_assets_are_embedded() {
        assert!(StudioAssets::get("index.html").is_some());
        assert!(embedded_asset_count() >= 2);
    }

    #[tokio::test]
    async fn health_and_spa_fallback_and_api_404() {
        let _ = Body::empty();
        let app = router(test_state());

        let (status, head, body) = send_get(app.clone(), "/api/health").await;
        assert_eq!(status, 200);
        assert!(head.to_ascii_lowercase().contains("application/json"));
        let json: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(json["status"], "ok");
        assert_eq!(json["pglite_version"], pogdb_bundle::pglite_version());

        let (status, head, body) = send_get(app.clone(), "/overview").await;
        assert_eq!(status, 200);
        assert!(head.to_ascii_lowercase().contains("text/html"));
        assert!(body.contains("pogdb Studio"));

        let (status, _, body) = send_get(app, "/api/does-not-exist").await;
        assert_eq!(status, 404);
        assert!(body.contains("not_found"));
    }
}

async fn activity(State(state): State<Arc<WebState>>, headers: axum::http::HeaderMap) -> Response {
    if !state.allow_remote {
        let host = headers
            .get(header::HOST)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if host != format!("127.0.0.1:{}", state.port)
            && host != format!("localhost:{}", state.port)
        {
            return StatusCode::FORBIDDEN.into_response();
        }
    }
    let Some(manager) = &state.lan else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    (
        [(header::CACHE_CONTROL, "no-store")],
        axum::Json(if state.allow_remote {
            manager.lock().await.shared_activity()
        } else {
            manager.lock().await.activity()
        }),
    )
        .into_response()
}

async fn lan_status(State(state): State<Arc<WebState>>) -> Response {
    let Some(manager) = &state.lan else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let Some(admin) = &state.admin else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let admin = admin.lock().await;
    let mut status = manager.lock().await.status(false);
    status["workspace"] = admin.workspace.clone().into();
    status["revision"] = admin.revision.into();
    if !admin.ephemeral {
        status["saved"] =
            pogdb_lan::profile::defaults(&state.paths.workspaces_dir().join(&admin.workspace));
    }
    axum::Json(status).into_response()
}

async fn nearby() -> Response {
    match pogdb_lan::discover().await {
        Ok(value) => axum::Json(value).into_response(),
        Err(e) => (StatusCode::SERVICE_UNAVAILABLE, e.to_string()).into_response(),
    }
}

async fn lan_change(
    State(state): State<Arc<WebState>>,
    headers: axum::http::HeaderMap,
    axum::Json(body): axum::Json<serde_json::Value>,
) -> Response {
    let Some(manager) = &state.lan else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    if !local_request(&state, &headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    // Remote Studio is protected by Basic Auth in `pogdb-lan`. Expose the
    // database/Studio APIs, while keeping host LAN controls strictly loopback-only.
    let pg_port = state.config.server.pg_port;
    let mut remote_state = (*state).clone();
    remote_state.allow_remote = true;
    let remote = Router::new()
        .route("/api/health", get(health))
        .route("/api/activity", get(activity))
        .route("/api/query", axum::routing::post(query))
        .route("/api/manage", axum::routing::post(admin::manage))
        .route(
            "/api/remote",
            get(move || async move {
                axum::Json(
                    serde_json::json!({"pg":pg_port,"postgres":pogdb_bundle::postgres_version()}),
                )
            }),
        )
        .route(
            "/api/lan",
            get(|| async { StatusCode::FORBIDDEN }).post(|| async { StatusCode::FORBIDDEN }),
        )
        .fallback(static_or_spa)
        .with_state(Arc::new(remote_state));
    // Same lock order as workspace switching. Keep selection fixed while binding.
    let Some(admin) = &state.admin else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let admin = admin.lock().await;
    let mut manager = manager.lock().await;
    let mut body = body;
    let starting_saved = body["action"] == "start-profile";
    if matches!(
        body["action"].as_str(),
        Some("profiles" | "save-profile" | "forget-profile" | "start-profile")
    ) {
        if admin.ephemeral {
            return (
                StatusCode::BAD_REQUEST,
                "Profiles require a persistent workspace",
            )
                .into_response();
        }
        let root = state.paths.workspaces_dir();
        let live = manager.status(false);
        let result = (|| -> anyhow::Result<serde_json::Value> {
            let names = pogdb_workspace::list_clusters(&root)?;
            if body["action"] != "profiles" {
                anyhow::ensure!(
                    body["revision"].as_u64() == Some(admin.revision),
                    "Workspace changed. Refresh Studio."
                );
                anyhow::ensure!(
                    live["enabled"] != true,
                    "Stop sharing before changing profiles."
                );
                let name =
                    pogdb_workspace::validate_label(body["workspace"].as_str().unwrap_or(""))?;
                anyhow::ensure!(names.contains(&name), "Unknown workspace");
                let path = root.join(&name);
                let saved = pogdb_lan::profile::load(&path);
                if body["action"] == "forget-profile" {
                    std::fs::remove_file(path.join("lan.json"))?;
                } else {
                    let start = body["action"] == "start-profile";
                    let settings = if start { &saved } else { &body };
                    let ip = &settings["ip"];
                    anyhow::ensure!(
                        live["addresses"]
                            .as_array()
                            .is_some_and(|ips| ips.contains(ip)),
                        "Network changed. Select a private IPv4 address."
                    );
                    let user = settings["user"].as_str().unwrap_or("").trim();
                    anyhow::ensure!(
                        !user.is_empty() && user.len() <= 63 && !user.contains([':', '\0']),
                        "Choose a username of 1–63 bytes without a colon."
                    );
                    let password = if start || body["reuse"] == true {
                        pogdb_lan::profile::password(&saved)?
                    } else {
                        body["password"].as_str().unwrap_or("").to_owned()
                    };
                    anyhow::ensure!(
                        !password.is_empty() && password.len() <= 256 && !password.contains('\0'),
                        "Enter a password of 1–256 bytes."
                    );
                    let tls = settings["tls"].as_bool().unwrap_or(true);
                    if start {
                        anyhow::ensure!(
                            admin.workspace == name && admin.branch == "main",
                            "Open this workspace on main first."
                        );
                        return Ok(
                            serde_json::json!({"action":"on","user":user,"password":password,"ip":ip,"tls":tls,"remember":true,"revision":admin.revision}),
                        );
                    }
                    pogdb_lan::profile::save(
                        &path,
                        &serde_json::json!({"ip":ip,"user":user,"tls":tls}),
                        Some(&password),
                    )?;
                }
            }
            let profiles: Vec<_> = names
                .iter()
                .filter_map(|name| {
                    let mut p = pogdb_lan::profile::defaults(&root.join(name));
                    if p["remember"] != true {
                        return None;
                    }
                    p["workspace"] = name.clone().into();
                    Some(p)
                })
                .collect();
            Ok(
                serde_json::json!({"profiles":profiles,"addresses":live["addresses"],"supported":cfg!(windows)}),
            )
        })();
        match result {
            Ok(value) if body["action"] == "start-profile" => body = value,
            Ok(value) => {
                return ([(header::CACHE_CONTROL, "no-store")], axum::Json(value)).into_response();
            }
            Err(e) => return (StatusCode::BAD_REQUEST, format!("{e:#}")).into_response(),
        }
    }
    let start = body["action"] == "on";
    let dir = state.paths.workspaces_dir().join(&admin.workspace);
    if start
        && body["revision"]
            .as_u64()
            .is_some_and(|v| v != admin.revision)
    {
        return (StatusCode::CONFLICT, "Workspace changed. Choose again.").into_response();
    }
    if start && !starting_saved && !admin.ephemeral {
        let saved = pogdb_lan::profile::load(&dir);
        for key in ["user", "tls", "ip"] {
            if body[key].is_null() && !saved[key].is_null() {
                body[key] = saved[key].clone();
            }
        }
        if body["reuse"].is_null()
            && body["password"].is_null()
            && saved["protected"].is_string()
            && body["user"] == saved["user"]
        {
            body["reuse"] = true.into();
            body["remember"] = true.into();
        }
        if body["reuse"] == true {
            match pogdb_lan::profile::password(&saved) {
                Ok(password) => body["password"] = password.into(),
                Err(e) => return (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
            }
        }
    }
    match manager.change(&body, remote.clone()).await {
        Ok(mut value) => {
            if start && !starting_saved && !admin.ephemeral {
                let credentials = manager.status(true);
                let remember = body["remember"] == true;
                let password = if remember {
                    credentials["password"].as_str()
                } else {
                    None
                };
                if let Err(e) = pogdb_lan::profile::save(&dir, &value, password) {
                    let _ = manager
                        .change(&serde_json::json!({"action":"off"}), remote)
                        .await;
                    return (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        format!("Sharing stopped. Cannot save settings: {e}"),
                    )
                        .into_response();
                }
            }
            value["workspace"] = admin.workspace.clone().into();
            value["revision"] = admin.revision.into();
            ([(header::CACHE_CONTROL, "no-store")], axum::Json(value)).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, format!("{e:#}")).into_response(),
    }
}

fn local_request(state: &WebState, headers: &axum::http::HeaderMap) -> bool {
    if headers.get("x-pogdb-local").and_then(|v| v.to_str().ok()) != Some("1") {
        return false;
    }
    if state.allow_remote {
        return true;
    }
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !(host == format!("127.0.0.1:{}", state.port) || host == format!("localhost:{}", state.port))
        || headers
            .get(header::ORIGIN)
            .is_some_and(|v| v.as_bytes() != format!("http://{host}").as_bytes())
    {
        return false;
    }
    true
}

// Studio generates a fresh random key for each run. Remove it even when
// the HTTP client disconnects before the backend finishes.
static RUNS: std::sync::Mutex<Vec<(String, bool, u32, u32)>> = std::sync::Mutex::new(Vec::new());
struct ActiveRun(u32);
impl Drop for ActiveRun {
    fn drop(&mut self) {
        RUNS.lock().unwrap().retain(|entry| entry.2 != self.0);
    }
}

async fn query(
    State(state): State<Arc<WebState>>,
    headers: axum::http::HeaderMap,
    axum::Json(body): axum::Json<serde_json::Value>,
) -> Response {
    if !local_request(&state, &headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(manager) = &state.lan else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let key = body["runId"]
        .as_str()
        .filter(|v| v.len() == 36 && v.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'));
    if body["cancel"] == true {
        let runs = RUNS.lock().unwrap();
        if let Some((_, _, id, secret)) = runs
            .iter()
            .find(|(k, remote, _, _)| Some(k.as_str()) == key && *remote == state.allow_remote)
        {
            pogdb_proxy::cancel(*id, *secret);
            return StatusCode::NO_CONTENT.into_response();
        }
        return (StatusCode::NOT_FOUND, "Query is no longer active.").into_response();
    }
    let Some(sql) = body["sql"]
        .as_str()
        .filter(|s| !s.contains('\0') && !s.trim().is_empty())
    else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Some(admin) = &state.admin else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let current = admin.lock().await;
    if body["revision"]
        .as_u64()
        .is_some_and(|v| v != current.revision)
    {
        return (
            StatusCode::CONFLICT,
            "Database changed. Reload Studio first.",
        )
            .into_response();
    }
    if state.allow_remote && body.get("workspace").is_some() {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mut client = if let Some(db) = body["workspace"].as_str() {
        match current.gateway.resolve_database(db.to_owned()).await {
            Ok(Some(project)) => project.connect("Loopback".into(), "CLI".into()),
            _ => return (StatusCode::BAD_REQUEST, "Cannot open workspace").into_response(),
        }
    } else {
        let Some(client) = manager.lock().await.studio_client(state.allow_remote) else {
            return StatusCode::FORBIDDEN.into_response();
        };
        client
    };
    drop(current);
    use pogdb_runtime::engine::{encode_simple_query, parse_backend_frames};
    let _active = if let Some(key) = key {
        let mut runs = RUNS.lock().unwrap();
        if runs.iter().any(|r| r.0 == key) {
            return StatusCode::CONFLICT.into_response();
        }
        runs.push((
            key.to_owned(),
            state.allow_remote,
            client.id as u32,
            client.secret,
        ));
        Some(ActiveRun(client.id as u32))
    } else {
        None
    };
    let Ok(reply) = client.execute(encode_simple_query(sql)).await else {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            "Query failed. Check the daemon log.",
        )
            .into_response();
    };
    let mut columns = Vec::new();
    let mut rows = Vec::new();
    let mut commands = Vec::new();
    let multiple = body["multiple"] == true;
    let limit = if multiple {
        body["rowLimit"].as_u64().unwrap_or(500).clamp(1, 10_000) as usize
    } else {
        500
    };
    let mut results = Vec::new();
    let mut total = 0usize;
    let mut notices = Vec::new();
    for (tag, bytes) in parse_backend_frames(&reply) {
        match tag {
            'E' | 'N' => {
                let field = |tag: u8| {
                    bytes
                        .split(|b| *b == 0)
                        .find_map(|part| part.strip_prefix(&[tag]))
                        .map(|v| String::from_utf8_lossy(v).into_owned())
                };
                let message = field(b'M').unwrap_or_else(|| "Query failed".into());
                if tag == 'N' {
                    notices.push(message);
                    continue;
                }
                if multiple {
                    return (
                        StatusCode::BAD_REQUEST,
                        axum::Json(serde_json::json!({
                            "message":message,"code":field(b'C'),"detail":field(b'D'),
                            "hint":field(b'H'),"position":field(b'P')
                        })),
                    )
                        .into_response();
                }
                return (StatusCode::BAD_REQUEST, message).into_response();
            }
            'C' => {
                let command = String::from_utf8_lossy(&bytes)
                    .trim_end_matches('\0')
                    .to_string();
                if multiple {
                    results.push(serde_json::json!({"command":command,"columns":columns,"rows":rows,"total":total}));
                    rows.clear();
                    columns.clear();
                    total = 0;
                }
                commands.push(command);
            }
            'T' => {
                columns.clear();
                rows.clear();
                let mut rest = &bytes[2..];
                while let Some(end) = rest.iter().position(|b| *b == 0) {
                    columns.push(String::from_utf8_lossy(&rest[..end]).into_owned());
                    rest = &rest[end + 19..];
                }
            }
            'D' => {
                total += 1;
                if rows.len() >= limit {
                    continue;
                }
                let mut row = Vec::new();
                let mut rest = &bytes[2..];
                while rest.len() >= 4 {
                    let n = i32::from_be_bytes(rest[..4].try_into().unwrap());
                    rest = &rest[4..];
                    if n < 0 {
                        row.push(None)
                    } else {
                        row.push(Some(
                            String::from_utf8_lossy(&rest[..n as usize]).into_owned(),
                        ));
                        rest = &rest[n as usize..];
                    }
                }
                rows.push(row);
            }
            _ => {}
        }
    }
    if !reply.ends_with(b"Z\0\0\0\x05I") {
        return (
            StatusCode::BAD_REQUEST,
            "Include COMMIT in the same run. Open transactions are rolled back.",
        )
            .into_response();
    }
    let payload = if multiple {
        serde_json::json!({"results":results,"notices":notices})
    } else {
        serde_json::json!({"columns":columns,"rows":rows,"commands":commands})
    };
    ([(header::CACHE_CONTROL, "no-store")], axum::Json(payload)).into_response()
}
