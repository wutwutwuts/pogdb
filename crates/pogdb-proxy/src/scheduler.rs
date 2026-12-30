use crate::error_response;
use crate::session::{
    Backend, CancelToken, Plans, Queued, Session, has_error, has_sqlstate, split_frames,
    statement_name,
};
use crate::sql::{BatchClass, classify_batch};
use anyhow::{Result, ensure};
use pogdb_runtime::engine::PGliteSession;
use pogdb_vfs::MemVfs;
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    time::Duration,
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
pub type SnapshotBoot = Arc<dyn Fn(MemVfs) -> Result<PGliteSession> + Send + Sync>;

const MAX_SHADOW_DBS: usize = 4;
/// Free the read replica when nothing used it for this long.
const READER_IDLE: Duration = Duration::from_secs(30);
/// Close workspaces without clients after this long.
const PROJECT_IDLE: Duration = Duration::from_secs(300);

pub type WorkspaceBoot = Arc<dyn Fn(&std::path::Path, bool) -> Result<PGliteSession> + Send + Sync>;
static NEXT_CLIENT: AtomicUsize = AtomicUsize::new(1);

pub struct Gateway {
    // Canonical workspace, independent of connection aliases and branch selection.
    logical_name: String,
    workspace_root: Option<std::path::PathBuf>,
    catalog: Option<(std::path::PathBuf, WorkspaceBoot)>,
    opening: std::sync::Mutex<()>,
    projects: std::sync::Mutex<HashMap<String, Arc<Gateway>>>,
    selected: std::sync::RwLock<Option<Arc<Gateway>>>,
    events: std::sync::Mutex<std::collections::VecDeque<serde_json::Value>>,
    entries: std::sync::Mutex<std::collections::BTreeMap<usize, Entry>>,
    started: std::time::Instant,
    backend: Arc<Mutex<Backend>>,
    reader: Arc<Mutex<Option<(u64, Backend)>>>,
    reader_used: Arc<std::sync::Mutex<std::time::Instant>>,
    /// Last committed state and its WAL position while a transaction is open.
    committed_vfs: Arc<std::sync::Mutex<Option<(u64, Arc<MemVfs>)>>>,
    /// Clients waiting for the backend.
    queued: AtomicUsize,
    /// When the last client left.
    idle_since: std::sync::Mutex<std::time::Instant>,
    last_success_ms: Arc<AtomicU64>,

    shadow_boot: Option<ShadowBoot>,
    recover_boot: Option<ShadowBoot>,
    snapshot_boot: Option<SnapshotBoot>,
    shadows: std::sync::Mutex<HashMap<String, Arc<Gateway>>>,
}

#[derive(Debug, Clone)]
enum VirtualTx {
    None,
    Open {
        begin_sql: String,
        local_settings: Vec<String>,
    },
    Failed,
}

