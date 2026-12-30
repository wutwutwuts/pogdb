//! Explicit, session-scoped sharing on one private IPv4 interface.
pub mod profile;
use anyhow::{Context, Result, ensure};
use axum::{
    Router,
    extract::Request,
    http::StatusCode,
    middleware::{self, Next},
    response::IntoResponse,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use mdns_sd::{DaemonEvent, IfKind, ServiceDaemon, ServiceEvent, ServiceInfo};
use pogdb_core::{Config, PogdbPaths};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    net::Ipv4Addr,
    sync::{Arc, Mutex},
    time::Duration,
};
use subtle::ConstantTimeEq;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    task::{JoinHandle, JoinSet},
};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{ServerConfig, pki_types::PrivatePkcs8KeyDer},
};

const SERVICE: &str = "_pogdb._tcp.local.";
const DEFAULT_BEACON_PORT: u16 = 53535;
const BEACON_MAGIC: &str = "pogdb-beacon-v1";
type Session = Arc<pogdb_proxy::Gateway>;

fn valid(label: &str) -> bool {
    (1..=63).contains(&label.len())
        && !label.starts_with('-')
        && !label.ends_with('-')
        && label
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
}
fn default_name(host: &str) -> String {
    let s = host
        .split('.')
        .next()
        .unwrap_or("")
        .chars()
        .take(57)
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect::<String>();
    let s = s.trim_matches('-');
    format!("{}-pogdb", if s.is_empty() { "pc" } else { s })
}
fn addresses() -> Vec<Ipv4Addr> {
    let mut ips = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|i| match i.ip() {
            std::net::IpAddr::V4(ip) if ip.is_private() => Some(ip),
            _ => None,
        })
        .collect::<Vec<_>>();
    ips.sort();
    ips.dedup();
    ips
}
struct Mdns(ServiceDaemon, Option<String>);
impl Drop for Mdns {
    fn drop(&mut self) {
        if let Some(name) = self.1.take() {
            let _ = self.0.unregister(&name);
        }
        let _ = self.0.shutdown();
    }
}
pub async fn discover() -> Result<Value> {
    discover_with_port(DEFAULT_BEACON_PORT).await
}

pub async fn discover_with_port(beacon_port: u16) -> Result<Value> {
    let daemon = Mdns(ServiceDaemon::new()?, None);
    let rx = daemon.0.browse(SERVICE)?;
    let beacon = tokio::net::UdpSocket::bind(("0.0.0.0", beacon_port))
        .await
        .ok();
    let mut found = std::collections::BTreeMap::new();
    let mut buf = [0u8; 1024];
    let end = tokio::time::Instant::now() + Duration::from_secs(3);
    loop {
        if tokio::time::Instant::now() >= end {
            break;
        }
        tokio::select! {
            _ = tokio::time::sleep_until(end) => break,
            ev = rx.recv_async() => match ev {
                Ok(ServiceEvent::ServiceResolved(info)) => {
                    let Some(label) = info.host.strip_suffix(".local.") else {
                        continue;
                    };
                    if !valid(label) {
                        continue;
                    }
                    let Some(ip) = info
                        .get_addresses_v4()
                        .into_iter()
                        .find(|ip| ip.is_private())
                    else {
                        continue;
                    };
                    let host = format!("{label}.local");
                    found.insert(
                        host.clone(),
                        json!({"host":host,"ip":ip,"port":info.port,"studio":info.get_property_val_str("studio").and_then(|s|s.parse::<u16>().ok()),"source":"mdns"}),
                    );
                }
                Ok(ServiceEvent::ServiceRemoved(_, name)) => {
                    if let Some(label) = name.split('.').next() {
                        found.remove(&format!("{label}.local"));
                    }
                }
                Err(_) => break,
                _ => {}
            },
            pkt = async {
                match &beacon {
                    Some(sock) => sock.recv_from(&mut buf).await,
                    None => std::future::pending().await,
                }
            } => {
                if let Ok((n, _)) = pkt
                    && let Ok(v) = serde_json::from_slice::<Value>(&buf[..n])
                    && v["magic"].as_str() == Some(BEACON_MAGIC)
                    && let Some(label) = v["label"].as_str()
                    && valid(label)
                    && let Some(ip) = v["ip"].as_str().and_then(|s| s.parse::<Ipv4Addr>().ok())
                    && ip.is_private()
                {
                    let host = format!("{label}.local");
                    found.entry(host.clone()).or_insert_with(|| {
                        json!({"host":host,"ip":ip,"port":v["pg"].as_u64().unwrap_or(6767),"studio":v["ui"].as_u64(),"source":"beacon"})
                    });
                }
            }
        }
    }
    Ok(json!(found.into_values().collect::<Vec<_>>()))
}

