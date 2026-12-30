//! Session state that survives while other clients use the same backend.

use std::collections::{BTreeSet, HashMap};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

use anyhow::{Result, ensure};
use pogdb_runtime::engine::{PGliteSession, encode_simple_query, frames};

use crate::sql;

const SYNC: &[u8] = b"S\0\0\0\x04";
const IDLE: &[u8] = b"Z\0\0\0\x05I";

/// Saved Parse frames by statement name. The unnamed statement is `""`.
pub type Plans = HashMap<Vec<u8>, Vec<u8>>;

#[derive(Default, Clone)]
pub(crate) struct Session {
    /// SQL that restores settings after another client used the backend.
    pub restore: Vec<String>,
    /// Custom settings (`app.tenant`) seen so far. PostgreSQL does not list them.
    pub custom: BTreeSet<String>,
    pub plans: Plans,
    /// Settings may have changed since `restore` was captured.
    pub dirty: bool,
}

impl Session {
    pub fn set(&mut self, name: &str, value: &str) {
        let quote = |s: &str| format!("E'{}'", s.replace('\\', "\\\\").replace('\'', "''"));
        self.restore.push(format!(
            "SELECT pg_catalog.set_config({},{},false);",
            quote(name),
            quote(value)
        ));
    }
}

/// Lets a CancelRequest reach a statement that is running or queued.
#[derive(Default)]
pub(crate) struct CancelToken {
    pub active: AtomicBool,
    pub flag: Arc<AtomicBool>,
    pub wake: tokio::sync::Notify,
}

static CANCELS: Mutex<Vec<(u32, u32, Arc<CancelToken>)>> = Mutex::new(Vec::new());

impl CancelToken {
    pub fn register(pid: u32, secret: u32) -> Arc<Self> {
        let token = Arc::new(Self::default());
        CANCELS.lock().unwrap().push((pid, secret, token.clone()));
        token
    }

    pub fn unregister(pid: u32) {
        CANCELS.lock().unwrap().retain(|entry| entry.0 != pid);
    }
}

/// Handle a CancelRequest. Unknown keys and idle sessions are ignored.
pub fn cancel(pid: u32, secret: u32) {
    let cancels = CANCELS.lock().unwrap();
    if let Some((_, _, token)) = cancels.iter().find(|e| e.0 == pid && e.1 == secret)
        && token.active.load(Ordering::SeqCst)
    {
        token.flag.store(true, Ordering::SeqCst);
        token.wake.notify_waiters();
    }
}

/// Counts clients waiting for the backend, even if one disconnects meanwhile.
pub(crate) struct Queued<'a>(&'a AtomicUsize);

impl<'a> Queued<'a> {
    pub fn new(count: &'a AtomicUsize) -> Self {
        count.fetch_add(1, Ordering::SeqCst);
        Self(count)
    }
}

impl Drop for Queued<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

pub(crate) struct Backend {
    pub pg: PGliteSession,
    pub last: usize,
    pub pending: bool,
    pub extended: bool,
    /// Statements that exist in the engine for the client `last`.
    loaded: Plans,
}

/// What a `1` or `3` reply refers to, in request order.
enum Change<'a> {
    /// Added by the gateway. The client never sees the reply.
    Injected,
    Parse(&'a [u8], &'a [u8]),
    Close(&'a [u8]),
    ClosePortal,
}

fn cstr(bytes: &[u8]) -> &[u8] {
    bytes.split(|b| *b == 0).next().unwrap_or_default()
}

/// Statement referenced by a Parse, Bind, Describe or Close frame.
pub(crate) fn statement_name(frame: &[u8]) -> Option<&[u8]> {
    match (frame[0], frame.get(5)) {
        (b'P', _) => Some(cstr(&frame[5..])),
        (b'B', _) => {
            let portal = cstr(&frame[5..]).len();
            frame.get(5 + portal + 1..).map(cstr)
        }
        (b'D' | b'C', Some(b'S')) => Some(cstr(&frame[6..])),
        _ => None,
    }
}

/// Split a request into complete frames, tag and length included.
pub(crate) fn split_frames(mut rest: &[u8]) -> Result<Vec<&[u8]>> {
    let mut out = Vec::new();
    while !rest.is_empty() {
        ensure!(rest.len() >= 5, "short frame");
        let n = u32::from_be_bytes(rest[1..5].try_into()?) as usize;
        ensure!(n >= 4 && n < rest.len(), "invalid frame");
        let (frame, next) = rest.split_at(n + 1);
        out.push(frame);
        rest = next;
    }
    Ok(out)
}

pub(crate) fn has_error(response: &[u8]) -> bool {
    frames(response).any(|(tag, _)| tag == b'E')
}

