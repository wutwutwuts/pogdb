//! Postgres v3 wire-protocol TCP gateway (M0.4 — single-backend bridge).
//!
//! Accepts standard Postgres clients (`psql`, `node-postgres`, Prisma, Drizzle,
//! etc.), synthesizes the startup handshake, batches extended-protocol frames
//! up to `Sync`/`Flush`, and forwards raw wire bytes straight into
//! `PGliteSession::exec_protocol_raw`.

use std::net::SocketAddr;
use std::sync::Arc;
mod scheduler;
mod session;
pub mod sql;
pub use scheduler::{Client, Gateway, WorkspaceBoot};
pub use session::cancel;

use anyhow::{Context, Result};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const SSL_REQUEST_CODE: u32 = 80_877_103;
const CANCEL_REQUEST_CODE: u32 = 80_877_102;
const GSSENC_REQUEST_CODE: u32 = 80_877_104;
const PROTOCOL_V3: u32 = 196_608;
/// A client may sit silently in an open transaction for this long while others
/// wait for the backend. Without waiters there is no limit.
const LEASE_IDLE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);
const MAX_BATCH_BYTES: usize = 256 * 1024 * 1024;
const MAX_COPY_BYTES: usize = 1024 * 1024 * 1024;

/// Bind `addr` and serve Postgres wire clients until Ctrl-C.
pub async fn serve(
    addr: &str,
    session: Arc<Gateway>,
    on_ready: impl FnOnce(SocketAddr),
) -> Result<()> {
    let endpoint: SocketAddr = addr.parse()?;
    anyhow::ensure!(
        endpoint.ip().is_loopback(),
        "development gateway requires loopback"
    );
    let listener = TcpListener::bind(endpoint)
        .await
        .with_context(|| format!("failed to bind Postgres wire listener on {addr}"))?;
    serve_listener(listener, session, on_ready).await
}

pub async fn serve_listener(
    listener: TcpListener,
    session: Arc<Gateway>,
    on_ready: impl FnOnce(SocketAddr),
) -> Result<()> {
    let local_addr = listener.local_addr()?;
    anyhow::ensure!(
        local_addr.ip().is_loopback(),
        "development gateway requires loopback"
    );
    on_ready(local_addr);

    // Keep the signal subscription alive across accepts.
    let shutdown = tokio::signal::ctrl_c();
    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            biased;
            result = &mut shutdown => {
                result.context("failed to listen for Ctrl+C")?;
                break;
            }
            accept = listener.accept() => {
                let (stream, _peer) = accept?;
                let _ = stream.set_nodelay(true);
                let session = Arc::clone(&session);
                tokio::spawn(async move {
                    if let Err(err) = handle_client(stream, session, None, _peer).await {
                        eprintln!("Postgres connection closed: {err:#}");
                    }
                });
            }
        }
    }
    Ok(())
}

/// Read one tagged message, tag and length included. `None` means the client
/// left or stalled in a transaction that others wait for.
async fn read_frame(
    stream: &mut (impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin),
    client: &Client,
    limit: usize,
) -> Result<Option<Vec<u8>>> {
    let frame = {
        // One pinned future: `read_exact` loses data if it is dropped midway.
        let read = async {
            let mut header = [0u8; 5];
            if stream.read_exact(&mut header).await.is_err() {
                return Ok(None);
            }
            let len = u32::from_be_bytes(header[1..].try_into()?) as usize;
            anyhow::ensure!(len >= 4, "invalid message length");
            if len > limit {
                return Ok(Some(Vec::new()));
            }
            let mut frame = vec![0u8; len + 1];
            frame[..5].copy_from_slice(&header);
            if stream.read_exact(&mut frame[5..]).await.is_err() {
                return Ok(None);
            }
            Ok(Some(frame))
        };
        tokio::pin!(read);
        let started = std::time::Instant::now();
        loop {
            match tokio::time::timeout(std::time::Duration::from_secs(1), &mut read).await {
                Ok(frame) => break Some(frame?),
                Err(_) if !client.holds_lease() || !client.contended() => {}
                Err(_) if started.elapsed() >= LEASE_IDLE_TIMEOUT => break None,
                Err(_) => {}
            }
        }
    };
    let error = match frame {
        Some(Some(frame)) if frame.is_empty() => {
            error_response("FATAL", "54000", "message is too large", None)
        }
        Some(frame) => return Ok(frame),
        None => error_response(
            "FATAL",
            "25P03",
            "terminating connection due to idle-in-transaction timeout",
            None,
        ),
    };
    let _ = stream.write_all(&error).await;
    let _ = stream.shutdown().await;
    Ok(None)
}