struct Active {
    task: JoinHandle<()>,
    ip: Ipv4Addr,
    require_tls: bool,
    username: String,
    password: String,
    certificate: Option<String>,
    fingerprint: Option<String>,
}
impl Drop for Active {
    fn drop(&mut self) {
        self.task.abort();
    }
}
pub struct Manager {
    session: Session,
    config: Config,
    paths: PogdbPaths,
    default: String,
    active: Option<Active>,
    error: Arc<Mutex<String>>,
}
impl std::fmt::Debug for Manager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LAN manager")
    }
}
impl Manager {
    pub fn new(session: Session, config: Config, paths: PogdbPaths) -> Self {
        let default = default_name(&hostname::get().unwrap_or_default().to_string_lossy());
        Self {
            session,
            config,
            paths,
            default,
            active: None,
            error: Default::default(),
        }
    }
    pub fn studio_client(&self, remote: bool) -> Option<pogdb_proxy::Client> {
        let mut client = self
            .session
            .active()
            .connect("Loopback".into(), "Studio".into());
        if remote {
            client.restrict_to_shared();
            client.set_identity(&self.active.as_ref()?.username);
        }
        Some(client)
    }
    pub fn shared_activity(&self) -> Value {
        self.session.active().local_activity()
    }
    pub fn activity(&self) -> Value {
        self.session.activity()
    }
    fn label(&self) -> &str {
        if self.config.lan.mdns_name.is_empty() {
            &self.default
        } else {
            &self.config.lan.mdns_name
        }
    }
    pub fn status(&self, show: bool) -> Value {
        let a = self.active.as_ref().filter(|a| !a.task.is_finished());
        json!({"host":format!("{}.local",self.label()),"default":self.default,"enabled":a.is_some(),
        "tls":a.map(|a|a.require_tls),"default_tls":self.config.lan.require_tls,
        "user":a.map(|a|a.username.as_str()).unwrap_or("postgres"),
        "ip":a.map(|a|a.ip),"addresses":addresses(),"pg":self.config.server.pg_port,"ui":self.config.server.ui_port,
        "error":*self.error.lock().unwrap(),"fingerprint":a.and_then(|a|a.fingerprint.as_ref()),
        "certificate":a.and_then(|a|a.certificate.as_ref()),"password":a.filter(|_|show).map(|a|&a.password)})
    }
    pub async fn change(&mut self, body: &Value, router: Router) -> Result<Value> {
        if self.active.as_ref().is_some_and(|a| a.task.is_finished()) {
            self.active = None;
        }
        match body["action"].as_str().unwrap_or("") {
            "off" => {
                if let Some(mut a) = self.active.take() {
                    a.task.abort();
                    let _ = (&mut a.task).await;
                }
                self.error.lock().unwrap().clear();
            }
            "rename" => {
                ensure!(self.active.is_none(), "Turn off sharing before renaming");
                let name = body["name"]
                    .as_str()
                    .context("Missing hostname")?
                    .trim()
                    .to_ascii_lowercase();
                let name = name.strip_suffix(".local").unwrap_or(&name);
                ensure!(
                    name.is_empty() || valid(name),
                    "Use one DNS label of 1–63 letters, digits or internal hyphens"
                );
                let path = self.paths.config_file();
                let mut doc = if path.try_exists()? {
                    std::fs::read_to_string(&path)?.parse::<toml_edit::DocumentMut>()?
                } else {
                    toml_edit::DocumentMut::new()
                };
                doc["lan"]["mdns_name"] = toml_edit::value(name);
                let tmp = path.with_extension("toml.tmp");
                std::fs::write(&tmp, doc.to_string())?;
                std::fs::rename(tmp, path)?;
                self.config.lan.mdns_name = name.into();
            }
            "on" => {
                ensure!(self.active.is_none(), "Already sharing");
                let ips = addresses();
                let ip = match body["ip"].as_str() {
                    Some(s) => s.parse()?,
                    None if ips.len() == 1 => ips[0],
                    _ => anyhow::bail!("Choose a private IPv4 address in Studio"),
                };
                ensure!(
                    ips.contains(&ip),
                    "Select an available private IPv4 address"
                );
                let require_tls = body["tls"].as_bool().unwrap_or(self.config.lan.require_tls);
                let custom_password = match body["password"].as_str() {
                    Some(s) if !s.is_empty() => {
                        ensure!(
                            s.len() <= 256 && !s.contains('\0'),
                            "Password must be 1–256 characters with no null bytes"
                        );
                        Some(s.to_owned())
                    }
                    _ => None,
                };
                let username = match body["user"].as_str().map(str::trim) {
                    Some(s) if !s.is_empty() => {
                        ensure!(
                            s.len() <= 63 && !s.contains('\0') && !s.contains(':'),
                            "Username must be 1–63 characters with no ':' or null bytes"
                        );
                        s.to_owned()
                    }
                    _ => "postgres".to_owned(),
                };
                self.start(ip, require_tls, username, custom_password, router)
                    .await?;
            }
            "credentials" => ensure!(self.active.is_some(), "Sharing is off"),
            _ => anyhow::bail!("Invalid LAN action"),
        }
        Ok(self.status(body["action"] == "credentials"))
    }

