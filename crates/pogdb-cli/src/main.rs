use std::net::TcpListener;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use pogdb_core::{Config, PogdbPaths};

mod commands;

#[derive(Debug, Parser)]
#[command(
    name = "pogdb",
    version,
    about = "Portable Postgres for development and tests",
    long_about = None
)]
struct Cli {
    /// Keep artifacts, config and cache in .pogdb beside the executable
    #[arg(long, global = true)]
    portable: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Start the development database
    Up {
        /// Open the default workspace immediately instead of lazily
        #[arg(long)]
        warm: bool,
        /// Use a fresh database and leave saved data untouched
        #[arg(long)]
        ephemeral: bool,
    },
    /// Stop the daemon and unload every workspace
    Down,
    /// Show daemon, workspace and connection status
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Create a workspace
    Create {
        name: String,
        /// Clone from a snapshot label
        #[arg(long, value_name = "LABEL")]
        from_snapshot: Option<String>,
        /// Clone from an existing branch
        #[arg(long, value_name = "BRANCH")]
        from_branch: Option<String>,
    },
    /// List workspaces and branches
    Ls,
    /// Print a Postgres connection URL for a workspace
    Url {
        name: String,
        #[arg(long)]
        branch: Option<String>,
        /// Print the shadow-database URL instead
        #[arg(long)]
        shadow: bool,
    },
    /// Run a command with DATABASE_URL injected
    Run {
        /// Workspace name; defaults to the linked project
        name: Option<String>,
        /// Command and arguments, e.g. `pogdb run myapp -- pnpm dev`
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },
    /// Execute SQL against a workspace
    Sql {
        name: String,
        query: Option<String>,
        #[arg(long, value_name = "FILE")]
        file: Option<String>,
    },
    /// Open an interactive psql-style shell
    Shell { name: String },
    /// Open the embedded pogdb Studio WebUI
    Ui {
        /// Optional workspace name to open initially
        name: Option<String>,
        /// Host address to bind (defaults to config `server.ui_host`)
        #[arg(long)]
        host: Option<String>,
        /// Port to bind (defaults to config `server.ui_port`)
        #[arg(long)]
        port: Option<u16>,
        /// Do not automatically open a browser window
        #[arg(long)]
        no_open: bool,
    },
    /// Capture a snapshot of a workspace
    Snapshot { name: String, label: Option<String> },
    /// Restore a workspace from a snapshot
    Restore { name: String, label: String },
    /// Create a branch of a workspace
    Branch {
        name: String,
        branch: String,
        #[arg(long)]
        from: Option<String>,
    },
    /// Reset workspace data
    Reset {
        name: String,
        #[arg(long)]
        hard: bool,
    },
    /// Delete a workspace
    Rm {
        name: String,
        #[arg(long)]
        force: bool,
    },
    /// Manage local-network discovery and pairing
    Lan {
        #[command(subcommand)]
        command: LanCommand,
    },
    /// Discover pogdb instances on the local network
    Discover,
    /// Tail daemon or workspace logs
    Logs {
        #[arg(short, long)]
        follow: bool,
        #[arg(long, value_name = "WORKSPACE")]
        workspace: Option<String>,
    },
    /// Link the current directory to a workspace (writes .pogdb.toml)
    Link { name: Option<String> },
    /// Check the local environment
    Doctor {
        #[arg(long)]
        json: bool,
        /// Extract the bundled PGlite artifacts into ~/.pogdb/bin if missing
        #[arg(long)]
        extract: bool,
    },
    /// Read or edit configuration
    Config {
        #[command(subcommand)]
        command: ConfigCommand,
    },
    /// Upgrade the bundled PGlite engine
    Upgrade,
}

#[derive(Debug, Subcommand)]
enum LanCommand {
    On {
        #[arg(long)]
        ip: Option<String>,
    },
    Rename {
        name: String,
    },
    Off,
    Status,
    Pair,
}

