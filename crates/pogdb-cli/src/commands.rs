//! Workspace, SQL, logs, link, and status CLI commands.

use std::io::{self, Write};
use std::process::Command as ProcessCommand;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use pogdb_core::{Config, PogdbPaths};
use pogdb_workspace as ws;
use serde_json::{Value, json};

use crate::{accent, bold, dim, err_text, print_kv, warn_text};

fn agent(timeout_secs: u64) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .redirects(0)
        .timeout(Duration::from_secs(timeout_secs))
        .build()
}

pub(super) fn api_get(config: &Config, path: &str) -> Result<Option<Value>> {
    let url = format!("http://127.0.0.1:{}/api/{path}", config.server.ui_port);
    match agent(3).get(&url).call() {
        Ok(resp) => Ok(Some(serde_json::from_str(&resp.into_string()?)?)),
        Err(ureq::Error::Transport(_)) => Ok(None),
        Err(ureq::Error::Status(_, resp)) => {
            bail!(
                "{}",
                resp.into_string()
                    .unwrap_or_else(|_| "request failed".into())
            )
        }
    }
}

fn api_post(config: &Config, path: &str, body: &Value, timeout_secs: u64) -> Result<Option<Value>> {
    let url = format!("http://127.0.0.1:{}/api/{path}", config.server.ui_port);
    match agent(timeout_secs)
        .post(&url)
        .set("Content-Type", "application/json")
        .set("X-Pogdb-Local", "1")
        .send_string(&body.to_string())
    {
        Ok(resp) => Ok(Some(serde_json::from_str(&resp.into_string()?)?)),
        Err(ureq::Error::Transport(_)) => Ok(None),
        Err(ureq::Error::Status(_, resp)) => {
            bail!(
                "{}",
                resp.into_string()
                    .unwrap_or_else(|_| "request failed".into())
            )
        }
    }
}

pub(super) fn require_daemon(
    config: &Config,
    path: &str,
    body: &Value,
    timeout_secs: u64,
) -> Result<Value> {
    api_post(config, path, body, timeout_secs)?
        .context("pogdb is not running. Start it with `pogdb` or `pogdb up`.")
}

fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

pub fn status(paths: &PogdbPaths, json_out: bool) -> Result<()> {
    let config = Config::load(&paths.config_file())?;
    let health = api_get(&config, "health")?;
    let manage = if health.is_some() {
        api_post(&config, "manage", &json!({"action":"status"}), 3)?
    } else {
        None
    };
    let workspaces = ws::list_clusters(&paths.workspaces_dir())?;

    if json_out {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "running": health.is_some(),
                "pg_port": config.server.pg_port,
                "ui_port": config.server.ui_port,
                "workspace": manage.as_ref().and_then(|m| m["workspace"].as_str()),
                "branch": manage.as_ref().and_then(|m| m["branch"].as_str()),
                "workspaces": workspaces,
                "health": health,
            }))?
        );
        return Ok(());
    }

    let state = if health.is_some() {
        accent("running")
    } else {
        dim("stopped")
    };
    println!(
        "{}  {state}",
        bold(&format!("pogdb {}", env!("CARGO_PKG_VERSION")))
    );
    println!();
    if let Some(m) = &manage {
        let active_ws = m["workspace"].as_str().unwrap_or("default");
        let active_br = m["branch"].as_str().unwrap_or("main");
        print_kv("workspace", &format!("{active_ws} ({active_br})"));
        print_kv(
            "postgres",
            &accent(&ws::local_url(
                "127.0.0.1",
                config.server.pg_port,
                active_ws,
            )),
        );
        print_kv(
            "studio",
            &format!("http://127.0.0.1:{}", config.server.ui_port),
        );
    } else {
        print_kv(
            "ports",
            &format!(
                "pg {}, studio {}",
                config.server.pg_port, config.server.ui_port
            ),
        );
    }
    print_kv(
        "saved",
        &if workspaces.is_empty() {
            dim("none yet").to_string()
        } else {
            workspaces.join(", ")
        },
    );
    Ok(())
}