    async fn start(
        &mut self,
        ip: Ipv4Addr,
        require_tls: bool,
        username: String,
        custom_password: Option<String>,
        router: Router,
    ) -> Result<()> {
        let name = self.label().to_owned();
        ensure!(valid(&name), "Invalid hostname");
        let host = format!("{name}.local");
        let pg_port = self.config.server.pg_port;
        let ui_port = self.config.server.ui_port;
        let pg = TcpListener::bind((ip, pg_port))
            .await
            .context("Cannot bind LAN database port")?;
        let web = TcpListener::bind((ip, ui_port))
            .await
            .context("Cannot bind LAN Studio port")?;
        let password = match custom_password {
            Some(p) => p,
            None => {
                let mut random = [0u8; 24];
                getrandom::fill(&mut random).map_err(|e| anyhow::anyhow!("{e}"))?;
                base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(random)
            }
        };
        let (studio_tls, certificate, fingerprint) = {
            let cert = rcgen::generate_simple_self_signed(vec![host.clone(), ip.to_string()])?;
            let certificate = cert.cert.pem();
            let fingerprint = format!("{:x}", Sha256::digest(cert.cert.der()));
            let key = PrivatePkcs8KeyDer::from(cert.signing_key.serialize_der());
            // This crate intentionally enables only rustls's `ring` provider.
            #[allow(deprecated)]
            let provider = tokio_rustls::rustls::crypto::ring::default_provider();
            let tls = TlsAcceptor::from(Arc::new(
                ServerConfig::builder_with_provider(Arc::new(provider))
                    .with_safe_default_protocol_versions()?
                    .with_no_client_auth()
                    .with_single_cert(vec![cert.cert.der().clone()], key.into())?,
            ));
            (tls, Some(certificate), Some(fingerprint))
        };
        let tls = require_tls.then(|| studio_tls.clone());
        // Never challenge for Basic credentials on a cleartext connection.
        // Construct the redirect from known endpoints, not an arbitrary Host.
        let redirect_host = host.clone();
        let redirect = Router::new().fallback(axum::routing::get(move |req: Request| {
            let authority = if req.headers().get("host").and_then(|h| h.to_str().ok())
                == Some(&format!("{ip}:{ui_port}"))
            {
                ip.to_string()
            } else {
                redirect_host.clone()
            };
            async move {
                let path = req.uri().path_and_query().map_or("/", |v| v.as_str());
                axum::response::Redirect::temporary(&format!("https://{authority}:{ui_port}{path}"))
            }
        }));
        let auth = format!(
            "Basic {}",
            STANDARD.encode(format!("{username}:{password}"))
        );
        let router = router.layer(middleware::from_fn(move |req: Request, next: Next| {
            let auth = auth.clone();
            async move {
                if req
                    .headers()
                    .get("authorization")
                    .is_some_and(|v| bool::from(v.as_bytes().ct_eq(auth.as_bytes())))
                {
                    return next.run(req).await;
                }
                (
                    StatusCode::UNAUTHORIZED,
                    [("www-authenticate", "Basic realm=\"pogdb\"")],
                )
                    .into_response()
            }
        }));
        let mut daemon = Mdns(ServiceDaemon::new()?, None);
        daemon.0.disable_interface(IfKind::All)?;
        daemon.0.enable_interface(IfKind::Addr(ip.into()))?;
        let events = daemon.0.monitor()?;
        let props = [
            ("studio", ui_port.to_string()),
            (
                "tls",
                if require_tls { "required" } else { "disabled" }.into(),
            ),
        ];
        let info = ServiceInfo::new(
            SERVICE,
            &name,
            &format!("{host}."),
            std::net::IpAddr::V4(ip),
            pg_port,
            &props[..],
        )?;
        let full_name = info.get_fullname().to_owned();
        daemon.0.register(info)?;
        daemon.1 = Some(full_name);

        let session = self.session.clone();
        let user = username.clone();
        let pass = password.clone();
        let error = self.error.clone();
        let broadcast_fallback = self.config.lan.broadcast_fallback;
        let beacon_port = self.config.lan.port;
        let beacon_payload = json!({
            "magic": BEACON_MAGIC,
            "label": name,
            "ip": ip,
            "pg": pg_port,
            "ui": ui_port,
            "tls": require_tls,
        })
        .to_string();
        let beacon_sock = if broadcast_fallback {
            tokio::net::UdpSocket::bind((ip, 0))
                .await
                .ok()
                .and_then(|s| {
                    s.set_broadcast(true).ok()?;
                    Some(s)
                })
        } else {
            None
        };
        error.lock().unwrap().clear();
        let task = tokio::spawn(async move {
            let _daemon = daemon;
            let mut clients = JoinSet::new();
            let mut timer = tokio::time::interval(Duration::from_secs(3));
            let reason = loop {
                tokio::select! {
                    _=timer.tick()=>{
                        if !addresses().contains(&ip){
                            break "Network changed. Select the new address to resume sharing.";
                        }
                        if let Some(sock) = &beacon_sock {
                            let _ = sock.send_to(beacon_payload.as_bytes(), (Ipv4Addr::BROADCAST, beacon_port)).await;
                        }
                    },
                    event=events.recv_async()=>match event{
                        Ok(DaemonEvent::NameChange(_))=>break "Name already taken. Choose another hostname.",
                        Err(_)|Ok(DaemonEvent::Error(_))=>break "mDNS stopped. Check the selected network.",
                        _=>{}
                    },
                    Some(_)=clients.join_next(),if !clients.is_empty()=>{},
                    result=pg.accept(),if clients.len()<32=>{
                        let Ok((mut stream,peer))=result else{break "Database listener stopped"};
                        if !matches!(peer.ip(),std::net::IpAddr::V4(v) if v.is_private()){continue;}
                        let (tls,user,pass,session)=(tls.clone(),user.clone(),pass.clone(),session.clone());
                        clients.spawn(async move{
                            let mut hello=[0;8];
                            if let Some(tls)=tls{
                                tokio::time::timeout(Duration::from_secs(10),stream.read_exact(&mut hello)).await??;
                                if hello==[0,0,0,16,4,210,22,46]{
                                    // Drivers send a CancelRequest without TLS. Its key is the secret.
                                    let (pid,key)=(stream.read_u32().await?,stream.read_u32().await?);
                                    pogdb_proxy::cancel(pid,key);
                                    return Ok(());
                                }
                                ensure!(hello==[0,0,0,8,4,210,22,47],"TLS required");
                                stream.write_all(b"S").await?;
                                let stream=tokio::time::timeout(Duration::from_secs(10),tls.accept(stream)).await??;
                                pogdb_proxy::handle_client(stream,session,Some((&user,&pass)),peer).await
                            }else{
                                let n=tokio::time::timeout(Duration::from_secs(10),stream.peek(&mut hello)).await??;
                                if n==8 && hello==[0,0,0,8,4,210,22,47]{
                                    stream.read_exact(&mut hello).await?;
                                    stream.write_all(b"N").await?;
                                }
                                pogdb_proxy::handle_client(stream,session,Some((&user,&pass)),peer).await
                            }
                        });
                    },
                    result=web.accept(),if clients.len()<32=>{
                        let Ok((stream,peer))=result else{break "Studio listener stopped"};
                        if !matches!(peer.ip(),std::net::IpAddr::V4(v) if v.is_private()){continue;}
                        let (tls,app,redirect)=(studio_tls.clone(),router.clone(),redirect.clone());
                        clients.spawn(async move{
                            let mut hello = [0u8; 1];
                            let timeout = Duration::from_secs(10);
                            let n = tokio::time::timeout(timeout,stream.peek(&mut hello)).await??;
                            if n == 0 { return Ok(()); }
                            if hello[0] == 0x16 {
                                let stream=tokio::time::timeout(timeout,tls.accept(stream)).await??;
                                let svc=hyper_util::service::TowerToHyperService::new(app);
                                hyper::server::conn::http1::Builder::new().serve_connection(
                                    hyper_util::rt::TokioIo::new(stream),svc).await?;
                            } else {
                                let svc=hyper_util::service::TowerToHyperService::new(redirect);
                                tokio::time::timeout(timeout, hyper::server::conn::http1::Builder::new()
                                    .keep_alive(false).serve_connection(
                                    hyper_util::rt::TokioIo::new(stream),svc)).await??;
                            }
                            Ok(())
                        });
                    }
                }
            };
            *error.lock().unwrap() = reason.into();
        });
        self.active = Some(Active {
            task,
            ip,
            require_tls,
            username,
            password,
            certificate,
            fingerprint,
        });
        Ok(())
    }
}

#[test]
fn dns_names() {
    assert_eq!(default_name("A14"), "a14-pogdb");
    assert_eq!(default_name("Office PC.example"), "office-pc-pogdb");
    assert!(valid(&default_name(&"a".repeat(90))));
    for bad in ["", "-bad", "a.b", "a/", "a-", "a b"] {
        assert!(!valid(bad));
    }
}