/// Collect COPY data until the client finishes. PGlite cannot return to the
/// network between CopyInResponse and CopyData.
async fn collect_copy(
    stream: &mut (impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin),
    client: &Client,
    batch: &mut Vec<u8>,
    extended: bool,
) -> Result<bool> {
    if extended {
        // The server ignores a Sync sent before the data.
        batch.truncate(batch.len() - 5);
    }
    let mut done = false;
    let mut too_large = false;
    loop {
        let Some(frame) = read_frame(stream, client, MAX_BATCH_BYTES).await? else {
            return Ok(false);
        };
        match frame[0] {
            b'd' if !done && !too_large => {
                too_large = batch.len() + frame.len() > MAX_COPY_BYTES;
                if !too_large {
                    batch.extend_from_slice(&frame);
                }
            }
            b'c' | b'f' if !done => {
                done = true;
                if too_large {
                    let reason = b"COPY data exceeds 1 GB\0";
                    batch.push(b'f');
                    batch.extend_from_slice(&(4 + reason.len() as u32).to_be_bytes());
                    batch.extend_from_slice(reason);
                } else {
                    batch.extend_from_slice(&frame);
                }
            }
            b'S' if done => {
                batch.extend_from_slice(&frame);
                return Ok(true);
            }
            b'X' => return Ok(false),
            _ => {}
        }
        if done && !extended {
            return Ok(true);
        }
    }
}

/// Remove replies the client already received before it sent COPY data.
fn strip_copy_replies(response: &mut Vec<u8>, extended: bool) {
    let mut offset = 0;
    let mut known = 0;
    let mut remove = None;
    for (tag, body) in pogdb_runtime::engine::frames(response) {
        let end = offset + 5 + body.len();
        if tag == b'G' {
            remove = Some(if extended { 0..end } else { offset..end });
            break;
        }
        // The statement failed before COPY started.
        if extended && matches!(tag, b'1' | b'2' | b'n' | b't') && known == offset {
            known = end;
        }
        offset = end;
    }
    response.drain(remove.unwrap_or(0..known));
}

pub async fn handle_client(
    mut stream: impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    session: Arc<Gateway>,
    auth: Option<(&str, &str)>,
    peer: SocketAddr,
) -> Result<()> {
    let mut client;
    // 1. Handshake phase (handle optional SSLRequest before StartupMessage).
    loop {
        let mut len_buf = [0u8; 4];
        if stream.read_exact(&mut len_buf).await.is_err() {
            return Ok(());
        }
        let len = u32::from_be_bytes(len_buf) as usize;
        if !(8..=16_384).contains(&len) {
            return Ok(());
        }
        let mut body = vec![0u8; len - 4];
        stream.read_exact(&mut body).await?;
        let code = u32::from_be_bytes([body[0], body[1], body[2], body[3]]);

        if code == SSL_REQUEST_CODE {
            anyhow::ensure!(auth.is_none(), "unexpected nested TLS request");
            stream.write_all(b"N").await?;
            continue;
        }
        if code == GSSENC_REQUEST_CODE {
            stream.write_all(b"N").await?;
            continue;
        }
        if code == CANCEL_REQUEST_CODE {
            if let Some(key) = body.get(4..12) {
                session::cancel(
                    u32::from_be_bytes(key[..4].try_into()?),
                    u32::from_be_bytes(key[4..].try_into()?),
                );
            }
            return Ok(());
        }
        if code >> 16 == PROTOCOL_V3 >> 16 {
            if code != PROTOCOL_V3 {
                // NegotiateProtocolVersion: only 3.0 is available here.
                stream.write_all(b"v\0\0\0\x0c\0\x03\0\0\0\0\0\0").await?;
            }
            let fields: Vec<&[u8]> = body[4..].split(|b| *b == 0).collect();
            let startup_param = |key: &[u8]| -> Option<&[u8]> {
                fields
                    .chunks_exact(2)
                    .find(|pair| pair[0] == key)
                    .map(|pair| pair[1])
            };
            if let Some((expected_user, secret)) = auth {
                use subtle::ConstantTimeEq;
                let provided_user = startup_param(b"user").unwrap_or_default();
                let user_ok = bool::from(provided_user.ct_eq(expected_user.as_bytes()));
                stream.write_all(b"R\0\0\0\x08\0\0\0\x03").await?;
                let tag = stream.read_u8().await?;
                let len = stream.read_u32().await?;
                anyhow::ensure!(
                    tag == b'p' && (5..=1024).contains(&len),
                    "invalid password packet"
                );
                let mut provided = vec![0; len as usize - 4];
                stream.read_exact(&mut provided).await?;
                let pass_ok = bool::from(provided.ct_eq(format!("{secret}\0").as_bytes()));
                if !(user_ok && pass_ok) {
                    let error = b"SFATAL\0C28P01\0MInvalid sharing username or password\0\0";
                    stream.write_u8(b'E').await?;
                    stream.write_u32(4 + error.len() as u32).await?;
                    stream.write_all(error).await?;
                    stream.shutdown().await?;
                    return Ok(());
                }
            }
            let app = startup_param(b"application_name")
                .map(|val| String::from_utf8_lossy(val).chars().take(96).collect())
                .unwrap_or_default();
            let db_name = startup_param(b"database")
                .map(|val| String::from_utf8_lossy(val).into_owned())
                .unwrap_or_default();
            // LAN credentials grant access only to the explicitly shared project.
            let route = if auth.is_some() {
                Ok(Some(session.active()))
            } else {
                session.resolve_database(db_name).await
            };
            let target = match route {
                Ok(Some(target)) => target,
                failure => {
                    let error: &[u8] = if let Err(err) = failure {
                        eprintln!("Workspace startup failed: {err:#}");
                        b"SFATAL\0C58000\0MWorkspace could not be opened\0\0"
                    } else {
                        b"SFATAL\0C3D000\0MDatabase does not exist\0\0"
                    };
                    stream.write_u8(b'E').await?;
                    stream.write_u32(4 + error.len() as u32).await?;
                    stream.write_all(error).await?;
                    return Ok(());
                }
            };
            client = target.connect(peer.to_string(), app);
            if let Some((username, _)) = auth {
                client.restrict_to_shared();
                client.set_identity(username);
            } else if let Some(user) = startup_param(b"user") {
                let user = std::str::from_utf8(user)?;
                anyhow::ensure!(user.len() <= 63, "Username exceeds PostgreSQL name length");
                client.set_identity(user);
            }
            let settings = startup_settings(&fields);
            for (name, value) in &settings {
                client.set_startup(name, value);
            }
            let reply = build_startup_response(client.id as u32, client.secret, &settings);
            stream.write_all(&reply).await?;
            break;
        }
        return Ok(());
    }

    let result = serve_queries(&mut stream, &session, &mut client, auth.is_none()).await;
    drop(client);
    session.trim();
    result
}