pub fn ls(paths: &PogdbPaths) -> Result<()> {
    let config = Config::load(&paths.config_file())?;
    let active = api_post(&config, "manage", &json!({"action":"status"}), 3)
        .ok()
        .flatten();
    let active_ws = active.as_ref().and_then(|m| m["workspace"].as_str());
    let active_br = active
        .as_ref()
        .and_then(|m| m["branch"].as_str())
        .unwrap_or("main");
    let items = ws::list_clusters(&paths.workspaces_dir())?;
    if items.is_empty() {
        println!("{}", dim("No saved workspaces yet."));
        return Ok(());
    }
    println!("{}", bold("Workspaces"));
    println!();
    for name in items {
        let dir = ws::workspace_dir(paths, &name);
        let size = format_bytes(ws::cluster_bytes(&dir));
        let branches = ws::list_clusters(&dir.join("branches"))?;
        let is_active = active_ws == Some(name.as_str());
        let marker = if is_active { accent("*") } else { " ".into() };
        let branch_note = if is_active {
            dim(&format!("  [{active_br}]"))
        } else if !branches.is_empty() {
            dim(&format!("  +{} branch(es)", branches.len()))
        } else {
            String::new()
        };
        println!("  {marker} {:<20} {}{branch_note}", name, dim(&size));
    }
    Ok(())
}

pub fn url(paths: &PogdbPaths, name: &str, branch: Option<&str>, shadow: bool) -> Result<()> {
    let config = Config::load(&paths.config_file())?;
    let name = ws::validate_label(name)?;
    let db = if shadow {
        format!("{name}_shadow")
    } else if let Some(b) = branch {
        let b = ws::validate_label(b)?;
        format!("{name}~{b}")
    } else {
        name
    };
    println!("{}", ws::local_url("127.0.0.1", config.server.pg_port, &db));
    Ok(())
}

pub fn link(name: Option<String>) -> Result<()> {
    let cwd = std::env::current_dir()?;
    let workspace = match name {
        Some(n) => ws::validate_label(&n)?,
        None => {
            let folder = cwd
                .file_name()
                .map(|n| n.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_else(|| "default".into());
            let sanitized: String = folder
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                        c
                    } else {
                        '-'
                    }
                })
                .take(48)
                .collect();
            let sanitized = sanitized.trim_matches('-');
            ws::validate_label(if sanitized.is_empty() {
                "default"
            } else {
                sanitized
            })?
        }
    };
    let link = ws::ProjectLink {
        workspace: workspace.clone(),
        branch: "main".into(),
    };
    let path = link.save(&cwd)?;
    print_kv(
        "linked",
        &format!(
            "{}  {}",
            accent(&workspace),
            dim(&path.display().to_string())
        ),
    );
    Ok(())
}

pub fn create(
    paths: &PogdbPaths,
    name: &str,
    from_snapshot: Option<&str>,
    from_branch: Option<&str>,
) -> Result<()> {
    let config = Config::load(&paths.config_file())?;
    let name = ws::validate_label(name)?;
    ensure!(name != "postgres", "postgres is an alias for default");
    if let Some(label) = from_snapshot {
        let label = ws::validate_label(label)?;
        let src = ws::snapshot_dir(paths, "default", "main", &label);
        ws::copy_cluster(&src, &ws::workspace_dir(paths, &name))?;
        print_kv(
            "created",
            &format!(
                "{}  {}",
                accent(&name),
                dim(&format!("from snapshot {label}"))
            ),
        );
        return Ok(());
    }
    if let Some(branch) = from_branch {
        let branch = ws::validate_label(branch)?;
        let src = ws::branch_dir(paths, "default", &branch);
        ws::copy_cluster(&src, &ws::workspace_dir(paths, &name))?;
        print_kv(
            "created",
            &format!(
                "{}  {}",
                accent(&name),
                dim(&format!("from branch {branch}"))
            ),
        );
        return Ok(());
    }
    require_daemon(
        &config,
        "manage",
        &json!({"action":"create","name":name}),
        60,
    )?;
    print_kv("created", &accent(&name));
    Ok(())
}