pub(crate) fn has_sqlstate(response: &[u8], code: &[u8; 5]) -> bool {
    frames(response).any(|(tag, body)| {
        tag == b'E'
            && body
                .split(|b| *b == 0)
                .any(|field| field.first() == Some(&b'C') && &field[1..] == code)
    })
}

impl Backend {
    pub fn new(pg: PGliteSession) -> Self {
        Self {
            pg,
            last: 0,
            pending: false,
            extended: false,
            loaded: HashMap::new(),
        }
    }

    /// Forget the previous client after the engine was replaced.
    pub fn reset(&mut self) {
        self.last = 0;
        self.pending = false;
        self.extended = false;
        self.loaded.clear();
    }

    fn simple(&mut self, sql: &str) -> Result<Vec<u8>> {
        self.pg.exec_protocol_raw(&encode_simple_query(sql))
    }

    /// Run gateway SQL that must succeed and leave the given transaction state.
    pub fn run(&mut self, sql: &str, status: u8) -> Result<()> {
        let out = self.simple(sql)?;
        self.pending = !out.ends_with(IDLE);
        ensure!(
            out.last() == Some(&status) && !has_error(&out),
            "session setup failed: {}",
            String::from_utf8_lossy(&out)
        );
        Ok(())
    }

    /// Undo the previous client's session and restore this one.
    pub fn prepare_for_client(&mut self, id: usize, session: &Session, reader: bool) -> Result<()> {
        if self.last == id {
            return Ok(());
        }
        if self.extended {
            let out = self.pg.exec_protocol_raw(SYNC)?;
            self.pending = !out.ends_with(IDLE);
            self.extended = false;
        }
        if self.pending {
            self.run("ROLLBACK", b'I')?;
        }
        if self.last != 0 {
            self.run("DISCARD ALL", b'I')?;
        }
        self.loaded.clear();
        if !session.restore.is_empty() && has_error(&self.simple(&session.restore.concat())?) {
            // Keep every setting that still applies, for example after a role was dropped.
            for sql in &session.restore {
                self.simple(sql)?;
            }
        }
        if reader {
            self.run("SET default_transaction_read_only = on", b'I')?;
        }
        self.last = id;
        Ok(())
    }

    /// Run a client batch. Statements prepared before another client used the
    /// backend are prepared again first, in the same batch, when referenced.
    pub fn run_batch(
        &mut self,
        request: &[u8],
        session: &mut Session,
        cancel: &Arc<AtomicBool>,
    ) -> Result<Vec<u8>> {
        let deallocate = sql::deallocated(request);
        if let Some(name) = &deallocate
            && !self.loaded.contains_key(name)
            && let Some(saved) = session.plans.get(name)
            && !self.extended
        {
            let packet = [saved.as_slice(), SYNC].concat();
            if !has_error(&self.pg.exec_protocol_raw(&packet)?) {
                self.loaded.insert(name.clone(), saved.clone());
            }
        }

        self.pending = true;
        let mut changes = Vec::new();
        let mut defined: Vec<&[u8]> = Vec::new();
        let mut restored: Vec<Vec<u8>> = Vec::new();
        let mut wire = Vec::new();
        let mut copied = 0;
        let mut offset = 0;
        let mut simple = false;
        for frame in split_frames(request)? {
            self.extended = !matches!(frame[0], b'Q' | b'S' | b'c' | b'f' | b'd');
            simple |= frame[0] == b'Q';
            if let Some(name) = statement_name(frame)
                && !defined.contains(&name)
            {
                let saved = session.plans.get(name);
                let loaded = self.loaded.get(name);
                let new = frame[0] == b'P';
                let before = match saved {
                    // PostgreSQL replaces the unnamed statement without a Close.
                    Some(saved) if loaded != Some(saved) && !(new && name.is_empty()) => {
                        restored.push(name.to_vec());
                        saved.clone()
                    }
                    // Closed while the engine was not involved.
                    None if loaded.is_some() && new && !name.is_empty() => {
                        let mut close = vec![b'C'];
                        close.extend_from_slice(&(name.len() as u32 + 6).to_be_bytes());
                        close.push(b'S');
                        close.extend_from_slice(name);
                        close.push(0);
                        close
                    }
                    _ => Vec::new(),
                };
                if !before.is_empty() {
                    wire.extend_from_slice(&request[copied..offset]);
                    wire.extend_from_slice(&before);
                    copied = offset;
                    changes.push(Change::Injected);
                }
                defined.push(name);
            }
            match (frame[0], statement_name(frame)) {
                (b'P', Some(name)) => changes.push(Change::Parse(name, frame)),
                (b'C', Some(name)) => changes.push(Change::Close(name)),
                (b'C', None) => changes.push(Change::ClosePortal),
                _ => {}
            }
            offset += frame.len();
        }
        self.pg.set_cancel(Some(cancel.clone()));
        let mut response = if wire.is_empty() {
            self.pg.exec_protocol_raw(request)?
        } else {
            wire.extend_from_slice(&request[copied..]);
            self.pg.exec_protocol_raw(&wire)?
        };
        self.pending = !response.ends_with(IDLE);
        for name in restored {
            if let Some(saved) = session.plans.get(&name) {
                self.loaded.insert(name, saved.clone());
            }
        }
        if simple {
            session.plans.remove(b"".as_slice());
            self.loaded.remove(b"".as_slice());
        }
        self.track_statements(&mut response, changes, session);
        if let Some(name) = deallocate
            && !has_error(&response)
        {
            session.plans.remove(&name);
            self.loaded.remove(&name);
        }
        // PGlite emits a synthetic ReadyForQuery even for Flush.
        if self.extended
            && response.len() >= 6
            && response[..response.len() - 1].ends_with(b"Z\0\0\0\x05")
        {
            response.truncate(response.len() - 6);
        }
        Ok(response)
    }