#[derive(Debug, Subcommand)]
enum ConfigCommand {
    /// Print the config file path
    Path,
    /// Print the effective configuration as TOML
    Show,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    #[cfg(windows)]
    let launch = cli.command.is_none();
    let result = run(cli);
    #[cfg(windows)]
    if launch && let Err(error) = &result {
        use std::io::IsTerminal;
        if std::io::stdin().is_terminal() {
            eprintln!("{error:#}\nPress Enter to close.");
            let _ = std::io::stdin().read_line(&mut String::new());
        }
    }
    result
}

fn run(cli: Cli) -> Result<()> {
    let exe = std::env::current_exe()?;
    let dir = exe.parent().context("missing executable directory")?;
    let portable = PogdbPaths::with_root(dir.join(".pogdb"));
    // A copied portable workspace travels with the executable. Otherwise
    // double-click and ordinary CLI startup use the same per-user database.
    let paths = if cli.portable
        || (cli.command.is_none()
            && std::env::var_os("POGDB_HOME").is_none()
            && portable.workspaces_dir().join("default").try_exists()?)
    {
        portable
    } else {
        PogdbPaths::discover()?
    };

    match cli.command.unwrap_or(Command::Up {
        warm: false,
        ephemeral: false,
    }) {
        Command::Doctor { json, extract } => doctor(&paths, json, extract),
        Command::Config { command } => config(&paths, command),

        Command::Up { ephemeral, .. } => up(&paths, ephemeral),
        Command::Down => {
            println!("{}", dim("Stop the running pogdb window or press Ctrl+C in the terminal that started it."));
            Ok(())
        }
        Command::Status { json } => commands::status(&paths, json),
        Command::Create {
            name,
            from_snapshot,
            from_branch,
        } => commands::create(&paths, &name, from_snapshot.as_deref(), from_branch.as_deref()),
        Command::Ls => commands::ls(&paths),
        Command::Url {
            name,
            branch,
            shadow,
        } => commands::url(&paths, &name, branch.as_deref(), shadow),
        Command::Run { name, command } => commands::run_with_env(&paths, name, &command),
        Command::Sql { name, query, file } => commands::sql(&paths, &name, query, file),
        Command::Shell { name } => commands::shell(&paths, &name),
        Command::Ui {
            name,
            host,
            port,
            no_open,
        } => ui(&paths, name, host, port, no_open),
        Command::Snapshot { name, label } => commands::snapshot(&paths, &name, label.as_deref()),
        Command::Restore { name, label } => commands::restore(&paths, &name, &label),
        Command::Branch { name, branch, from } => {
            commands::branch(&paths, &name, &branch, from.as_deref())
        }
        Command::Reset { name, hard } => commands::reset(&paths, &name, hard),
        Command::Rm { name, force } => commands::rm(&paths, &name, force),
        Command::Lan { command } => lan(&paths, command),
        Command::Discover => {
            let peers = tokio::runtime::Runtime::new()?.block_on(pogdb_lan::discover())?;
            let list = peers.as_array().map(Vec::as_slice).unwrap_or(&[]);
            if list.is_empty() {
                println!("{}", dim("No pogdb instances found on the local network."));
            } else {
                println!("{}", bold("Nearby pogdb instances"));
                println!();
                for peer in list {
                    let host = peer["host"].as_str().unwrap_or("-");
                    let ip = peer["ip"].as_str().unwrap_or("-");
                    let port = peer["port"].as_u64().unwrap_or(6767);
                    println!("  {}  {}", accent(host), dim(&format!("{ip}:{port}")));
                    if let Some(studio) = peer["studio"].as_u64() {
                        println!("  {}", dim(&format!("studio     https://{host}:{studio}")));
                    }
                }
            }
            Ok(())
        }
        Command::Logs { follow, .. } => commands::logs(&paths, follow),
        Command::Link { name } => commands::link(name),
        Command::Upgrade => bail!("Upgrade is managed by replacing the pogdb binary (current bundled PGlite: {})", pogdb_bundle::pglite_version()),
    }
}