pub fn snapshot(paths: &PogdbPaths, name: &str, label: Option<&str>) -> Result<()> {
    let config = Config::load(&paths.config_file())?;
    let name = ws::validate_label(name)?;
    let snap = match label {
        Some(l) => ws::validate_label(l)?,
        None => ws::timestamp_label("snap"),
    };
    if let Some(active) = api_post(&config, "manage", &json!({"action":"status"}), 3)?
        && active["workspace"].as_str() == Some(name.as_str())
    {
        require_daemon(
            &config,
            "manage",
            &json!({"action":"snapshot","name":snap}),
            30,
        )?;
    } else {
        let src = ws::ensure_workspace_exists(paths, &name)?;
        let dst = ws::snapshot_dir(paths, &name, "main", &snap);
        ws::copy_cluster(&src, &dst)?;
    }
    print_kv("snapshot", &format!("{}  {}", accent(&snap), dim(&name)));
    Ok(())
}

pub fn restore(paths: &PogdbPaths, name: &str, label: &str) -> Result<()> {
    let config = Config::load(&paths.config_file())?;
    let name = ws::validate_label(name)?;
    let label = ws::validate_label(label)?;
    require_daemon(
        &config,
        "manage",
        &json!({"action":"restore","workspace":name,"name":label}),
        60,
    )?;
    print_kv("restored", &format!("{}  {}", accent(&label), dim(&name)));
    Ok(())
}

pub fn branch(paths: &PogdbPaths, name: &str, branch: &str, from: Option<&str>) -> Result<()> {
    let config = Config::load(&paths.config_file())?;
    let name = ws::validate_label(name)?;
    let branch = ws::validate_label(branch)?;
    ensure!(branch != "main", "Reserved branch name");
    if let Some(src_branch) = from {
        let src_branch = ws::validate_label(src_branch)?;
        let src = ws::branch_dir(paths, &name, &src_branch);
        let dst = ws::branch_dir(paths, &name, &branch);
        ws::copy_cluster(&src, &dst)?;
    } else if let Some(active) = api_post(&config, "manage", &json!({"action":"status"}), 3)?
        && active["workspace"].as_str() == Some(name.as_str())
    {
        require_daemon(
            &config,
            "manage",
            &json!({"action":"branch","name":branch}),
            30,
        )?;
    } else {
        let src = ws::ensure_workspace_exists(paths, &name)?;
        let dst = ws::branch_dir(paths, &name, &branch);
        ws::copy_cluster(&src, &dst)?;
    }
    print_kv("branch", &format!("{name}/{}", accent(&branch)));
    Ok(())
}

pub fn reset(paths: &PogdbPaths, name: &str, hard: bool) -> Result<()> {
    let config = Config::load(&paths.config_file())?;
    let name = ws::validate_label(name)?;
    require_daemon(
        &config,
        "manage",
        &json!({"action":"reset","workspace":name,"hard":hard}),
        60,
    )?;
    let mode = if hard {
        "hard reset"
    } else {
        "reset (safety snapshot saved)"
    };
    print_kv("reset", &format!("{}  {}", accent(&name), dim(mode)));
    Ok(())
}

pub fn rm(paths: &PogdbPaths, name: &str, force: bool) -> Result<()> {
    let config = Config::load(&paths.config_file())?;
    let name = ws::validate_label(name)?;
    ensure!(name != "default", "Cannot delete the default workspace");
    if !force {
        print!("Delete workspace `{name}` and all its branches/snapshots? [y/N] ");
        io::stdout().flush()?;
        let mut answer = String::new();
        io::stdin().read_line(&mut answer)?;
        if !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
            println!("{}", dim("Cancelled."));
            return Ok(());
        }
    }
    if api_post(
        &config,
        "manage",
        &json!({"action":"remove","name":name}),
        15,
    )?
    .is_none()
    {
        ws::remove_workspace(paths, &name)?;
    }
    print_kv("removed", &warn_text(&name));
    Ok(())
}

