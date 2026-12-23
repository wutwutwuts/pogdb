use anyhow::{Result, ensure};
use pogdb_runtime::engine::{PGliteSession, encode_simple_query, parse_backend_frames};
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};
use tokio::sync::{Mutex, OwnedMutexGuard};

struct Entry {
    address: String,
    app: String,
    state: &'static str,
    since: std::time::Instant,
    queries: usize,
}
pub type ShadowBoot = Arc<dyn Fn() -> Result<PGliteSession> + Send + Sync>;

const MAX_SHADOW_DBS: usize = 4;

pub struct Gateway {
    events: std::sync::Mutex<std::collections::VecDeque<serde_json::Value>>,
    entries: std::sync::Mutex<std::collections::BTreeMap<usize, Entry>>,
    started: std::time::Instant,
    backend: Arc<Mutex<Backend>>,
    next: AtomicUsize,
    shadow_boot: Option<ShadowBoot>,
    recover_boot: Option<ShadowBoot>,
    shadows: std::sync::Mutex<HashMap<String, Arc<Gateway>>>,
}
struct Backend {
    pg: PGliteSession,
    last: usize,
    pending: bool,
    extended: bool,
}
impl Gateway {
    pub fn new(pg: PGliteSession) -> Self {
        Self {
            backend: Arc::new(Mutex::new(Backend {
                pg,
                last: 0,
                pending: false,
                extended: false,
            })),
            events: Default::default(),
            next: AtomicUsize::new(1),
            entries: Default::default(),
            started: std::time::Instant::now(),
            shadow_boot: None,
            recover_boot: None,
            shadows: Default::default(),
        }
    }
    pub fn with_shadow_boot(mut self, boot: ShadowBoot) -> Self {
        self.shadow_boot = Some(boot);
        self
    }
    pub fn with_recover_boot(mut self, boot: ShadowBoot) -> Self {
        self.recover_boot = Some(boot);
        self
    }
    pub fn has_shadow_boot(&self) -> bool {
        self.shadow_boot.is_some()
    }
    pub fn resolve_database(self: &Arc<Self>, db: &str) -> Arc<Gateway> {
        self.shadows
            .lock()
            .unwrap()
            .get(db)
            .cloned()
            .unwrap_or_else(|| self.clone())
    }
    pub async fn create_shadow_db(&self, name: &str) -> std::result::Result<(), (&'static str, String)> {
        let Some(boot) = self.shadow_boot.clone() else {
            return Err((
                "0A000",
                "CREATE DATABASE is not supported in pogdb single-database mode".into(),
            ));
        };
        {
            let map = self.shadows.lock().unwrap();
            if map.contains_key(name) {
                return Err(("42P04", format!("database \"{name}\" already exists")));
            }
            if map.len() >= MAX_SHADOW_DBS {
                return Err((
                    "53300",
                    format!("too many temporary shadow databases (max {MAX_SHADOW_DBS})"),
                ));
            }
        }
        let session = tokio::task::spawn_blocking(move || boot())
            .await
            .map_err(|e| ("XX000", format!("shadow database task failed: {e}")))?
            .map_err(|e| ("XX000", format!("failed to boot shadow database: {e:#}")))?;
        let mut map = self.shadows.lock().unwrap();
        if map.contains_key(name) {
            return Err(("42P04", format!("database \"{name}\" already exists")));
        }
        map.insert(name.to_owned(), Arc::new(Gateway::new(session)));
        self.log(&format!("Created shadow DB `{name}`"), 0);
        Ok(())
    }
    pub fn drop_shadow_db(&self, name: &str, if_exists: bool) -> std::result::Result<(), (&'static str, String)> {
        let removed = self.shadows.lock().unwrap().remove(name).is_some();
        if removed {
            self.log(&format!("Dropped shadow DB `{name}`"), 0);
            Ok(())
        } else if if_exists {
            Ok(())
        } else {
            Err(("3D000", format!("database \"{name}\" does not exist")))
        }
    }
    pub fn log(&self, event: &str, id: usize) {
        let mut events = self.events.lock().unwrap();
        if events.len() >= 300 {
            events.pop_back();
        }
        events.push_front(serde_json::json!({"time":std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis(),"event":event,"client":id}));
    }
    pub fn logs(&self) -> serde_json::Value {
        serde_json::json!(*self.events.lock().unwrap())
    }
    pub fn switch(&self, next: PGliteSession, restore: bool) -> Result<()> {
        let entries = self.entries.lock().unwrap();
        ensure!(entries.is_empty(), "Disconnect all clients first");
        let mut backend = self
            .backend
            .try_lock()
            .map_err(|_| anyhow::anyhow!("Database busy"))?;
        if restore {
            backend.pg.replace_data(next)?
        } else {
            backend.pg = next;
        }
        backend.last = 0;
        backend.pending = false;
        backend.extended = false;
        Ok(())
    }
    pub fn activity(&self) -> serde_json::Value {
        let entries = self.entries.lock().unwrap();
        let rows:Vec<_>=entries.iter().map(|(id,e)|serde_json::json!({
            "id":id,"app":e.app,"address":e.address,"state":e.state,"seconds":e.since.elapsed().as_secs(),"queries":e.queries
        })).collect();
        serde_json::json!({"seconds":self.started.elapsed().as_secs(),"clients":rows})
    }
    pub fn connect(self: &Arc<Self>, address: String, app: String) -> Client {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        self.entries.lock().unwrap().insert(
            id,
            Entry {
                address,
                app,
                state: "Idle",
                since: std::time::Instant::now(),
                queries: 0,
            },
        );

        self.log("Connected", id);
        Client {
            gateway: self.clone(),
            id,
            lease: None,
            settings: None,
            plans: HashMap::new(),
        }
    }
}