fn style(code: &str, text: &str) -> String {
    use std::io::IsTerminal;
    let enabled = std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none();
    if enabled {
        format!("\x1b[{code}m{text}\x1b[0m")
    } else {
        text.to_owned()
    }
}

fn bold(text: &str) -> String {
    style("1", text)
}

fn dim(text: &str) -> String {
    style("2", text)
}

fn accent(text: &str) -> String {
    style("32", text)
}

fn warn_text(text: &str) -> String {
    style("33", text)
}

fn err_text(text: &str) -> String {
    style("31", text)
}

fn print_kv(label: &str, value: &str) {
    println!("  {}  {value}", dim(&format!("{label:<10}")));
}

fn up(paths: &PogdbPaths, ephemeral: bool) -> Result<()> {
    use std::sync::Arc;
    use std::time::Instant;

    let config = Config::load(&paths.config_file())?;
    if config.server.pg_host != "127.0.0.1" || config.server.ui_host != "127.0.0.1" {
        bail!("development mode requires pg_host and ui_host set to 127.0.0.1");
    }
    // Reserve both endpoints before touching the workspace or compiling WASM.
    let reserve = |service: &str, port: u16| -> Result<TcpListener> {
        anyhow::ensure!(port != 0, "{service} needs a fixed nonzero port");
        let listener = TcpListener::bind(("127.0.0.1", port))
            .with_context(|| format!("Cannot start {service} on 127.0.0.1:{port}. Check whether pogdb or another application is already running. No alternate port was selected."))?;
        listener.set_nonblocking(true)?;
        Ok(listener)
    };
    let pg = reserve("PostgreSQL", config.server.pg_port)?;
    let studio = reserve("Studio", config.server.ui_port)?;
    let report = pogdb_bundle::ensure_installed(paths)?;
    let dir = report.dir;
    let cache_dir = paths.root().join("cache").join("wasmtime");

    let t0 = Instant::now();
    let engine = pogdb_runtime::create_engine()?;
    let (initdb_mod, _init_hit, _init_ms) = pogdb_runtime::engine::load_or_compile_module(
        &engine,
        &dir.join("initdb.wasm"),
        &cache_dir,
    )?;
    let (pglite_mod, _pg_hit, _pg_ms) = pogdb_runtime::engine::load_or_compile_module(
        &engine,
        &dir.join("pglite.wasm"),
        &cache_dir,
    )?;

    let mut vfs = pogdb_vfs::MemVfs::new();
    vfs.load_pglite_data_file(&dir.join("pglite.data"))?;
    mount_extensions(&mut vfs, &dir)?;
    // Project engines share immutable extension files. Capture before loading PGDATA.
    let template = Arc::new(vfs.snapshot_clean());
    let workspace = paths.workspaces_dir().join("default");
    let storage = if ephemeral {
        None
    } else {
        Some(pogdb_vfs::Storage::open(&workspace)?)
    };
    let restored = match &storage {
        Some(storage) => storage.load(&mut vfs)?,
        None => false,
    };
    if !restored {
        vfs = pogdb_runtime::engine::run_initdb(&engine, &initdb_mod, &pglite_mod, vfs)?.0;
        if let Some(storage) = &storage {
            storage.save(&vfs)?;
        }
    }
    let mut session = pogdb_runtime::engine::PGliteSession::boot(&engine, &pglite_mod, vfs)?;
    if let Some(storage) = storage {
        session.attach_storage(storage);
    }
    let shadow_engine = engine.clone();
    let shadow_initdb = initdb_mod.clone();
    let shadow_pglite = pglite_mod.clone();
    let shadow_template = template.clone();
    let recover_engine = engine.clone();
    let recover_initdb = initdb_mod.clone();
    let recover_pglite = pglite_mod.clone();
    let recover_template = template.clone();
    let recover_workspace = workspace.clone();
    let snap_engine = engine.clone();
    let snap_pglite = pglite_mod.clone();
    let boot: pogdb_proxy::WorkspaceBoot = Arc::new(move |path, restore| {
        let storage = pogdb_vfs::Storage::open(path)?;
        let mut vfs = template.snapshot_clean();
        if !storage.load(&mut vfs)? {
            anyhow::ensure!(!restore, "Missing snapshot");
            vfs = pogdb_runtime::engine::run_initdb(&engine, &initdb_mod, &pglite_mod, vfs)?.0;
            storage.save(&vfs)?;
        }
        let mut next = pogdb_runtime::engine::PGliteSession::boot(&engine, &pglite_mod, vfs)?;
        if !restore {
            next.attach_storage(storage);
        }
        Ok(next)
    });
    let session = pogdb_proxy::Gateway::new(session)
        .with_snapshot_boot(Arc::new(move |vfs| {
            pogdb_runtime::engine::PGliteSession::boot(&snap_engine, &snap_pglite, vfs)
        }))
        .with_shadow_boot(Arc::new(move || {
            let vfs = shadow_template.snapshot_clean();
            let vfs = pogdb_runtime::engine::run_initdb(
                &shadow_engine,
                &shadow_initdb,
                &shadow_pglite,
                vfs,
            )?
            .0;
            pogdb_runtime::engine::PGliteSession::boot(&shadow_engine, &shadow_pglite, vfs)
        }))
        .with_recover_boot(Arc::new(move || {
            let mut vfs = recover_template.snapshot_clean();
            if ephemeral {
                let vfs = pogdb_runtime::engine::run_initdb(
                    &recover_engine,
                    &recover_initdb,
                    &recover_pglite,
                    vfs,
                )?
                .0;
                pogdb_runtime::engine::PGliteSession::boot(&recover_engine, &recover_pglite, vfs)
            } else {
                let storage = pogdb_vfs::Storage::open(&recover_workspace)?;
                if !storage.load(&mut vfs)? {
                    vfs = pogdb_runtime::engine::run_initdb(
                        &recover_engine,
                        &recover_initdb,
                        &recover_pglite,
                        vfs,
                    )?
                    .0;
                    storage.save(&vfs)?;
                }
                let mut next = pogdb_runtime::engine::PGliteSession::boot(
                    &recover_engine,
                    &recover_pglite,
                    vfs,
                )?;
                next.attach_storage(storage);
                Ok(next)
            }
        }));
    let session = Arc::new(if ephemeral { session } else {
        session.with_catalog(paths.workspaces_dir(), boot.clone())
    });

    let manager = pogdb_lan::Manager::new(session.clone(), config.clone(), paths.clone());
    let lan_host = manager.status(false)["host"]
        .as_str()
        .unwrap_or("localhost")
        .to_owned();
    let boot_ms = t0.elapsed().as_millis();
    let mut web_state = pogdb_web::WebState::new(
        config.server.ui_host.clone(),
        config.server.ui_port,
        config,
        paths.clone(),
    );

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;

    web_state.admin = Some(Arc::new(tokio::sync::Mutex::new(pogdb_web::Admin::new(
        session.clone(),
        ephemeral,
        boot,
    ))));
    web_state.lan = Some(Arc::new(tokio::sync::Mutex::new(manager)));
    let data_label = if ephemeral {
        "ephemeral (in memory)".to_owned()
    } else {
        workspace.display().to_string()
    };
    let result = runtime.block_on(async move {
        let pg = tokio::net::TcpListener::from_std(pg)?;
        let studio = tokio::net::TcpListener::from_std(studio)?;
        println!(
            "{}  {}  {}",
            bold(&format!("pogdb {}", env!("CARGO_PKG_VERSION"))),
            dim(&format!("PostgreSQL {}", pogdb_bundle::postgres_version())),
            dim(&format!("{boot_ms} ms")),
        );
        println!();
        // The gateway owns Ctrl+C. Studio must not wait for another signal.
        let (stop, stopped) = tokio::sync::oneshot::channel();
        let gateway = pogdb_proxy::serve_listener(pg, session, |addr| {
            print_kv(
                "postgres",
                &accent(&format!(
                    "postgresql://postgres@{addr}/postgres?sslmode=disable"
                )),
            );
        });
        let studio = pogdb_web::serve_listener_until(
            studio,
            web_state,
            |addr| {
                print_kv("studio", &format!("http://{addr}"));
                print_kv("network", &format!("{lan_host} {}", dim("(private)")));
                print_kv("data", &data_label);
                println!();
                println!(
                    "{}",
                    dim("Local dev mode (no auth on loopback). Ctrl+C to stop.")
                );
            },
            async move {
                let _ = stopped.await;
            },
        );
        tokio::pin!(studio);
        tokio::select! {
            result = gateway => result?,
            result = &mut studio => return result,
        }
        let _ = stop.send(());
        // A partial HTTP body can otherwise hold graceful shutdown open forever.
        match tokio::time::timeout(std::time::Duration::from_secs(2), studio).await {
            Ok(result) => result?,
            Err(_) => eprintln!("Studio shutdown timed out, closing remaining connections"),
        }
        Ok::<(), anyhow::Error>(())
    });
    // Bound the wait for blocking engine work after the listeners have stopped.
    runtime.shutdown_timeout(std::time::Duration::from_secs(4));
    result
}