/// Query phase: batch extended-protocol messages until Sync or Flush.
async fn serve_queries(
    stream: &mut (impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin),
    session: &Arc<Gateway>,
    client: &mut Client,
    local: bool,
) -> Result<()> {
    let mut batch: Vec<u8> = Vec::new();
    loop {
        let limit = MAX_BATCH_BYTES - batch.len();
        let Some(frame) = read_frame(stream, client, limit).await? else {
            return Ok(());
        };
        let tag = frame[0];
        if tag == b'X' {
            return Ok(());
        }

        // Route CREATE/DROP DATABASE to isolated ephemeral PGlite shadow instances
        // when configured (so `prisma migrate dev` works natively without an external
        // shadow DB). Otherwise fail fast with SQLSTATE 0A000.
        if local
            && tag == b'Q'
            && batch.is_empty()
            && !client.holds_lease()
            && let Some(ddl) = parse_db_ddl(&frame[5..])
        {
            let msg = match ddl {
                DbDdl::Create { name } => match session.create_shadow_db(&name).await {
                    Ok(()) => command_complete_and_ready("CREATE DATABASE"),
                    Err((code, err)) => error_response("ERROR", code, &err, Some(b'I')),
                },
                DbDdl::Drop { name, if_exists } => match session.drop_shadow_db(&name, if_exists) {
                    Ok(()) => command_complete_and_ready("DROP DATABASE"),
                    Err((code, err)) => error_response("ERROR", code, &err, Some(b'I')),
                },
            };
            stream.write_all(&msg).await?;
            continue;
        }

        if batch.is_empty() {
            batch = frame;
        } else {
            batch.extend_from_slice(&frame);
        }
        if !matches!(tag, b'Q' | b'S' | b'H' | b'c' | b'f') {
            continue;
        }
        let mut request = std::mem::take(&mut batch);
        let copy = match tag {
            b'Q' | b'S' => sql::copy_in(&request, client.plans()),
            _ => None,
        };
        if let Some(copy) = &copy {
            // The real column count is unknown until the statement runs.
            let mut reply = copy.prelude.clone();
            reply.extend_from_slice(b"G\0\0\0\x07");
            reply.extend_from_slice(&[copy.format, 0, 0]);
            stream.write_all(&reply).await?;
            if !collect_copy(stream, client, &mut request, tag == b'S').await? {
                return Ok(());
            }
        }
        let mut response = client.execute(request).await?;
        if copy.is_some() {
            strip_copy_replies(&mut response, tag == b'S');
        }
        if !response.is_empty() {
            stream.write_all(&response).await?;
        }
        if client.closed {
            // The engine restarted, so this session no longer exists.
            stream.shutdown().await?;
            return Ok(());
        }
    }
}

