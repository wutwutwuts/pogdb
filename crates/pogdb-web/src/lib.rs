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
        home: if state.allow_remote { String::new() } else { state.paths.root().display().to_string() },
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
        if host != format!("127.0.0.1:{}", state.port) && host != format!("localhost:{}", state.port)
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
    axum::Json(manager.lock().await.status(false)).into_response()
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
    let mut manager = manager.lock().await;
    match manager.change(&body, remote).await {
        Ok(value) => ([(header::CACHE_CONTROL, "no-store")], axum::Json(value)).into_response(),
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
    for (tag, bytes) in parse_backend_frames(&reply) {
        match tag {
            'E' => {
                let message = bytes
                    .split(|b| *b == 0)
                    .find_map(|field| field.strip_prefix(b"M"))
                    .unwrap_or(b"Query failed");
                return (
                    StatusCode::BAD_REQUEST,
                    String::from_utf8_lossy(message).into_owned(),
                )
                    .into_response();
            }
            'C' => commands.push(
                String::from_utf8_lossy(&bytes)
                    .trim_end_matches('\0')
                    .to_string(),
            ),
            'T' => {
                columns.clear();
                rows.clear();
                let mut rest = &bytes[2..];
                while let Some(end) = rest.iter().position(|b| *b == 0) {
                    columns.push(String::from_utf8_lossy(&rest[..end]).into_owned());
                    rest = &rest[end + 19..];
                }
            }
            'D' if rows.len() < 500 => {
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
    (
        [(header::CACHE_CONTROL, "no-store")],
        axum::Json(serde_json::json!({"columns":columns,"rows":rows,"commands":commands})),
    )
        .into_response()
}