fn ui(
    paths: &PogdbPaths,
    name: Option<String>,
    host: Option<String>,
    port: Option<u16>,
    no_open: bool,
) -> Result<()> {
    let config = Config::load(&paths.config_file())?;
    let bind_host = host.unwrap_or_else(|| config.server.ui_host.clone());
    let bind_port = port.unwrap_or(config.server.ui_port);
    let state = pogdb_web::WebState::new(bind_host.clone(), bind_port, config, paths.clone());

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;

    runtime.block_on(pogdb_web::serve(state, move |local_addr| {
        let display_host = if local_addr.ip().is_unspecified() {
            "127.0.0.1".to_owned()
        } else {
            local_addr.ip().to_string()
        };
        let suffix = name
            .as_deref()
            .map(|ws| format!("/#/overview?workspace={ws}"))
            .unwrap_or_default();
        let url = format!("http://{display_host}:{}{suffix}", local_addr.port());
        println!(
            "{}  {}",
            bold("pogdb studio"),
            accent(&url),
        );
        println!();
        println!("{}", dim("Ctrl+C to stop."));
        if !no_open {
            open_browser(&url);
        }
    }))
}

fn open_browser(url: &str) {
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("cmd")
        .args(["/C", "start", "", url])
        .spawn();

    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(url).spawn();

    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}