/// Settings from the startup packet: `TimeZone=...` and `options=-c name=value`.
fn startup_settings(fields: &[&[u8]]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for pair in fields.chunks_exact(2) {
        let (Ok(name), Ok(value)) = (std::str::from_utf8(pair[0]), std::str::from_utf8(pair[1]))
        else {
            continue;
        };
        match name {
            "" => break,
            "user" | "database" | "replication" => {}
            "options" => {
                // Backslash escapes the next character, as in PostgreSQL.
                let mut words = vec![String::new()];
                let mut chars = value.chars();
                while let Some(c) = chars.next() {
                    match c {
                        '\\' => words.last_mut().unwrap().extend(chars.next()),
                        c if c.is_whitespace() => words.push(String::new()),
                        c => words.last_mut().unwrap().push(c),
                    }
                }
                let mut words = words.into_iter().filter(|w| !w.is_empty());
                while let Some(word) = words.next() {
                    let setting = if word == "-c" {
                        words.next()
                    } else {
                        word.strip_prefix("--")
                            .or_else(|| word.strip_prefix("-c"))
                            .map(str::to_owned)
                    };
                    if let Some((name, value)) = setting.as_deref().and_then(|s| s.split_once('='))
                    {
                        out.push((name.replace('-', "_"), value.to_owned()));
                    }
                }
            }
            _ if name.starts_with("_pq_.") => {}
            _ => out.push((name.to_owned(), value.to_owned())),
        }
    }
    out
}

/// Build an ErrorResponse, followed by ReadyForQuery if `status` is given.
pub(crate) fn error_response(
    severity: &str,
    code: &str,
    message: &str,
    status: Option<u8>,
) -> Vec<u8> {
    let body = format!("S{severity}\0V{severity}\0C{code}\0M{message}\0\0");
    let mut out = Vec::with_capacity(5 + body.len() + 6);
    out.push(b'E');
    out.extend_from_slice(&((4 + body.len()) as u32).to_be_bytes());
    out.extend_from_slice(body.as_bytes());
    if let Some(status) = status {
        out.extend_from_slice(b"Z\0\0\0\x05");
        out.push(status);
    }
    out
}

fn command_complete_and_ready(tag: &str) -> Vec<u8> {
    let body_len = tag.len() + 1;
    let mut out = Vec::with_capacity(5 + body_len + 6);
    out.push(b'C');
    out.extend_from_slice(&((4 + body_len) as u32).to_be_bytes());
    out.extend_from_slice(tag.as_bytes());
    out.push(0);
    out.extend_from_slice(b"Z\0\0\0\x05I");
    out
}

#[derive(Debug, PartialEq, Eq)]
enum DbDdl {
    Create { name: String },
    Drop { name: String, if_exists: bool },
}

fn parse_ident(s: &str) -> Option<(String, &str)> {
    let s = s.trim_start();
    if let Some(rest) = s.strip_prefix('"') {
        let mut out = String::new();
        let mut chars = rest.char_indices();
        while let Some((i, ch)) = chars.next() {
            if ch == '"' {
                if let Some((_, '"')) = chars.clone().next() {
                    chars.next();
                    out.push('"');
                } else {
                    return (!out.is_empty()).then_some((out, &rest[i + 1..]));
                }
            } else {
                out.push(ch);
            }
        }
        None
    } else {
        let end = s
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '$'))
            .unwrap_or(s.len());
        (end > 0).then(|| (s[..end].to_ascii_lowercase(), &s[end..]))
    }
}

fn strip_leading_comments(mut s: &str) -> &str {
    loop {
        s = s.trim_start();
        if let Some(rest) = s.strip_prefix("--") {
            s = rest.split_once('\n').map_or("", |(_, after)| after);
        } else if let Some(rest) = s.strip_prefix("/*") {
            s = rest.split_once("*/").map_or("", |(_, after)| after);
        } else {
            return s;
        }
    }
}