impl Gateway {
    pub fn new(pg: PGliteSession) -> Self {
        Self {
            backend: Arc::new(Mutex::new(Backend::new(pg))),
            reader: Default::default(),
            reader_used: Arc::new(std::sync::Mutex::new(std::time::Instant::now())),
            committed_vfs: Default::default(),
            queued: Default::default(),
            idle_since: std::sync::Mutex::new(std::time::Instant::now()),
            last_success_ms: Arc::new(AtomicU64::new(0)),
            events: Default::default(),
            logical_name: "default".into(),
            workspace_root: None,
            catalog: None,
            opening: Default::default(),
            projects: Default::default(),
            selected: Default::default(),
            entries: Default::default(),
            started: std::time::Instant::now(),
            shadow_boot: None,
            recover_boot: None,
            snapshot_boot: None,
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

    pub fn with_snapshot_boot(mut self, boot: SnapshotBoot) -> Self {
        self.snapshot_boot = Some(boot);
        self
    }

    pub fn has_shadow_boot(&self) -> bool {
        self.shadow_boot.is_some()
    }

    pub fn with_catalog(mut self, root: std::path::PathBuf, boot: WorkspaceBoot) -> Self {
        self.workspace_root = Some(root.clone());
        self.catalog = Some((root, boot));
        self
    }

    pub fn active(self: &Arc<Self>) -> Arc<Self> {
        self.selected
            .read()
            .unwrap()
            .clone()
            .unwrap_or_else(|| self.clone())
    }

    pub fn select(self: &Arc<Self>, target: Arc<Self>) {
        *self.selected.write().unwrap() = (!Arc::ptr_eq(self, &target)).then_some(target);
    }

    // Only called on blocking workers. Serialize first opens so a cluster
    // never has two independent writers, even on simultaneous pool startup.
    pub fn project(self: &Arc<Self>, db: &str) -> Result<Option<Arc<Self>>> {
        let (name, branch) = db.split_once('~').unwrap_or((db, "main"));
        if matches!(name, "" | "postgres" | "default") && branch == "main" {
            return Ok(Some(self.clone()));
        }
        let Some((root, boot)) = &self.catalog else {
            return Ok(None);
        };
        if pogdb_workspace::validate_label(name).is_err()
            || pogdb_workspace::validate_label(branch).is_err()
        {
            return Ok(None);
        }
        let mut path = root.join(name);
        let mut key = name.to_owned();
        if branch != "main" {
            path = path.join("branches").join(branch);
            key = db.to_owned();
        }
        let cached = || self.projects.lock().unwrap().get(&key).cloned();
        if let Some(gw) = cached() {
            return Ok(Some(gw));
        }
        let _opening = self.opening.lock().unwrap();
        if let Some(gw) = cached() {
            return Ok(Some(gw));
        }
        if !path.join("cluster.zst").is_file() {
            return Ok(None);
        }
        let mut gw = Gateway::new(boot(&path, false)?);
        gw.logical_name = name.to_owned();
        gw.workspace_root = Some(root.clone());
        gw.snapshot_boot = self.snapshot_boot.clone();
        let reopen = boot.clone();
        gw.recover_boot = Some(Arc::new(move || reopen(&path, false)));
        let gw = Arc::new(gw);
        let mut projects = self.projects.lock().unwrap();
        // Reclaim idle engines when another project is opened. Live clients
        // and the selected Studio workspace hold their own Arc references.
        projects.retain(|_, project| Arc::strong_count(project) > 1);
        projects.insert(key, gw.clone());
        Ok(Some(gw))
    }

    pub fn reserve_project(&self, name: &str, path: &std::path::Path) -> Result<()> {
        let shadows = self.shadows.lock().unwrap();
        ensure!(
            !shadows.contains_key(name),
            "Temporary database already exists"
        );
        std::fs::create_dir(path)?;
        Ok(())
    }

    pub fn remove_project(&self, name: &str, remove: impl FnOnce() -> Result<()>) -> Result<()> {
        let _opening = self.opening.lock().unwrap();
        let mut projects = self.projects.lock().unwrap();
        let belongs = |key: &str| key.split('~').next() == Some(name);
        ensure!(
            projects
                .iter()
                .all(|(key, gw)| !belongs(key) || Arc::strong_count(gw) == 1),
            "Disconnect workspace clients before removing it"
        );
        projects.retain(|key, _| !belongs(key));
        remove()
    }

    pub async fn resolve_database(self: &Arc<Self>, db: String) -> Result<Option<Arc<Self>>> {
        if let Some(gw) = self.shadows.lock().unwrap().get(&db).cloned() {
            return Ok(Some(gw));
        }
        let root = self.clone();
        tokio::task::spawn_blocking(move || root.project(&db)).await?
    }

    pub async fn create_shadow_db(
        &self,
        name: &str,
    ) -> std::result::Result<(), (&'static str, String)> {
        if matches!(name, "default" | "postgres")
            || self.catalog.as_ref().is_some_and(|(root, _)| {
                pogdb_workspace::validate_label(name).is_ok() && root.join(name).exists()
            })
            || name.contains('~')
        {
            return Err(("42P04", "Database name reserved by workspace".into()));
        }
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
        if map.contains_key(name)
            || self.catalog.as_ref().is_some_and(|(root, _)| {
                pogdb_workspace::validate_label(name).is_ok() && root.join(name).exists()
            })
        {
            return Err(("42P04", format!("database \"{name}\" already exists")));
        }
        let mut shadow_gw = Gateway::new(session);
        shadow_gw.logical_name = name.to_owned();
        if let Some(sb) = &self.snapshot_boot {
            shadow_gw = shadow_gw.with_snapshot_boot(sb.clone());
        }
        map.insert(name.to_owned(), Arc::new(shadow_gw));
        self.log(&format!("Created shadow DB `{name}`"), 0);
        Ok(())
    }

    pub fn drop_shadow_db(
        &self,
        name: &str,
        if_exists: bool,
    ) -> std::result::Result<(), (&'static str, String)> {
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
        events.push_front(serde_json::json!({
            "time": std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis(),
            "event": event,
            "client": id
        }));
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
        let mut reader = self
            .reader
            .try_lock()
            .map_err(|_| anyhow::anyhow!("Database busy"))?;
        if restore {
            backend.pg.replace_data(next)?;
        } else {
            backend.pg = next;
        }
        backend.reset();
        *reader = None;
        *self.committed_vfs.lock().unwrap() = None;
        Ok(())
    }

    /// Close workspaces that stay without clients, to give their memory back.
    pub fn trim(self: &Arc<Self>) {
        let root = Arc::downgrade(self);
        tokio::spawn(async move {
            tokio::time::sleep(PROJECT_IDLE + Duration::from_secs(1)).await;
            if let Some(root) = root.upgrade() {
                root.projects.lock().unwrap().retain(|_, project| {
                    Arc::strong_count(project) > 1
                        || project.idle_since.lock().unwrap().elapsed() < PROJECT_IDLE
                });
            }
        });
    }

    pub fn activity(&self) -> serde_json::Value {
        let mut result = self.local_activity();
        {
            let projects = self.projects.lock().unwrap();
            for gw in projects.values() {
                let mut data = gw.local_activity();
                if data["last_success_ms"].as_u64() > result["last_success_ms"].as_u64() {
                    result["last_success_ms"] = data["last_success_ms"].take();
                }
                result["clients"]
                    .as_array_mut()
                    .unwrap()
                    .append(data["clients"].as_array_mut().unwrap());
            }
        }
        result
    }

    pub fn local_activity(&self) -> serde_json::Value {
        let entries = self.entries.lock().unwrap();
        let rows: Vec<_> = entries
            .iter()
            .map(|(id, e)| {
                serde_json::json!({
                    "id": id,
                    "database":self.logical_name, "app": e.app,
                    "address": e.address,
                    "state": e.state,
                    "seconds": e.since.elapsed().as_secs(),
                    "queries": e.queries
                })
            })
            .collect();
        let last_ok = self.last_success_ms.load(Ordering::Relaxed);
        serde_json::json!({
            "seconds": self.started.elapsed().as_secs(),
            "last_success_ms": last_ok,
            "clients": rows
        })
    }

    pub fn connect(self: &Arc<Self>, address: String, app: String) -> Client {
        let id = NEXT_CLIENT.fetch_add(1, Ordering::Relaxed);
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
        let random = std::hash::RandomState::new();
        let secret = std::hash::BuildHasher::hash_one(&random, id) as u32;
        Client {
            user: "postgres".into(),
            shared: false,
            gateway: self.clone(),
            id,
            lease: None,
            virtual_tx: VirtualTx::None,
            session_lock_timeout: None,
            tx_lock_timeout: None,
            session: Session::default(),
            cancel: CancelToken::register(id as u32, secret),
            secret,
            closed: false,
        }
    }
}

pub struct Client {
    user: String,
    shared: bool,
    gateway: Arc<Gateway>,
    pub id: usize,
    lease: Option<OwnedMutexGuard<Backend>>,
    virtual_tx: VirtualTx,
    session_lock_timeout: Option<u64>,
    tx_lock_timeout: Option<Option<u64>>,
    session: Session,
    cancel: Arc<CancelToken>,
    /// Key a CancelRequest must present together with `id`.
    pub secret: u32,
    /// The engine restarted and lost this session. Close the connection.
    pub closed: bool,
}

impl Drop for Client {
    fn drop(&mut self) {
        CancelToken::unregister(self.id as u32);
        self.gateway.entries.lock().unwrap().remove(&self.id);
        *self.gateway.idle_since.lock().unwrap() = std::time::Instant::now();
        self.gateway.log("Disconnected", self.id);
        self.lease = None;
    }
}

impl Client {
    pub fn set_identity(&mut self, user: &str) {
        if !user.is_empty() {
            self.user = user.to_owned();
        }
    }

    pub fn restrict_to_shared(&mut self) {
        self.shared = true;
    }

    /// Apply a setting from the startup packet, like PostgreSQL does.
    pub fn set_startup(&mut self, name: &str, value: &str) {
        self.session.set(name, value);
        if name.eq_ignore_ascii_case("lock_timeout") {
            self.session_lock_timeout =
                crate::sql::parse_pg_duration_ms(value).filter(|ms| *ms > 0);
        }
    }

    pub fn plans(&self) -> &Plans {
        &self.session.plans
    }

    /// Whether another client is waiting for the backend.
    pub fn contended(&self) -> bool {
        self.gateway.queued.load(Ordering::SeqCst) > 0
    }

    /// True only when this client holds the exclusive Primary write lease.
    /// Clients in `VirtualTx::Open` hold zero backend locks and never block peers.
    pub fn holds_lease(&self) -> bool {
        self.lease.is_some()
    }

    fn effective_lock_timeout(&self) -> Option<u64> {
        self.tx_lock_timeout.unwrap_or(self.session_lock_timeout)
    }

    fn state(&self, state: &'static str) {
        if let Some(entry) = self.gateway.entries.lock().unwrap().get_mut(&self.id) {
            entry.state = state;
            if state == "Running" {
                entry.queries += 1;
            }
        }
    }

    fn fail(&mut self, code: &str, msg: &str) -> Vec<u8> {
        self.gateway.log("SQL error", self.id);
        let rfq = match self.virtual_tx {
            VirtualTx::Open { .. } | VirtualTx::Failed => {
                self.virtual_tx = VirtualTx::Failed;
                self.state("Failed transaction");
                b'E'
            }
            VirtualTx::None => {
                self.state("Idle");
                b'I'
            }
        };
        error_response("ERROR", code, msg, Some(rfq))
    }

    /// Wait for the backend. A cancel or `limit` ends the wait with an SQL error.
    async fn lock_primary(
        &self,
        limit: Option<u64>,
    ) -> std::result::Result<OwnedMutexGuard<Backend>, (&'static str, &'static str)> {
        if let Ok(guard) = self.gateway.backend.clone().try_lock_owned() {
            return Ok(guard);
        }
        self.state("Queued");
        let _queued = Queued::new(&self.gateway.queued);
        let wake = self.cancel.wake.notified();
        tokio::pin!(wake);
        wake.as_mut().enable();
        let cancelled = ("57014", "canceling statement due to user request");
        if self.cancel.flag.load(Ordering::SeqCst) {
            return Err(cancelled);
        }
        tokio::select! {
            guard = self.gateway.backend.clone().lock_owned() => Ok(guard),
            _ = wake => Err(cancelled),
            _ = tokio::time::sleep(Duration::from_millis(limit.unwrap_or(0))), if limit.is_some() => {
                Err(("55P03", "canceling statement due to lock timeout"))
            }
        }
    }

    pub async fn execute(&mut self, request: Vec<u8>) -> Result<Vec<u8>> {
        self.cancel.flag.store(false, Ordering::SeqCst);
        self.cancel.active.store(true, Ordering::SeqCst);
        let result = self.dispatch(request).await;
        self.cancel.active.store(false, Ordering::SeqCst);
        result
    }

    async fn dispatch(&mut self, request: Vec<u8>) -> Result<Vec<u8>> {
        let root = if self.shared {
            None
        } else {
            self.gateway.workspace_root.as_deref()
        };
        let request =
            crate::sql::logical::rewrite(request, &self.gateway.logical_name, &self.user, root);
        // 1. If this client ALREADY holds the Primary lease (active physical tx or
        //    unfinished Flush extended pipeline), go straight to Primary.
        if let Some(lease) = self.lease.take() {
            let class = classify_batch(&request, &self.session.plans);
            let lt_update = match class {
                BatchClass::SetLocal { lock_timeout, .. } => {
                    lock_timeout.map(LocalOrSession::Local)
                }
                BatchClass::WriteOrLock {
                    lock_timeout,
                    session,
                    ..
                } => {
                    self.note_settings(session, &request);
                    lock_timeout.map(LocalOrSession::Session)
                }
                _ => None,
            };
            return self
                .execute_on_primary(lease, request, None, false, lt_update)
                .await;
        }

        let class = classify_batch(&request, &self.session.plans);

        // 2. Handle failed virtual transaction state (`25P02`) without touching WASM.
        if matches!(self.virtual_tx, VirtualTx::Failed) {
            return match class {
                BatchClass::Rollback { .. } | BatchClass::Commit { .. } => {
                    self.state("Running");
                    let out = synthesize_utility_response(
                        &request,
                        &mut self.session.plans,
                        "ROLLBACK",
                        b'I',
                    )?;
                    self.virtual_tx = VirtualTx::None;
                    self.tx_lock_timeout = None;
                    self.gateway.log("Batch completed", self.id);
                    self.state("Idle");
                    Ok(out)
                }
                _ => {
                    self.state("Running");
                    self.gateway.log("SQL error", self.id);
                    self.state("Failed transaction");
                    Ok(error_response(
                        "ERROR",
                        "25P02",
                        "current transaction is aborted, commands ignored until end of transaction block",
                        Some(b'E'),
                    ))
                }
            };
        }

        // 3. Handle virtual transaction lifecycle (`BEGIN`, `COMMIT`, `ROLLBACK`, `SET LOCAL lock_timeout`).
        match &class {
            BatchClass::Begin { sql, .. } if matches!(self.virtual_tx, VirtualTx::None) => {
                let default_mode = !self
                    .session
                    .restore
                    .iter()
                    .any(|sql| sql.contains("default_transaction_"));
                if default_mode && is_safe_virtual_begin(sql) {
                    self.state("Running");
                    let out = synthesize_utility_response(
                        &request,
                        &mut self.session.plans,
                        "BEGIN",
                        b'T',
                    )?;
                    self.virtual_tx = VirtualTx::Open {
                        begin_sql: sql.clone(),
                        local_settings: Vec::new(),
                    };
                    self.tx_lock_timeout = None;
                    self.gateway.log("Batch completed", self.id);
                    self.state("In transaction");
                    return Ok(out);
                }
            }
            BatchClass::Commit { .. } if matches!(self.virtual_tx, VirtualTx::Open { .. }) => {
                self.state("Running");
                let out =
                    synthesize_utility_response(&request, &mut self.session.plans, "COMMIT", b'I')?;
                self.virtual_tx = VirtualTx::None;
                self.tx_lock_timeout = None;
                self.gateway.log("Batch completed", self.id);
                self.state("Idle");
                return Ok(out);
            }
            BatchClass::Rollback { .. } if matches!(self.virtual_tx, VirtualTx::Open { .. }) => {
                self.state("Running");
                let out = synthesize_utility_response(
                    &request,
                    &mut self.session.plans,
                    "ROLLBACK",
                    b'I',
                )?;
                self.virtual_tx = VirtualTx::None;
                self.tx_lock_timeout = None;
                self.gateway.log("Batch completed", self.id);
                self.state("Idle");
                return Ok(out);
            }
            BatchClass::SetLocal {
                sql,
                lock_timeout: Some(lt),
                ..
            } if matches!(self.virtual_tx, VirtualTx::Open { .. }) => {
                self.state("Running");
                let out =
                    synthesize_utility_response(&request, &mut self.session.plans, "SET", b'T')?;
                self.tx_lock_timeout = Some(*lt);
                if let VirtualTx::Open { local_settings, .. } = &mut self.virtual_tx {
                    local_settings.push(sql.clone());
                }
                self.gateway.log("Batch completed", self.id);
                self.state("In transaction");
                return Ok(out);
            }
            _ => {}
        }

        // 4. Non-blocking READ COMMITTED path for pure read queries. Reads that
        //    depend on the transaction itself (`now()`, cursors) need a real one.
        let in_virtual_tx = matches!(self.virtual_tx, VirtualTx::Open { .. });
        if let BatchClass::ReadOnly { needs_tx } = class
            && !(needs_tx && in_virtual_tx)
        {
            let mut guard = self.gateway.backend.clone().try_lock_owned().ok();
            if guard.is_none() {
                if let Some(response) = self.try_execute_on_snapshot(&request).await? {
                    return Ok(response);
                }
                // Busy with a single statement. Wait instead of booting a replica.
                if self.gateway.committed_vfs.lock().unwrap().is_none() {
                    guard = match self.lock_primary(None).await {
                        Ok(guard) => Some(guard),
                        Err((code, msg)) => return Ok(self.fail(code, msg)),
                    };
                }
            }
            if let Some(guard) = guard
                && let Some(response) = self.execute_read_on_primary(guard, &request).await?
            {
                return Ok(response);
            }
        }

        // 5. Write or Locking path: acquire Primary write lease (with NOWAIT / lock_timeout).
        let (nowait, starts_tx, lt_update) = match class {
            BatchClass::WriteOrLock {
                nowait,
                starts_tx,
                lock_timeout,
                session,
            } => {
                self.note_settings(session, &request);
                (nowait, starts_tx, lock_timeout.map(LocalOrSession::Session))
            }
            BatchClass::SetLocal { lock_timeout, .. } => {
                (false, false, lock_timeout.map(LocalOrSession::Local))
            }
            BatchClass::Begin { .. } => (false, true, None),
            _ => (false, false, None),
        };

        let primary_guard = match self.gateway.backend.clone().try_lock_owned() {
            Ok(guard) => guard,
            Err(_) => {
                let primary_has_open_tx = self.gateway.committed_vfs.lock().unwrap().is_some();
                if nowait && primary_has_open_tx {
                    self.state("Running");
                    return Ok(self.fail("55P03", "could not obtain lock on row in relation"));
                }
                let limit = self
                    .effective_lock_timeout()
                    .filter(|_| primary_has_open_tx);
                match self.lock_primary(limit).await {
                    Ok(guard) => guard,
                    Err((code, msg)) => return Ok(self.fail(code, msg)),
                }
            }
        };

        let promote = match std::mem::replace(&mut self.virtual_tx, VirtualTx::None) {
            VirtualTx::Open {
                begin_sql,
                local_settings,
            } => Some((begin_sql, local_settings)),
            other => {
                self.virtual_tx = other;
                None
            }
        };

        self.execute_on_primary(primary_guard, request, promote, starts_tx, lt_update)
            .await
    }

    /// Remember that settings must be captured before another client runs.
    fn note_settings(&mut self, changed: bool, request: &[u8]) {
        if changed {
            let session = &mut self.session;
            session.dirty = true;
            crate::sql::custom_settings(request, &session.plans, &mut session.custom);
        }
    }

    /// Returns `None` when a read inside a virtual transaction turned out to
    /// write, so the caller must run it in a real transaction.
    async fn execute_read_on_primary(
        &mut self,
        mut backend: OwnedMutexGuard<Backend>,
        request: &[u8],
    ) -> Result<Option<Vec<u8>>> {
        self.state("Running");
        let id = self.id;
        let mut session = std::mem::take(&mut self.session);
        let request = request.to_vec();
        let recover_boot = self.gateway.recover_boot.clone();
        let committed_vfs = self.gateway.committed_vfs.clone();
        let cancel = self.cancel.flag.clone();
        let in_tx = matches!(self.virtual_tx, VirtualTx::Open { .. });

        let (session, result) = tokio::task::spawn_blocking(move || -> Result<_> {
            let mut run = || -> Result<Vec<u8>> {
                backend.prepare_for_client(id, &session, false)?;
                *committed_vfs.lock().unwrap() = None;
                if in_tx {
                    // A hidden write must not survive a later ROLLBACK.
                    backend.run("BEGIN READ ONLY", b'T')?;
                }
                let response = backend.run_batch(&request, &mut session, &cancel)?;
                if backend.pending {
                    backend.run("ROLLBACK", b'I')?;
                }
                Ok(response)
            };
            let result = match (run(), recover_boot) {
                (Err(error), Some(boot)) => {
                    eprintln!("pogdb: engine error, restarting: {error:#}");
                    backend.recover(|| boot())?;
                    None
                }
                (result, _) => Some(result?),
            };
            Ok((session, result))
        })
        .await??;

        self.session = session;
        let Some(mut response) = result else {
            return Ok(Some(self.close_after_restart()));
        };
        if in_tx && has_sqlstate(&response, b"25006") {
            return Ok(None);
        }
        self.finish_read_response(&mut response);
        Ok(Some(response))
    }

    fn close_after_restart(&mut self) -> Vec<u8> {
        self.closed = true;
        self.virtual_tx = VirtualTx::None;
        self.state("Idle");
        self.gateway.log("Engine restarted", self.id);
        error_response(
            "FATAL",
            "57P01",
            "The database engine stopped on this statement and restarted at the last commit. Connect again.",
            None,
        )
    }

    async fn try_execute_on_snapshot(&mut self, request: &[u8]) -> Result<Option<Vec<u8>>> {
        let Some(snapshot_boot) = self.gateway.snapshot_boot.clone() else {
            return Ok(None);
        };
        let mut reader = self.gateway.reader.clone().lock_owned().await;
        let Some((position, vfs)) = self.gateway.committed_vfs.lock().unwrap().clone() else {
            return Ok(None);
        };

        self.state("Running");
        let id = self.id;
        let before = std::mem::take(&mut self.session);
        let mut session = before.clone();
        let request = request.to_vec();
        let cancel = self.cancel.flag.clone();
        let slot = self.gateway.reader.clone();
        let used = self.gateway.reader_used.clone();

        let result = tokio::task::spawn_blocking(move || -> Result<_> {
            if reader
                .as_ref()
                .is_none_or(|(at, backend)| *at != position || backend.extended)
            {
                // Free the old replica before booting the next one.
                *reader = None;
                *reader = Some((position, Backend::new(snapshot_boot(vfs.snapshot_clean())?)));
                retire_reader(slot, used.clone());
            }
            *used.lock().unwrap() = std::time::Instant::now();
            let (_, backend) = reader.as_mut().unwrap();
            let mut run = || -> Result<Vec<u8>> {
                backend.prepare_for_client(id, &session, true)?;
                let response = backend.run_batch(&request, &mut session, &cancel)?;
                if backend.pending {
                    backend.run("ROLLBACK", b'I')?;
                }
                Ok(response)
            };
            match run() {
                // Run it on the primary if a function attempted a write.
                Ok(response) if has_sqlstate(&response, b"25006") => Ok(None),
                Ok(response) => Ok(Some((session, response))),
                Err(_) => {
                    *reader = None;
                    Ok(None)
                }
            }
        })
        .await??;

        match result {
            Some((session, mut response)) => {
                self.session = session;
                self.finish_read_response(&mut response);
                Ok(Some(response))
            }
            None => {
                self.session = before;
                Ok(None)
            }
        }
    }

    fn finish_read_response(&mut self, response: &mut Vec<u8>) {
        let had_error = has_error(response);
        self.gateway.log(
            if had_error {
                "SQL error"
            } else {
                "Batch completed"
            },
            self.id,
        );
        match self.virtual_tx {
            VirtualTx::Open { .. } => {
                if had_error {
                    self.virtual_tx = VirtualTx::Failed;
                    rewrite_rfq(response, b'E');
                    self.state("Failed transaction");
                } else {
                    rewrite_rfq(response, b'T');
                    self.state("In transaction");
                }
            }
            VirtualTx::Failed => {
                rewrite_rfq(response, b'E');
                self.state("Failed transaction");
            }
            VirtualTx::None => {
                self.state("Idle");
            }
        }
    }

    async fn execute_on_primary(
        &mut self,
        mut backend: OwnedMutexGuard<Backend>,
        request: Vec<u8>,
        promote: Option<(String, Vec<String>)>,
        starts_tx: bool,
        lt_update: Option<LocalOrSession>,
    ) -> Result<Vec<u8>> {
        self.state("Running");
        let id = self.id;
        let mut session = std::mem::take(&mut self.session);
        let recover_boot = self.gateway.recover_boot.clone();
        let can_snapshot = self.gateway.snapshot_boot.is_some();
        let committed_vfs = self.gateway.committed_vfs.clone();
        let cancel = self.cancel.flag.clone();

        let (backend, session, result) = tokio::task::spawn_blocking(move || -> Result<_> {
            let mut run = || -> Result<Vec<u8>> {
                backend.prepare_for_client(id, &session, false)?;

                // Capture a clean committed VFS snapshot right before Primary enters
                // an open transaction so concurrent readers never block behind this writer.
                if !backend.pending {
                    *committed_vfs.lock().unwrap() = None;
                    if can_snapshot && (promote.is_some() || starts_tx) {
                        let snap = backend.pg.snapshot_committed_vfs()?;
                        let position = backend.pg.wal_position();
                        *committed_vfs.lock().unwrap() = Some((position, Arc::new(snap)));
                    }
                }

                if let Some((begin_sql, local_settings)) = &promote {
                    backend.run(begin_sql, b'T')?;
                    for local_sql in local_settings {
                        backend.run(local_sql, b'T')?;
                    }
                }

                let response = backend.run_batch(&request, &mut session, &cancel)?;
                if !backend.pending && !backend.extended {
                    *committed_vfs.lock().unwrap() = None;
                    if session.dirty {
                        backend.capture(&mut session)?;
                    }
                }
                Ok(response)
            };
            let result = match (run(), recover_boot) {
                (Err(error), Some(boot)) => {
                    eprintln!("pogdb: engine error, restarting: {error:#}");
                    *committed_vfs.lock().unwrap() = None;
                    backend.recover(|| boot())?;
                    None
                }
                (result, _) => Some(result?),
            };
            Ok((backend, session, result))
        })
        .await??;

        self.session = session;
        let Some(response) = result else {
            return Ok(self.close_after_restart());
        };
        let had_error = has_error(&response);
        if !had_error {
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            self.gateway
                .last_success_ms
                .store(now_ms, Ordering::Relaxed);
            match lt_update {
                Some(LocalOrSession::Local(lt)) => self.tx_lock_timeout = Some(lt),
                Some(LocalOrSession::Session(lt)) => self.session_lock_timeout = lt,
                None => {}
            }
        }
        self.gateway.log(
            if response.first() == Some(&b'E') || had_error {
                "SQL error"
            } else {
                "Batch completed"
            },
            id,
        );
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
            self.tx_lock_timeout = None;
            self.lease = None;
        }
        Ok(response)
    }
}

#[derive(Debug, Clone, Copy)]
enum LocalOrSession {
    Local(Option<u64>),
    Session(Option<u64>),
}

/// Drop the read replica once it has been idle for a while.
fn retire_reader(
    slot: Arc<Mutex<Option<(u64, Backend)>>>,
    used: Arc<std::sync::Mutex<std::time::Instant>>,
) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(READER_IDLE).await;
            let mut reader = slot.lock().await;
            if reader.is_none() {
                break;
            }
            if used.lock().unwrap().elapsed() >= READER_IDLE {
                *reader = None;
                break;
            }
        }
    });
}

