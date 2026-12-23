use crate::sql::{BatchClass, classify_batch};
use anyhow::{Result, ensure};
use pogdb_runtime::engine::{PGliteSession, encode_simple_query, parse_backend_frames};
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
const SYNC: &[u8] = b"S\0\0\0\x04";
const IDLE: &[u8] = b"Z\0\0\0\x05I";
const IN_TX: &[u8] = b"Z\0\0\0\x05T";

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
    committed_vfs: Arc<std::sync::Mutex<Option<(u64, Arc<MemVfs>)>>>,
    epoch: Arc<AtomicU64>,
    last_success_ms: Arc<AtomicU64>,

    shadow_boot: Option<ShadowBoot>,
    recover_boot: Option<ShadowBoot>,
    snapshot_boot: Option<SnapshotBoot>,
    shadows: std::sync::Mutex<HashMap<String, Arc<Gateway>>>,
}

struct Backend {
    pg: PGliteSession,
    last: usize,
    pending: bool,
    extended: bool,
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

enum SnapshotOutcome {
    Executed {
        plans: HashMap<Vec<u8>, Vec<u8>>,
        response: Vec<u8>,
    },
    FallbackToPrimary {
        plans: HashMap<Vec<u8>, Vec<u8>>,
    },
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
            reader: Arc::new(Mutex::new(None)),
            committed_vfs: Arc::new(std::sync::Mutex::new(None)),
            epoch: Arc::new(AtomicU64::new(1)),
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
        backend.last = 0;
        backend.pending = false;
        backend.extended = false;
        *reader = None;
        *self.committed_vfs.lock().unwrap() = None;
        self.epoch.fetch_add(1, Ordering::SeqCst);
        Ok(())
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
        Client {
            user: "postgres".into(),
            shared: false,
            gateway: self.clone(),
            id,
            lease: None,
            virtual_tx: VirtualTx::None,
            session_lock_timeout: None,
            tx_lock_timeout: None,
            settings: None,
            plans: HashMap::new(),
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

impl Client {
    pub fn set_identity(&mut self, user: &str) {
        if !user.is_empty() {
            self.user = user.to_owned();
        }
    }

    pub fn restrict_to_shared(&mut self) {
        self.shared = true;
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

    fn fail_lock_unavailable(&mut self, msg: &str) -> Vec<u8> {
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
        build_error_and_rfq("55P03", msg, rfq)
    }

    pub async fn execute(&mut self, request: Vec<u8>) -> Result<Vec<u8>> {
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
            let class = classify_batch(&request, &self.plans);
            let lt_update = match class {
                BatchClass::SetLocal { lock_timeout, .. } => {
                    lock_timeout.map(LocalOrSession::Local)
                }
                BatchClass::WriteOrLock { lock_timeout, .. } => {
                    lock_timeout.map(LocalOrSession::Session)
                }
                _ => None,
            };
            return self
                .execute_on_primary(lease, request, None, false, lt_update)
                .await;
        }

        let class = classify_batch(&request, &self.plans);

        // 2. Handle failed virtual transaction state (`25P02`) without touching WASM.
        if matches!(self.virtual_tx, VirtualTx::Failed) {
            return match class {
                BatchClass::Rollback { .. } | BatchClass::Commit { .. } => {
                    self.state("Running");
                    let out =
                        synthesize_utility_response(&request, &mut self.plans, "ROLLBACK", b'I')?;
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
                    Ok(build_error_and_rfq(
                        "25P02",
                        "current transaction is aborted, commands ignored until end of transaction block",
                        b'E',
                    ))
                }
            };
        }

        // 3. Handle virtual transaction lifecycle (`BEGIN`, `COMMIT`, `ROLLBACK`, `SET LOCAL lock_timeout`).
        match &class {
            BatchClass::Begin { sql, .. } if matches!(self.virtual_tx, VirtualTx::None) => {
                if is_safe_virtual_begin(sql) {
                    self.state("Running");
                    let out =
                        synthesize_utility_response(&request, &mut self.plans, "BEGIN", b'T')?;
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
                let out = synthesize_utility_response(&request, &mut self.plans, "COMMIT", b'I')?;
                self.virtual_tx = VirtualTx::None;
                self.tx_lock_timeout = None;
                self.gateway.log("Batch completed", self.id);
                self.state("Idle");
                return Ok(out);
            }
            BatchClass::Rollback { .. } if matches!(self.virtual_tx, VirtualTx::Open { .. }) => {
                self.state("Running");
                let out = synthesize_utility_response(&request, &mut self.plans, "ROLLBACK", b'I')?;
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
                let out = synthesize_utility_response(&request, &mut self.plans, "SET", b'T')?;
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

        // 4. Non-blocking READ COMMITTED path for pure read queries!
        if matches!(class, BatchClass::ReadOnly) {
            if let Ok(primary_guard) = self.gateway.backend.clone().try_lock_owned() {
                return self.execute_read_on_primary(primary_guard, request).await;
            }
            if self.gateway.snapshot_boot.is_some()
                && self.gateway.committed_vfs.lock().unwrap().is_some()
            {
                if let Some(resp) = self.try_execute_on_snapshot(&request).await? {
                    return Ok(resp);
                }
            }
            // Primary was only momentarily busy with an auto-commit statement (no open tx),
            // or the read hit `25006` (hidden write inside a function) and needs promotion.
            if self.gateway.committed_vfs.lock().unwrap().is_none()
                && matches!(self.virtual_tx, VirtualTx::None | VirtualTx::Open { .. })
            {
                self.state("Queued");
                let primary_guard = self.gateway.backend.clone().lock_owned().await;
                if !primary_guard.pending && !primary_guard.extended {
                    return self.execute_read_on_primary(primary_guard, request).await;
                }
                drop(primary_guard);
            }
        }

        // 5. Write or Locking path: acquire Primary write lease (with NOWAIT / lock_timeout).
        let (nowait, starts_tx, lt_update) = match class {
            BatchClass::WriteOrLock {
                nowait,
                starts_tx,
                lock_timeout,
            } => (nowait, starts_tx, lock_timeout.map(LocalOrSession::Session)),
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
                    return Ok(
                        self.fail_lock_unavailable("could not obtain lock on row in relation")
                    );
                }
                self.state("Queued");
                if let Some(ms) = self.effective_lock_timeout()
                    && primary_has_open_tx
                {
                    match tokio::time::timeout(
                        Duration::from_millis(ms),
                        self.gateway.backend.clone().lock_owned(),
                    )
                    .await
                    {
                        Ok(guard) => guard,
                        Err(_) => {
                            return Ok(self
                                .fail_lock_unavailable("canceling statement due to lock timeout"));
                        }
                    }
                } else {
                    self.gateway.backend.clone().lock_owned().await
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

    async fn execute_read_on_primary(
        &mut self,
        mut backend: OwnedMutexGuard<Backend>,
        request: Vec<u8>,
    ) -> Result<Vec<u8>> {
        self.state("Running");
        let id = self.id;
        let settings = self.settings.clone();
        let mut plans = std::mem::take(&mut self.plans);
        let recover_boot = self.gateway.recover_boot.clone();
        let committed_vfs = self.gateway.committed_vfs.clone();

        let (backend, plans, mut response) = tokio::task::spawn_blocking(move || -> Result<_> {
            let mut result = (|| -> Result<Vec<u8>> {
                backend.prepare_for_client(id, &settings, &plans, true)?;
                *committed_vfs.lock().unwrap() = None;
                let (resp, _was_pending) = backend.run_batch(&request, &mut plans)?;
                if backend.pending {
                    let _ = backend.reset("ROLLBACK");
                    backend.pending = false;
                }
                Ok(resp)
            })();
            if result.is_err()
                && let Some(boot) = recover_boot
            {
                result = backend.try_recover(&boot, &committed_vfs);
            }
            Ok((backend, plans, result?))
        })
        .await??;

        self.plans = plans;
        drop(backend);
        self.finish_read_response(&mut response);
        Ok(response)
    }

    async fn try_execute_on_snapshot(&mut self, request: &[u8]) -> Result<Option<Vec<u8>>> {
        let Some(snapshot_boot) = self.gateway.snapshot_boot.clone() else {
            return Ok(None);
        };
        let mut reader_guard = self.gateway.reader.clone().lock_owned().await;
        let Some((target_epoch, vfs_arc)) = self.gateway.committed_vfs.lock().unwrap().clone()
        else {
            return Ok(None);
        };

        self.state("Running");
        let id = self.id;
        let settings = self.settings.clone();
        let plans = std::mem::take(&mut self.plans);
        let req = request.to_vec();

        let (returned_slot, outcome) = tokio::task::spawn_blocking(move || -> Result<_> {
            let need_boot = match reader_guard.as_ref() {
                Some((ep, b)) => *ep != target_epoch || b.pending || b.extended,
                None => true,
            };
            if need_boot {
                let vfs = vfs_arc.snapshot_clean();
                let mut pg = snapshot_boot(vfs)?;
                let ro = pg.exec_protocol_raw(&encode_simple_query(
                    "SET SESSION CHARACTERISTICS AS TRANSACTION READ ONLY",
                ))?;
                ensure!(ro.ends_with(IDLE), "failed to configure read-only snapshot");
                *reader_guard = Some((
                    target_epoch,
                    Backend {
                        pg,
                        last: 0,
                        pending: false,
                        extended: false,
                    },
                ));
            }
            let (_, backend) = reader_guard.as_mut().unwrap();
            if backend
                .prepare_for_client(id, &settings, &plans, false)
                .is_err()
            {
                *reader_guard = None;
                return Ok((reader_guard, SnapshotOutcome::FallbackToPrimary { plans }));
            }
            // Enforce read-only at statement level too.
            let _ = backend.pg.exec_protocol_raw(&encode_simple_query(
                "SET default_transaction_read_only = on",
            ));

            let mut candidate_plans = plans.clone();
            match backend.run_batch(&req, &mut candidate_plans) {
                Ok((resp, _)) => {
                    if backend.pending {
                        let _ = backend.reset("ROLLBACK");
                        backend.pending = false;
                    }
                    // Transparently promote to Primary if a SQL function attempted a write (`25006`).
                    if response_has_sqlstate(&resp, b"25006") {
                        return Ok((reader_guard, SnapshotOutcome::FallbackToPrimary { plans }));
                    }
                    Ok((
                        reader_guard,
                        SnapshotOutcome::Executed {
                            plans: candidate_plans,
                            response: resp,
                        },
                    ))
                }
                Err(_) => {
                    *reader_guard = None;
                    Ok((reader_guard, SnapshotOutcome::FallbackToPrimary { plans }))
                }
            }
        })
        .await??;

        drop(returned_slot);
        match outcome {
            SnapshotOutcome::Executed {
                plans,
                mut response,
            } => {
                self.plans = plans;
                self.finish_read_response(&mut response);
                Ok(Some(response))
            }
            SnapshotOutcome::FallbackToPrimary { plans } => {
                self.plans = plans;
                Ok(None)
            }
        }
    }

    fn finish_read_response(&mut self, response: &mut Vec<u8>) {
        let had_error = parse_backend_frames(response)
            .iter()
            .any(|(tag, _)| *tag == 'E');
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
        let mut settings = self.settings.take();
        let mut plans = std::mem::take(&mut self.plans);
        let recover_boot = self.gateway.recover_boot.clone();
        let can_snapshot = self.gateway.snapshot_boot.is_some();
        let committed_vfs = self.gateway.committed_vfs.clone();
        let epoch_counter = self.gateway.epoch.clone();

        let (backend, plans, settings, response) =
            tokio::task::spawn_blocking(move || -> Result<_> {
                let mut result = (|| -> Result<Vec<u8>> {
                    backend.prepare_for_client(id, &settings, &plans, true)?;

                    // Capture a clean committed VFS snapshot right before Primary enters
                    // an open transaction so concurrent readers never block behind this writer.
                    if can_snapshot
                        && !backend.pending
                        && (promote.is_some() || starts_tx)
                        && committed_vfs.lock().unwrap().is_none()
                    {
                        let snap = backend.pg.snapshot_committed_vfs()?;
                        let ep = epoch_counter.load(Ordering::SeqCst);
                        *committed_vfs.lock().unwrap() = Some((ep, Arc::new(snap)));
                    }

                    if let Some((begin_sql, local_settings)) = &promote {
                        backend.begin_tx(begin_sql)?;
                        for local_sql in local_settings {
                            backend.exec_in_tx(local_sql)?;
                        }
                    }

                    let (response, was_pending) = backend.run_batch(&request, &mut plans)?;

                    if !backend.pending && !backend.extended {
                        *committed_vfs.lock().unwrap() = None;
                        epoch_counter.fetch_add(1, Ordering::SeqCst);
                        if was_pending
                            || [b"SET\0".as_slice(), b"RESET\0", b"DISCARD ALL\0"]
                                .iter()
                                .any(|tag| response.windows(tag.len()).any(|w| w == *tag))
                        {
                            settings = backend.capture_settings()?;
                        }
                    }
                    Ok(response)
                })();

                if result.is_err()
                    && let Some(boot) = recover_boot
                {
                    epoch_counter.fetch_add(1, Ordering::SeqCst);
                    result = backend.try_recover(&boot, &committed_vfs);
                }

                let response = result?;
                Ok((backend, plans, settings, response))
            })
            .await??;

        self.settings = settings;
        let had_error = parse_backend_frames(&response)
            .iter()
            .any(|(tag, _)| *tag == 'E');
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

impl Backend {
    fn prepare_for_client(
        &mut self,
        id: usize,
        settings: &Option<String>,
        plans: &HashMap<Vec<u8>, Vec<u8>>,
        reset_read_write: bool,
    ) -> Result<()> {
        if self.last != id {
            if self.last != 0 {
                if self.extended {
                    self.pg.exec_protocol_raw(SYNC)?;
                    self.extended = false;
                }
                if self.pending {
                    self.reset("ROLLBACK")?;
                    self.pending = false;
                }
                if reset_read_write {
                    self.reset("DISCARD ALL")?;
                } else {
                    let _ = self.reset("DEALLOCATE ALL");
                }
            }
            if let Some(restore) = settings {
                self.reset(restore)?;
            }
            for packet in plans.values() {
                let mut parse = packet.clone();
                parse.extend_from_slice(SYNC);
                let result = self.pg.exec_protocol_raw(&parse)?;
                ensure!(
                    result.starts_with(b"1") && result.ends_with(IDLE),
                    "cannot restore prepared statement"
                );
            }
            self.last = id;
        }
        Ok(())
    }

    fn begin_tx(&mut self, begin_sql: &str) -> Result<()> {
        let out = self.pg.exec_protocol_raw(&encode_simple_query(begin_sql))?;
        ensure!(
            out.ends_with(IN_TX) && !parse_backend_frames(&out).iter().any(|(t, _)| *t == 'E'),
            "failed to begin transaction on primary"
        );
        self.pending = true;
        Ok(())
    }

    fn exec_in_tx(&mut self, sql: &str) -> Result<()> {
        let out = self.pg.exec_protocol_raw(&encode_simple_query(sql))?;
        ensure!(
            out.ends_with(IN_TX) && !parse_backend_frames(&out).iter().any(|(t, _)| *t == 'E'),
            "failed to replay SET LOCAL on primary"
        );
        Ok(())
    }

    fn run_batch(
        &mut self,
        request: &[u8],
        plans: &mut HashMap<Vec<u8>, Vec<u8>>,
    ) -> Result<(Vec<u8>, bool)> {
        let was_pending = self.pending;
        self.pending = true;
        let mut changes = Vec::new();
        let mut rest = request;
        while !rest.is_empty() {
            ensure!(rest.len() >= 5, "short frame");
            let n = u32::from_be_bytes(rest[1..5].try_into()?) as usize;
            ensure!(n >= 4 && n < rest.len(), "invalid frame");
            let (frame, next) = rest.split_at(n + 1);
            rest = next;
            self.extended = !matches!(frame[0], b'Q' | b'S' | b'c' | b'f' | b'd');
            let name = match frame[0] {
                b'P' => &frame[5..],
                b'C' if frame.get(5) == Some(&b'S') => &frame[6..],
                _ => continue,
            };
            let name = name.split(|c| *c == 0).next().unwrap_or_default();
            changes.push((frame, name));
        }
        let mut response = self.pg.exec_protocol_raw(request)?;
        self.pending = !response.ends_with(IDLE);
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
                                && plans.values().map(Vec::len).sum::<usize>() <= 16 * 1024 * 1024,
                            "prepared statement limit"
                        );
                    } else {
                        plans.remove(name);
                    }
                }
            }
        }
        // PGlite emits a synthetic ReadyForQuery even for Flush.
        if self.extended
            && response.len() >= 6
            && &response[response.len() - 6..response.len() - 1] == b"Z\0\0\0\x05"
        {
            response.truncate(response.len() - 6);
        }
        Ok((response, was_pending))
    }

    fn try_recover(
        &mut self,
        boot: &ShadowBoot,
        committed_vfs: &Arc<std::sync::Mutex<Option<(u64, Arc<MemVfs>)>>>,
    ) -> Result<Vec<u8>> {
        self.pg.release_storage();
        *committed_vfs.lock().unwrap() = None;
        let fresh = boot()?;
        self.pg = fresh;
        self.last = 0;
        self.pending = false;
        self.extended = false;
        let msg = "SFATAL\0C57P01\0Mconnection terminated after backend error; backend restarted automatically\0\0";
        let mut out = Vec::with_capacity(5 + msg.len());
        out.push(b'E');
        out.extend_from_slice(&((4 + msg.len()) as u32).to_be_bytes());
        out.extend_from_slice(msg.as_bytes());
        Ok(out)
    }

    fn reset(&mut self, sql: &str) -> Result<()> {
        let out = self.pg.exec_protocol_raw(&encode_simple_query(sql))?;
        ensure!(
            out.ends_with(IDLE) && !parse_backend_frames(&out).iter().any(|(t, _)| *t == 'E'),
            "session cleanup failed"
        );
        Ok(())
    }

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
            restore.push_str(&format!(
                "SELECT pg_catalog.set_config('{name}',pg_catalog.convert_from(pg_catalog.decode('{value}','hex'),'UTF8'),false);"
            ));
        }
        Ok((!restore.is_empty()).then_some(restore))
    }
}

fn is_safe_virtual_begin(sql: &str) -> bool {
    let words: Vec<String> = sql
        .split_whitespace()
        .map(|w| w.trim_matches(',').to_ascii_uppercase())
        .collect();
    match words.as_slice() {
        [] => false,
        [first, rest @ ..] if first == "BEGIN" || first == "START" => rest.iter().all(|w| {
            matches!(
                w.as_str(),
                "WORK"
                    | "TRANSACTION"
                    | "ISOLATION"
                    | "LEVEL"
                    | "READ"
                    | "COMMITTED"
                    | "REPEATABLE"
                    | "SERIALIZABLE"
                    | "UNCOMMITTED"
                    | "WRITE"
                    | "ONLY"
                    | "DEFERRABLE"
                    | "NOT"
            )
        }),
        _ => false,
    }
}

fn synthesize_utility_response(
    request: &[u8],
    plans: &mut HashMap<Vec<u8>, Vec<u8>>,
    cmd_tag: &str,
    rfq_status: u8,
) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(64);
    let mut rest = request;
    while !rest.is_empty() {
        ensure!(rest.len() >= 5, "short frame");
        let n = u32::from_be_bytes(rest[1..5].try_into()?) as usize;
        ensure!(n >= 4 && n < rest.len(), "invalid frame");
        let (frame, next) = rest.split_at(n + 1);
        rest = next;
        match frame[0] {
            b'Q' => {
                push_command_complete(&mut out, cmd_tag);
                push_rfq(&mut out, rfq_status);
            }
            b'P' => {
                let name = frame[5..].split(|b| *b == 0).next().unwrap_or_default();
                if !name.is_empty() {
                    plans.insert(name.to_vec(), frame.to_vec());
                }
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
                if frame.get(5) == Some(&b'S') {
                    let name = frame[6..].split(|b| *b == 0).next().unwrap_or_default();
                    if !name.is_empty() {
                        plans.remove(name);
                    }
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

fn build_error_and_rfq(code: &str, message: &str, rfq_status: u8) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(b"SERROR\0VERROR\0C");
    body.extend_from_slice(code.as_bytes());
    body.push(0);
    body.push(b'M');
    body.extend_from_slice(message.as_bytes());
    body.extend_from_slice(b"\0\0");

    let mut out = Vec::with_capacity(5 + body.len() + 6);
    out.push(b'E');
    out.extend_from_slice(&((4 + body.len()) as u32).to_be_bytes());
    out.extend_from_slice(&body);
    push_rfq(&mut out, rfq_status);
    out
}

fn response_has_sqlstate(response: &[u8], code5: &[u8; 5]) -> bool {
    let mut needle = [0u8; 7];
    needle[0] = b'C';
    needle[1..6].copy_from_slice(code5);
    needle[6] = 0;
    parse_backend_frames(response)
        .iter()
        .any(|(tag, bytes)| *tag == 'E' && bytes.windows(7).any(|w| w == needle))
}