pub struct Client {
    gateway: Arc<Gateway>,
    pub id: usize,
    lease: Option<OwnedMutexGuard<Backend>>,
    settings: Option<String>,
    plans: HashMap<Vec<u8>, Vec<u8>>,
}
impl Drop for Client {
    fn drop(&mut self) {
        self.gateway.entries.lock().unwrap().remove(&self.id);
        self.gateway.log("Disconnected", self.id);

        self.lease = None;
    }
}
const SYNC: &[u8] = b"S\0\0\0\x04";
const IDLE: &[u8] = b"Z\0\0\0\x05I";

impl Client {
    pub fn holds_lease(&self) -> bool {
        self.lease.is_some()
    }
    fn state(&self, state: &'static str) {
        if let Some(entry) = self.gateway.entries.lock().unwrap().get_mut(&self.id) {
            entry.state = state;
            if state == "Running" {
                entry.queries += 1;
            }
        }
    }
    pub async fn execute(&mut self, request: Vec<u8>) -> Result<Vec<u8>> {
        let mut backend = if let Some(lease) = self.lease.take() {
            lease
        } else {
            self.state("Queued");

            self.gateway.backend.clone().lock_owned().await
        };
        self.state("Running");
        let id = self.id;
        let mut settings = self.settings.take();
        let mut plans = std::mem::take(&mut self.plans);
        let recover_boot = self.gateway.recover_boot.clone();
        let res = tokio::task::spawn_blocking(move || -> Result<_> {
                // Cleanup runs under the same lease even after EOF, TLS cancellation
                // or a dropped spawn_blocking future. No successor sees stale state.
                let mut result = (|| -> Result<_> {
                    if backend.last != 0 && backend.last != id {
                        if backend.extended {
                            backend.pg.exec_protocol_raw(SYNC)?;
                            backend.extended = false;
                        }
                        if backend.pending {
                            backend.reset("ROLLBACK")?;
                            backend.pending = false;
                        }
                        backend.reset("DISCARD ALL")?;
                        if let Some(ref restore) = settings {
                            backend.reset(restore)?;
                        }
                        for packet in plans.values() {
                            let mut parse = packet.clone();
                            parse.extend_from_slice(SYNC);
                            let result = backend.pg.exec_protocol_raw(&parse)?;
                            ensure!(
                                result.starts_with(b"1") && result.ends_with(IDLE),
                                "cannot restore prepared statement"
                            );
                        }
                    }
                    backend.last = id;
                    let was_pending = backend.pending;
                    backend.pending = true;
                    let mut changes = Vec::new();
                    let mut rest = &request[..];
                    while !rest.is_empty() {
                        ensure!(rest.len() >= 5, "short frame");
                        let n = u32::from_be_bytes(rest[1..5].try_into()?) as usize;
                        ensure!(n >= 4 && n < rest.len(), "invalid frame");
                        let (frame, next) = rest.split_at(n + 1);
                        rest = next;
                        backend.extended = !matches!(frame[0], b'Q' | b'S' | b'c' | b'f' | b'd');
                        let name = match frame[0] {
                            b'P' => &frame[5..],
                            b'C' if frame.get(5) == Some(&b'S') => &frame[6..],
                            _ => continue,
                        };
                        let name = name.split(|c| *c == 0).next().unwrap_or_default();
                        changes.push((frame, name));
                    }
                    let mut response = backend.pg.exec_protocol_raw(&request)?;
                    backend.pending = !response.ends_with(IDLE);
                    if !changes.is_empty() {
                        let mut changes = changes.into_iter();
                        for (tag, _) in parse_backend_frames(&response) {
                            if tag == 'E' {
                                break;
                            }
                            if !matches!(tag, '1' | '3') {
                                continue;
                            }
                            if let Some((frame, name)) = changes.next() {
                                if name.is_empty() {
                                    continue;
                                }
                                if frame[0] == b'P' {
                                    plans.insert(name.to_vec(), frame.to_vec());
                                    ensure!(
                                        plans.len() <= 1024
                                            && plans.values().map(Vec::len).sum::<usize>()
                                                <= 16 * 1024 * 1024,
                                        "prepared statement limit"
                                    );
                                } else {
                                    plans.remove(name);
                                }
                            }
                        }
                    }
                    // PGlite emits a synthetic ReadyForQuery even for Flush.
                    if backend.extended
                        && response.len() >= 6
                        && &response[response.len() - 6..response.len() - 1] == b"Z\0\0\0\x05"
                    {
                        response.truncate(response.len() - 6);
                    }
                    if !backend.pending
                        && !backend.extended
                        && (was_pending
                            || [b"SET\0".as_slice(), b"RESET\0", b"DISCARD ALL\0"]
                                .iter()
                                .any(|tag| response.windows(tag.len()).any(|w| w == *tag)))
                    {
                        settings = backend.capture_settings()?;
                    }
                    Ok(response)
                })();
                if result.is_err()
                    && let Some(boot) = recover_boot
                {
                    // Release the old Storage file lock before reopening cluster.zst.
                    backend.pg.release_storage();
                    match boot() {
                        Ok(fresh) => {
                            backend.pg = fresh;
                            backend.last = 0;
                            backend.pending = false;
                            backend.extended = false;
                            let msg = format!(
                                "SFATAL\0C57P01\0M{}\0\0",
                                "connection terminated after backend error; backend restarted automatically"
                            );
                            let mut out = Vec::with_capacity(5 + msg.len());
                            out.push(b'E');
                            out.extend_from_slice(&((4 + msg.len()) as u32).to_be_bytes());
                            out.extend_from_slice(msg.as_bytes());
                            result = Ok(out);
                        }
                        Err(err) => {
                            eprintln!("Backend auto-recovery failed: {err:#}");
                        }
                    }
                }
                let response = result?;
                Ok((backend, plans, settings, response))
            })
            .await?;
        let (backend, plans, settings, response) = res?;
        self.settings = settings;
        self.gateway.log(
            if response.first() == Some(&b'E') {
                "SQL error"
            } else {
                "Batch completed"
            },
            id,
        );
        self.plans = plans;
        self.state(if backend.extended {
            "Extended query"
        } else if response.ends_with(b"Z\0\0\0\x05E") {
            "Failed transaction"
        } else if backend.pending {
            "In transaction"
        } else {
            "Idle"
        });
        if backend.pending || backend.extended {
            self.lease = Some(backend);
        } else {
            self.lease = None;
        }
        Ok(response)
    }
}
impl Backend {
    fn reset(&mut self, sql: &str) -> Result<()> {
        let out = self.pg.exec_protocol_raw(&encode_simple_query(sql))?;
        ensure!(
            out.ends_with(IDLE) && !parse_backend_frames(&out).iter().any(|(t, _)| *t == 'E'),
            "session cleanup failed"
        );
        Ok(())
    }
}