fn config(paths: &PogdbPaths, command: ConfigCommand) -> Result<()> {
    match command {
        ConfigCommand::Path => println!("{}", paths.config_file().display()),
        ConfigCommand::Show => {
            let config = Config::load(&paths.config_file())?;
            print!("{}", config.to_toml()?);
        }
    }
    Ok(())
}

fn doctor(paths: &PogdbPaths, json: bool, extract: bool) -> Result<()> {
    let config = Config::load(&paths.config_file());
    let config_ok = config.is_ok();
    let pg_port_free = port_is_free(config.as_ref().map_or(6767, |c| c.server.pg_port));
    let ui_port_free = port_is_free(config.as_ref().map_or(58008, |c| c.server.ui_port));

    let mut extract_report = None;
    let mut extract_error = None;
    if extract {
        match pogdb_bundle::ensure_installed(paths) {
            Ok(report) => extract_report = Some(report),
            Err(err) => extract_error = Some(err.to_string()),
        }
    }

    let artifacts_installed = pogdb_bundle::is_installed(paths);
    let bundle_dir = pogdb_bundle::install_dir(paths);
    let pglite_version = pogdb_bundle::pglite_version();
    let postgres_version = pogdb_bundle::postgres_version();
    let embedded = pogdb_bundle::embedded_artifacts();
    let embedded_bytes: u64 = embedded.iter().map(|a| a.compressed_size).sum();

    if json {
        let report = serde_json::json!({
            "version": env!("CARGO_PKG_VERSION"),
            "home": paths.root(),
            "config_file": paths.config_file(),
            "config_present": paths.config_file().exists(),
            "config_valid": config_ok,
            "config_error": config.as_ref().err().map(ToString::to_string),
            "pg_port_free": pg_port_free,
            "ui_port_free": ui_port_free,
            "pglite": {
                "version": pglite_version,
                "postgres_version": postgres_version,
                "install_dir": bundle_dir,
                "artifacts_installed": artifacts_installed,
                "embedded_bytes": embedded_bytes,
                "embedded": embedded
                    .iter()
                    .map(|a| serde_json::json!({
                        "name": a.name,
                        "size": a.size,
                        "compressed_size": a.compressed_size,
                    }))
                    .collect::<Vec<_>>(),
                "extract": extract_report.as_ref().map(|r| serde_json::json!({
                    "dir": r.dir,
                    "extracted": r.extracted,
                    "skipped": r.skipped,
                })),
                "extract_error": extract_error,
            },
            "workspaces_dir": paths.workspaces_dir(),
        });
        println!("{}", serde_json::to_string_pretty(&report)?);
        if let Some(err) = &extract_error {
            bail!("failed to extract bundled PGlite artifacts: {err}");
        }
        return Ok(());
    }

    println!(
        "{}  {}",
        bold(&format!("pogdb {}", env!("CARGO_PKG_VERSION"))),
        dim(&format!("PGlite {pglite_version} · PostgreSQL {postgres_version}")),
    );
    println!();
    print_kv("home", &paths.root().display().to_string());
    print_kv(
        "config",
        &format!(
            "{} {}",
            paths.config_file().display(),
            if paths.config_file().exists() {
                if config_ok {
                    accent("ok")
                } else {
                    err_text("invalid")
                }
            } else {
                dim("(defaults)")
            }
        ),
    );
    print_kv("data", &paths.workspaces_dir().display().to_string());
    let pg_port = config.as_ref().map_or(6767, |c| c.server.pg_port);
    let ui_port = config.as_ref().map_or(58008, |c| c.server.ui_port);
    print_kv(
        "ports",
        &format!(
            "pg {pg_port} {}, studio {ui_port} {}",
            if pg_port_free {
                accent("free")
            } else {
                warn_text("in use")
            },
            if ui_port_free {
                accent("free")
            } else {
                warn_text("in use")
            }
        ),
    );
    print_kv(
        "runtime",
        &if artifacts_installed {
            format!("{} {}", accent("installed"), dim(&bundle_dir.display().to_string()))
        } else {
            format!(
                "{} {}",
                warn_text("not extracted"),
                dim(&format!(
                    "run `pogdb doctor --extract` ({} files, {:.1} MB)",
                    embedded.len(),
                    embedded_bytes as f64 / (1024.0 * 1024.0)
                ))
            )
        },
    );
    if let Some(report) = &extract_report {
        if report.extracted.is_empty() {
            print_kv("extract", &dim(&format!("{} files already valid", report.skipped.len())));
        } else {
            print_kv("extract", &format!("{} {}", report.extracted.join(", "), dim(&report.dir.display().to_string())));
        }
    }
    if let Some(err) = &extract_error {
        print_kv("error", &err_text(err));
    }
    if let Err(err) = &config {
        print_kv("config err", &err_text(&err.to_string()));
    }
    if extract_error.is_some() {
        bail!("failed to extract bundled PGlite artifacts");
    }
    Ok(())
}