    /// Match replies to the statements they created or closed and drop the
    /// replies to injected frames.
    fn track_statements(
        &mut self,
        response: &mut Vec<u8>,
        changes: Vec<Change<'_>>,
        session: &mut Session,
    ) {
        let mut changes = changes.into_iter();
        let mut hidden = Vec::new();
        let mut cleared = false;
        let mut offset = 0;
        for (tag, body) in frames(response) {
            match tag {
                b'E' => break,
                b'1' | b'3' => match changes.next() {
                    Some(Change::Injected) => hidden.push(offset),
                    Some(Change::Parse(name, frame)) => {
                        session.plans.insert(name.to_vec(), frame.to_vec());
                        self.loaded.insert(name.to_vec(), frame.to_vec());
                    }
                    Some(Change::Close(name)) => {
                        session.plans.remove(name);
                        self.loaded.remove(name);
                    }
                    Some(Change::ClosePortal) | None => {}
                },
                b'C' if matches!(body, b"DEALLOCATE ALL\0" | b"DISCARD ALL\0") => cleared = true,
                _ => {}
            }
            offset += 5 + body.len();
        }
        if cleared {
            session.plans.clear();
            self.loaded.clear();
        }
        for at in hidden.into_iter().rev() {
            response.drain(at..at + 5);
        }
    }

    /// Record the settings this session changed, so they can be restored later.
    pub fn capture(&mut self, session: &mut Session) -> Result<()> {
        // Names were checked by `custom_settings`. Values travel as hex so any
        // client_encoding can be read back.
        let custom = session
            .custom
            .iter()
            .map(|name| format!("'{name}'"))
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "SELECT n, pg_catalog.encode(pg_catalog.convert_to(v,'UTF8'),'hex') FROM (
             SELECT name, setting, CASE name WHEN 'client_encoding' THEN 4 ELSE 0 END
             FROM pg_catalog.pg_settings WHERE source='session' AND name NOT IN ('role',
             'session_authorization','is_superuser','transaction_isolation',
             'transaction_read_only','transaction_deferrable')
             UNION ALL SELECT c, pg_catalog.current_setting(c,true), 1
             FROM pg_catalog.unnest(ARRAY[{custom}]::pg_catalog.text[]) c
             UNION ALL SELECT 'session_authorization', session_user::pg_catalog.text, 2
             WHERE session_user<>'postgres'
             UNION ALL SELECT 'role', pg_catalog.current_setting('role'), 3
             WHERE pg_catalog.current_setting('role')<>'none'
             ) s(n,v,o) WHERE v IS NOT NULL ORDER BY o"
        );
        let reply = self.simple(&sql)?;
        ensure!(
            !has_error(&reply),
            "cannot read session settings: {}",
            String::from_utf8_lossy(&reply)
        );
        session.restore.clear();
        let mut found = BTreeSet::new();
        for (_, body) in frames(&reply).filter(|(tag, _)| *tag == b'D') {
            let mut rest = &body[2..];
            let mut field = || -> Result<String> {
                let len = u32::from_be_bytes(rest[..4].try_into()?) as usize;
                let value = String::from_utf8(rest[4..4 + len].to_vec())?;
                rest = &rest[4 + len..];
                Ok(value)
            };
            let (name, hex) = (field()?, field()?);
            let value = (0..hex.len() / 2)
                .map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16))
                .collect::<std::result::Result<Vec<_>, _>>()?;
            session.set(&name, &String::from_utf8(value)?);
            found.insert(name);
        }
        session.custom.retain(|name| found.contains(name));
        session.dirty = false;
        Ok(())
    }

    /// Replace a failed engine with a fresh one at the last committed state.
    pub fn recover(&mut self, boot: impl FnOnce() -> Result<PGliteSession>) -> Result<()> {
        self.pg.release_storage();
        *self = Self::new(boot()?);
        Ok(())
    }
}