pub fn sql(
    paths: &PogdbPaths,
    name: &str,
    query: Option<String>,
    file: Option<String>,
) -> Result<()> {
    let config = Config::load(&paths.config_file())?;
    let text = match (query, file) {
        (Some(q), None) => q,
        (None, Some(path)) => std::fs::read_to_string(&path)
            .with_context(|| format!("failed to read SQL file {path}"))?,
        (None, None) => {
            use std::io::Read;
            let mut buf = String::new();
            io::stdin().read_to_string(&mut buf)?;
            buf
        }
        (Some(_), Some(_)) => bail!("Pass either a query string or --file, not both"),
    };
    let status = require_daemon(&config, "manage", &json!({"action":"status"}), 3)?;
    let revision = status["revision"].as_u64();
    let result = require_daemon(
        &config,
        "query",
        &json!({"sql": text, "workspace": name, "revision": revision}),
        60,
    )?;
    print_query_result(&result);
    Ok(())
}

pub fn shell(paths: &PogdbPaths, name: &str) -> Result<()> {
    let config = Config::load(&paths.config_file())?;
    let status = require_daemon(&config, "manage", &json!({"action":"status"}), 3)?;
    let revision = status["revision"].as_u64();
    println!(
        "{}  {}",
        bold("pogdb sql"),
        dim(&format!("{} · type \\q to exit", name))
    );
    let stdin = io::stdin();
    let mut line = String::new();
    loop {
        print!("{} ", accent("sql>"));
        io::stdout().flush()?;
        line.clear();
        if stdin.read_line(&mut line)? == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if matches!(trimmed, "\\q" | "exit" | "quit") {
            break;
        }
        match require_daemon(
            &config,
            "query",
            &json!({"sql": trimmed, "workspace": name, "revision": revision}),
            60,
        ) {
            Ok(result) => print_query_result(&result),
            Err(err) => eprintln!("{}", err_text(&format!("{err:#}"))),
        }
    }
    Ok(())
}

fn print_query_result(result: &Value) {
    let columns = result["columns"].as_array().cloned().unwrap_or_default();
    let rows = result["rows"].as_array().cloned().unwrap_or_default();
    if !columns.is_empty() {
        let header: Vec<&str> = columns.iter().map(|c| c.as_str().unwrap_or("")).collect();
        println!("{}", bold(&header.join(" | ")));
        for row in &rows {
            if let Some(vals) = row.as_array() {
                let cells: Vec<String> = vals
                    .iter()
                    .map(|v| match v {
                        Value::Null => "NULL".into(),
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    })
                    .collect();
                println!("{}", cells.join(" | "));
            }
        }
    }
    if let Some(cmds) = result["commands"].as_array() {
        let summary: Vec<&str> = cmds.iter().filter_map(Value::as_str).collect();
        if !summary.is_empty() {
            println!("{}", dim(&summary.join(" · ")));
        }
    }
}

pub fn logs(paths: &PogdbPaths, follow: bool) -> Result<()> {
    let config = Config::load(&paths.config_file())?;
    let mut seen = 0usize;
    loop {
        let data = require_daemon(&config, "manage", &json!({"action":"logs"}), 5)?;
        if let Some(items) = data.as_array() {
            if items.len() < seen {
                seen = 0;
            }
            for item in items.iter().skip(seen) {
                if let Some(text) = item.as_str() {
                    println!("{text}");
                } else {
                    println!("{item}");
                }
            }
            seen = items.len();
        } else {
            println!("{data}");
        }
        if !follow {
            break;
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    Ok(())
}

pub fn run_with_env(paths: &PogdbPaths, name: Option<String>, command: &[String]) -> Result<()> {
    let config = Config::load(&paths.config_file())?;
    let workspace = match name {
        Some(n) => ws::validate_label(&n)?,
        None => ws::ProjectLink::load(&std::env::current_dir()?)?
            .map(|l| l.workspace)
            .unwrap_or_else(|| "default".into()),
    };
    let db_url = ws::local_url("127.0.0.1", config.server.pg_port, &workspace);
    let (program, args) = command.split_first().context("Missing command to run")?;
    let status = ProcessCommand::new(program)
        .args(args)
        .env("DATABASE_URL", &db_url)
        .env("POGDB_WORKSPACE", &workspace)
        .status()
        .with_context(|| format!("failed to execute `{program}`"))?;
    if !status.success() {
        std::process::exit(status.code().unwrap_or(1));
    }
    Ok(())
}