impl Backend {
    // Preserve common session settings without replaying client-supplied SQL.
    // Encode values before moving them across connection boundaries.
    fn capture_settings(&mut self) -> Result<Option<String>> {
        let sql = "SELECT name, pg_catalog.encode(pg_catalog.convert_to(setting,'UTF8'),'hex') FROM pg_catalog.pg_settings WHERE source='session' AND name IN ('search_path','TimeZone','application_name','DateStyle','statement_timeout','lock_timeout')";
        let reply = self.pg.exec_protocol_raw(&encode_simple_query(sql))?;
        let mut restore = String::new();
        for (tag, bytes) in parse_backend_frames(&reply) {
            ensure!(tag != 'E', "cannot read session settings");
            if tag != 'D' {
                continue;
            }
            let mut rest = &bytes[2..];
            let mut field = || -> Result<&str> {
                let len = u32::from_be_bytes(rest[..4].try_into()?) as usize;
                let value = std::str::from_utf8(&rest[4..4 + len])?;
                rest = &rest[4 + len..];
                Ok(value)
            };
            let name = field()?;
            let value = field()?;
            ensure!(
                name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                    && value.bytes().all(|c| c.is_ascii_hexdigit()),
                "invalid setting"
            );
            restore.push_str(&format!("SELECT pg_catalog.set_config('{name}',pg_catalog.convert_from(pg_catalog.decode('{value}','hex'),'UTF8'),false);"));
        }
        Ok((!restore.is_empty()).then_some(restore))
    }
}
