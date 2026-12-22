//! Postgres v3 wire-protocol TCP gateway (M0.4 — single-backend bridge).
//!
//! Accepts standard Postgres clients (`psql`, `node-postgres`, Prisma, Drizzle,
//! etc.), synthesizes the startup handshake, batches extended-protocol frames
//! up to `Sync`/`Flush`, and forwards raw wire bytes straight into
//! `PGliteSession::exec_protocol_raw`.

use std::net::SocketAddr;
use std::sync::Arc;
mod scheduler;
pub use scheduler::{Client, Gateway};

use anyhow::{Context, Result};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const SSL_REQUEST_CODE: u32 = 80_877_103;
const CANCEL_REQUEST_CODE: u32 = 80_877_102;
const PROTOCOL_V3: u32 = 196_608;
/// Max time a client may sit silently while holding the exclusive backend lease
/// (open transaction or unfinished Flush extended query). Prevents one stalled
/// client from deadlocking the entire single-backend gateway.
const LEASE_IDLE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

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

    loop {
        tokio::select! {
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
            _ = tokio::signal::ctrl_c() => {
                break;
            }
        }
    }
    Ok(())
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
        if code == CANCEL_REQUEST_CODE {
            return Ok(());
        }
        if code == PROTOCOL_V3 {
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
            client = session.connect(peer.to_string(), app);
            let mut reply = build_startup_response();
            let end = reply.len() - 6;
            reply[end - 8..end - 4].copy_from_slice(&(client.id as u32).to_be_bytes());
            stream.write_all(&reply).await?;
            break;
        }
        return Ok(());
    }

    // 2. Query phase: read framed messages, batch extended-protocol messages until Sync/Flush.
    let mut batch: Vec<u8> = Vec::new();
    let mut hdr = [0u8; 5];
    loop {
        let read_hdr = if client.holds_lease() {
            match tokio::time::timeout(LEASE_IDLE_TIMEOUT, stream.read_exact(&mut hdr)).await {
                Ok(res) => res,
                Err(_) => {
                    let msg = error_and_ready(
                        "25P03",
                        "terminating connection due to idle-in-transaction timeout",
                    );
                    let _ = stream.write_all(&msg).await;
                    let _ = stream.shutdown().await;
                    return Ok(());
                }
            }
        } else {
            stream.read_exact(&mut hdr).await
        };
        if read_hdr.is_err() {
            return Ok(());
        }
        let tag = hdr[0];
        let len = u32::from_be_bytes([hdr[1], hdr[2], hdr[3], hdr[4]]) as usize;
        if len < 4 || batch.len() as u64 + len as u64 + 1 > 16 * 1024 * 1024 {
            return Ok(());
        }
        if tag == b'X' {
            return Ok(());
        }

        let mut payload = vec![0u8; len - 4];
        if !payload.is_empty() {
            stream.read_exact(&mut payload).await?;
        }

        // Guard against CREATE/DROP DATABASE on single-database PGlite so tools like
        // `prisma migrate dev` fail fast with a clear SQLSTATE instead of hanging or
        // running shadow-DB migrations against the active database.
        if tag == b'Q'
            && batch.is_empty()
            && !client.holds_lease()
            && let Some(stmt) = unsupported_db_ddl(&payload)
        {
            let msg = error_and_ready(
                "0A000",
                &format!(
                    "{stmt} is not supported in pogdb single-database mode; use a separate workspace or `prisma db push`"
                ),
            );
            stream.write_all(&msg).await?;
            continue;
        }

        batch.push(tag);
        batch.extend_from_slice(&hdr[1..5]);
        batch.extend_from_slice(&payload);

        let should_flush = matches!(tag, b'Q' | b'S' | b'H' | b'c' | b'f');
        if !should_flush {
            continue;
        }

        let resp = client.execute(std::mem::take(&mut batch)).await?;
        if !resp.is_empty() {
            stream.write_all(&resp).await?;
        }
    }
}

fn error_and_ready(code: &str, message: &str) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(b"SERROR\0V");
    body.extend_from_slice(b"ERROR\0C");
    body.extend_from_slice(code.as_bytes());
    body.push(0);
    body.push(b'M');
    body.extend_from_slice(message.as_bytes());
    body.extend_from_slice(b"\0\0");

    let mut out = Vec::with_capacity(5 + body.len() + 6);
    out.push(b'E');
    out.extend_from_slice(&((4 + body.len()) as u32).to_be_bytes());
    out.extend_from_slice(&body);
    out.extend_from_slice(b"Z\0\0\0\x05I");
    out
}

fn unsupported_db_ddl(payload: &[u8]) -> Option<&'static str> {
    let raw = payload.split(|b| *b == 0).next()?;
    let mut s = std::str::from_utf8(raw).ok()?.trim_start();
    // Skip leading line/block comments.
    loop {
        if let Some(rest) = s.strip_prefix("--") {
            s = rest.split_once('\n').map_or("", |(_, after)| after).trim_start();
        } else if let Some(rest) = s.strip_prefix("/*") {
            s = rest.split_once("*/").map_or("", |(_, after)| after).trim_start();
        } else {
            break;
        }
    }
    let mut words = s.split_whitespace();
    let first = words.next()?;
    let second = words.next()?;
    if first.eq_ignore_ascii_case("CREATE") && second.eq_ignore_ascii_case("DATABASE") {
        Some("CREATE DATABASE")
    } else if first.eq_ignore_ascii_case("DROP") && second.eq_ignore_ascii_case("DATABASE") {
        Some("DROP DATABASE")
    } else {
        None
    }
}

/// Synthesize `AuthenticationOk`, standard `ParameterStatus` messages,
/// `BackendKeyData`, and `ReadyForQuery('I')`.
pub fn build_startup_response() -> Vec<u8> {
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
    ];
    for (k, v) in params {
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
    out.extend_from_slice(&(std::process::id() as i32).to_be_bytes());
    out.extend_from_slice(&123_456i32.to_be_bytes());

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
        let resp = build_startup_response();
        assert_eq!(resp[0], b'R');
        assert_eq!(&resp[resp.len() - 6..], b"Z\0\0\0\x05I");
    }

    #[test]
    fn detects_unsupported_database_ddl() {
        assert_eq!(
            unsupported_db_ddl(b"CREATE DATABASE \"shadow\"\0"),
            Some("CREATE DATABASE")
        );
        assert_eq!(
            unsupported_db_ddl(b"/* c */ drop database if exists shadow;\0"),
            Some("DROP DATABASE")
        );
        assert_eq!(unsupported_db_ddl(b"SELECT 1\0"), None);
        assert_eq!(unsupported_db_ddl(b"CREATE TABLE foo(id int)\0"), None);
    }

    #[test]
    fn error_and_ready_has_sqlstate_and_idle() {
        let msg = error_and_ready("0A000", "nope");
        assert_eq!(msg[0], b'E');
        assert!(msg.windows(6).any(|w| w == b"C0A000"));
        assert_eq!(&msg[msg.len() - 6..], b"Z\0\0\0\x05I");
    }
}