fn parse_db_ddl(payload: &[u8]) -> Option<DbDdl> {
    let raw = payload.split(|b| *b == 0).next()?;
    let s = strip_leading_comments(std::str::from_utf8(raw).ok()?);
    let (kw1, rest) = parse_ident(s)?;
    let (kw2, rest) = parse_ident(rest)?;
    if kw1 == "create" && kw2 == "database" {
        let (name, _tail) = parse_ident(rest)?;
        Some(DbDdl::Create { name })
    } else if kw1 == "drop" && kw2 == "database" {
        let mut rest = rest.trim_start();
        let mut if_exists = false;
        if let Some((w1, r1)) = parse_ident(rest)
            && w1 == "if"
            && let Some((w2, r2)) = parse_ident(r1)
            && w2 == "exists"
        {
            if_exists = true;
            rest = r2;
        }
        let (name, _tail) = parse_ident(rest)?;
        Some(DbDdl::Drop { name, if_exists })
    } else {
        None
    }
}

/// Synthesize `AuthenticationOk`, standard `ParameterStatus` messages,
/// `BackendKeyData`, and `ReadyForQuery('I')`.
pub fn build_startup_response(pid: u32, secret: u32, settings: &[(String, String)]) -> Vec<u8> {
    let mut out = Vec::with_capacity(256);

    // AuthenticationOk ('R', len=8, 0)
    out.push(b'R');
    out.extend_from_slice(&8i32.to_be_bytes());
    out.extend_from_slice(&0i32.to_be_bytes());

    let params = [
        ("server_version", "18.7"),
        ("server_encoding", "UTF8"),
        ("client_encoding", "UTF8"),
        ("DateStyle", "ISO, MDY"),
        ("integer_datetimes", "on"),
        ("standard_conforming_strings", "on"),
        ("TimeZone", "UTC"),
        ("is_superuser", "on"),
        ("application_name", ""),
    ];
    for (k, v) in params {
        let v = settings
            .iter()
            .rev()
            .find(|(name, _)| name.eq_ignore_ascii_case(k) && k != "DateStyle")
            .map_or(v, |(_, value)| value.as_str());
        let len = (4 + k.len() + 1 + v.len() + 1) as i32;
        out.push(b'S');
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(k.as_bytes());
        out.push(0);
        out.extend_from_slice(v.as_bytes());
        out.push(0);
    }

    // BackendKeyData ('K', len=12, pid, secret)
    out.push(b'K');
    out.extend_from_slice(&12i32.to_be_bytes());
    out.extend_from_slice(&pid.to_be_bytes());
    out.extend_from_slice(&secret.to_be_bytes());

    // ReadyForQuery ('Z', len=5, 'I')
    out.push(b'Z');
    out.extend_from_slice(&5i32.to_be_bytes());
    out.push(b'I');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_response_contains_auth_and_ready() {
        let resp = build_startup_response(7, 9, &[]);
        assert_eq!(resp[0], b'R');
        assert_eq!(&resp[resp.len() - 6..], b"Z\0\0\0\x05I");
    }

    #[test]
    fn reads_startup_options() {
        let packet = b"user\0me\0TimeZone\0Asia/Bangkok\0options\0-c search_path=a,\\ b --work-mem=8MB -cjit=off\0\0";
        let fields: Vec<&[u8]> = packet.split(|b| *b == 0).collect();
        let settings = startup_settings(&fields);
        let settings: Vec<_> = settings
            .iter()
            .map(|(n, v)| (n.as_str(), v.as_str()))
            .collect();
        assert_eq!(
            settings,
            [
                ("TimeZone", "Asia/Bangkok"),
                ("search_path", "a, b"),
                ("work_mem", "8MB"),
                ("jit", "off")
            ]
        );
    }

    #[test]
    fn parses_create_and_drop_database_ddl() {
        assert_eq!(
            parse_db_ddl(b"CREATE DATABASE \"prisma_migrate_shadow_db_123\"\0"),
            Some(DbDdl::Create {
                name: "prisma_migrate_shadow_db_123".into()
            })
        );
        assert_eq!(
            parse_db_ddl(b"/* c */ drop database if exists Shadow;\0"),
            Some(DbDdl::Drop {
                name: "shadow".into(),
                if_exists: true
            })
        );
        assert_eq!(parse_db_ddl(b"SELECT 1\0"), None);
        assert_eq!(parse_db_ddl(b"CREATE TABLE foo(id int)\0"), None);
    }

    #[test]
    fn error_response_has_sqlstate_and_idle() {
        let msg = error_response("ERROR", "0A000", "nope", Some(b'I'));
        assert_eq!(msg[0], b'E');
        assert!(msg.windows(6).any(|w| w == b"C0A000"));
        assert_eq!(&msg[msg.len() - 6..], b"Z\0\0\0\x05I");
    }
}