fn port_is_free(port: u16) -> bool {
    TcpListener::bind(("127.0.0.1", port)).is_ok()
}

fn lan(paths: &PogdbPaths, command: LanCommand) -> Result<()> {
    use serde_json::json;
    let config = Config::load(&paths.config_file())?;
    let url = format!("http://127.0.0.1:{}/api/lan", config.server.ui_port);
    let body = match command {
        LanCommand::On { ip } => json!({"action":"on","ip":ip}),
        LanCommand::Off => json!({"action":"off"}),
        LanCommand::Status => json!({"action":"status"}),
        LanCommand::Pair => json!({"action":"credentials"}),
        LanCommand::Rename { name } => json!({"action":"rename","name":name}),
    };
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout(std::time::Duration::from_secs(5))
        .build();
    let response = if body["action"] == "status" {
        agent.get(&url).call()
    } else {
        agent
            .post(&url)
            .set("Content-Type", "application/json")
            .set("X-Pogdb-Local", "1")
            .send_string(&body.to_string())
    };
    let response = match response {
        Err(ureq::Error::Status(_, r)) => bail!("{}", r.into_string()?),
        other => other.context("Open pogdb first")?,
    };
    let status: serde_json::Value = serde_json::from_str(&response.into_string()?)?;
    let enabled = status["enabled"].as_bool().unwrap_or(false);
    let host = status["host"].as_str().unwrap_or("-");
    println!(
        "{}  {}",
        bold("pogdb lan"),
        if enabled {
            accent("sharing")
        } else {
            dim("private")
        }
    );
    println!();
    print_kv("host", host);
    if enabled {
        let tls = status["tls"].as_bool().unwrap_or(false);
        let pg = status["pg"].as_u64().unwrap_or(6767);
        let ui = status["ui"].as_u64().unwrap_or(58008);
        let ip = status["ip"].as_str().unwrap_or("-");
        let sslmode = if tls { "verify-full" } else { "disable" };

        print_kv("ip", ip);
        print_kv("tls", if tls { "on" } else { "off" });
        print_kv(
            "postgres",
            &accent(&format!("postgresql://postgres@{host}:{pg}/postgres?sslmode={sslmode}")),
        );
        print_kv("studio", &format!("https://{host}:{ui}"));
        if let Some(pw) = status["password"].as_str() {
            print_kv("password", pw);
        }
        if let Some(fp) = status["fingerprint"].as_str() {
            print_kv("sha256", fp);
        }
    }
    if let Some(err) = status["error"].as_str()
        && !err.is_empty()
    {
        print_kv("error", &err_text(err));
    }
    Ok(())
}