/// Only plain READ COMMITTED can be delayed. Other modes promise a stable
/// snapshot or special checks from the first statement on.
fn is_safe_virtual_begin(sql: &str) -> bool {
    let words: Vec<String> = sql
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|w| !w.is_empty())
        .map(str::to_ascii_uppercase)
        .collect();
    matches!(words.first().map(String::as_str), Some("BEGIN" | "START"))
        && words[1..].iter().all(|w| {
            matches!(
                w.as_str(),
                "WORK"
                    | "TRANSACTION"
                    | "ISOLATION"
                    | "LEVEL"
                    | "READ"
                    | "COMMITTED"
                    | "UNCOMMITTED"
                    | "WRITE"
            )
        })
}

fn synthesize_utility_response(
    request: &[u8],
    plans: &mut Plans,
    cmd_tag: &str,
    rfq_status: u8,
) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(64);
    for frame in split_frames(request)? {
        match frame[0] {
            b'Q' => {
                push_command_complete(&mut out, cmd_tag);
                push_rfq(&mut out, rfq_status);
            }
            b'P' => {
                let name = statement_name(frame).unwrap_or_default();
                plans.insert(name.to_vec(), frame.to_vec());
                out.extend_from_slice(b"1\0\0\0\x04");
            }
            b'B' => {
                out.extend_from_slice(b"2\0\0\0\x04");
            }
            b'D' => {
                if frame.get(5) == Some(&b'S') {
                    out.extend_from_slice(b"t\0\0\0\x06\0\0");
                }
                out.extend_from_slice(b"n\0\0\0\x04");
            }
            b'E' => {
                push_command_complete(&mut out, cmd_tag);
            }
            b'C' => {
                if let Some(name) = statement_name(frame) {
                    plans.remove(name);
                }
                out.extend_from_slice(b"3\0\0\0\x04");
            }
            b'S' => {
                push_rfq(&mut out, rfq_status);
            }
            _ => anyhow::bail!("unexpected frame in utility batch"),
        }
    }
    Ok(out)
}

fn push_command_complete(out: &mut Vec<u8>, tag: &str) {
    let body_len = tag.len() + 1;
    out.push(b'C');
    out.extend_from_slice(&((4 + body_len) as u32).to_be_bytes());
    out.extend_from_slice(tag.as_bytes());
    out.push(0);
}

fn push_rfq(out: &mut Vec<u8>, status: u8) {
    out.extend_from_slice(b"Z\0\0\0\x05");
    out.push(status);
}

fn rewrite_rfq(response: &mut [u8], status: u8) {
    let len = response.len();
    if len >= 6 && &response[len - 6..len - 1] == b"Z\0\0\0\x05" {
        response[len - 1] = status;
    }
}