fn mount_extensions(vfs: &mut pogdb_vfs::MemVfs, dir: &std::path::Path) -> Result<()> {
    use std::io::Read;
    for file in pogdb_bundle::embedded_artifacts()
        .iter()
        .filter(|f| f.name.ends_with(".tar.gz"))
    {
        let archive = std::fs::File::open(dir.join(&file.name))?;
        let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(archive));
        for entry in tar.entries()? {
            let mut entry = entry?;
            if !entry.header().entry_type().is_file() {
                continue;
            }
            let path = entry.path()?.to_string_lossy().replace('\\', "/");
            if file.name == "postgis.tar.gz" && !matches!(path.as_str(),
                "share/postgresql/extension/postgis.control" |
                "share/postgresql/extension/postgis--3.6.2.sql" |
                "lib/postgresql/postgis-3.so" | "share/proj/proj.db") {
                continue;
            }
            if path.starts_with("include/"){continue}
            anyhow::ensure!(
                !path.contains("..")
                    && (path.starts_with("share/postgresql/extension/")
                        || path.starts_with("share/postgresql/tsearch_data/")
                        || path == "share/proj/proj.db"
                        || path.starts_with("lib/postgresql/")),
                "Unexpected extension path: {path}"
            );
            let mut data = Vec::new();
            entry.read_to_end(&mut data)?;
            vfs.write_file(&format!("/pglite/{path}"), data);
        }
    }
    Ok(())
}

