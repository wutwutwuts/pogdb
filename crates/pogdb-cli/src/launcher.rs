//! Interactive menu for a no-argument launch. The database is already serving.
use crate::commands::{api_get, require_daemon};
use anyhow::{Context, Result, ensure};
use pogdb_core::Config;
use serde_json::{Value, json};
use std::io::{self, Write};

fn ask(prompt: &str) -> Result<String> {
    print!("{prompt} ");
    io::stdout().flush()?;
    let mut input = String::new();
    ensure!(io::stdin().read_line(&mut input)? != 0, "Input closed");
    Ok(input.trim().to_owned())
}

#[cfg(windows)]
fn password() -> Result<String> {
    use std::io::IsTerminal;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::Console::{ENABLE_ECHO_INPUT, GetConsoleMode, SetConsoleMode};
    let stdin = io::stdin();
    let handle = stdin.as_raw_handle();
    let mut mode = 0;
    let console = stdin.is_terminal();
    // SAFETY: stdin owns this handle throughout the prompt. Fail closed when
    // echo cannot be disabled and restore the original mode even on read error.
    if console {
        unsafe {
            ensure!(
                GetConsoleMode(handle, &mut mode) != 0
                    && SetConsoleMode(handle, mode & !ENABLE_ECHO_INPUT) != 0,
                "Cannot hide password"
            );
        }
    }
    let result = ask("Password (hidden, Enter to generate):");
    if console {
        unsafe {
            ensure!(
                SetConsoleMode(handle, mode) != 0,
                "Cannot restore console mode"
            );
        }
        println!();
    }
    result
}

fn choose(title: &str, options: &[Value], preferred: &str) -> Result<String> {
    ensure!(!options.is_empty(), "No {title} available");
    let default = options.iter().position(|v| v == preferred).unwrap_or(0);
    for (i, v) in options.iter().enumerate() {
        println!("  {}. {}", i + 1, v.as_str().unwrap_or_default());
    }
    let answer = ask(&format!("{title} [{}]:", default + 1))?;
    let index = if answer.is_empty() {
        default + 1
    } else {
        answer.parse()?
    };
    options
        .get(index.wrapping_sub(1))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .context("Invalid selection")
}

fn share(config: &Config, paths: &pogdb_core::PogdbPaths) -> Result<()> {
    let status = require_daemon(config, "manage", &json!({"action":"status"}), 5)?;
    let workspace = choose(
        "Workspace",
        status["workspaces"]
            .as_array()
            .context("Missing workspaces")?,
        status["workspace"].as_str().unwrap_or_default(),
    )?;
    let lan = api_get(config, "lan")?.context("Cannot read LAN settings")?;
    ensure!(lan["enabled"] != true, "Stop sharing first");
    ensure!(
        lan["revision"] == status["revision"],
        "Workspace changed. Choose again."
    );
    let addresses = lan["addresses"].as_array().context("Network unavailable")?;
    ensure!(!addresses.is_empty(), "Connect to a private network first");
    let saved = pogdb_lan::profile::defaults(&paths.workspaces_dir().join(&workspace));
    let user = saved["user"].as_str().unwrap_or("postgres");
    let ip = saved["ip"].as_str().unwrap_or_default();
    let tls = saved["tls"]
        .as_bool()
        .or_else(|| lan["default_tls"].as_bool())
        .unwrap_or(true);
    let mut reuse = saved["remember"] == true;
    let mut edit = !addresses.iter().any(|v| v == ip);
    if !edit {
        println!(
            "  {workspace} / main  |  {ip}  |  {user}  |  PostgreSQL TLS {}  |  {} password",
            if tls { "on" } else { "off" },
            if reuse { "saved" } else { "new" }
        );
        match ask("[Enter] Share with these settings   [E] Edit   [C] Cancel")?
            .to_ascii_lowercase()
            .as_str()
        {
            "" => (),
            "e" => edit = true,
            _ => return Ok(()),
        }
    }
    let mut body =
        json!({"action":"on","ip":ip,"user":user,"tls":tls,"reuse":reuse,"remember":reuse});
    if edit {
        body["ip"] = choose("Private IPv4 address", addresses, ip)?.into();
        let login = ask(&format!("Username [{user}]:"))?;
        if !login.is_empty() {
            body["user"] = login.into();
        }
        let answer = ask(&format!(
            "Require PostgreSQL TLS? [{}]",
            if tls { "Y/n" } else { "y/N" }
        ))?;
        body["tls"] = match answer.to_ascii_lowercase().as_str() {
            "" => tls,
            "y" => true,
            "n" => false,
            _ => anyhow::bail!("Enter Y or N"),
        }
        .into();
        if body["tls"] == false {
            println!("Warning: PostgreSQL passwords and queries will be unencrypted.");
        }
        reuse = reuse && body["user"] == user && ask("Reuse saved password? [Y/n]")?.is_empty();
        body["reuse"] = reuse.into();
        #[cfg(windows)]
        if !reuse {
            body["password"] = password()?.into();
        }
        body["remember"] = (reuse
            || (cfg!(windows)
                && ask("Remember password for this Windows user? [y/N]")?
                    .eq_ignore_ascii_case("y")))
        .into();
        if !ask(&format!(
            "Share {workspace} / main on {}? [y/N]",
            body["ip"].as_str().unwrap()
        ))?
        .eq_ignore_ascii_case("y")
        {
            return Ok(());
        }
    }
    let selected = if status["workspace"] == workspace && status["branch"] == "main" {
        status
    } else {
        require_daemon(
            config,
            "manage",
            &json!({"action":"open","name":workspace,"revision":status["revision"]}),
            60,
        )?
    };
    body["revision"] = selected["revision"].clone();
    let info = require_daemon(config, "lan", &body, 15)?;
    println!(
        "Sharing {workspace} / main as {}",
        info["user"].as_str().unwrap_or_default()
    );
    for key in ["host", "ip"] {
        println!(
            "  https://{}:{}",
            info[key].as_str().unwrap_or_default(),
            info["ui"]
        );
    }
    Ok(())
}

pub fn run(config: Config, paths: pogdb_core::PogdbPaths) {
    loop {
        let Ok(choice) = ask(
            "\n[1 / Enter] Local only   [2 / L] Share LAN   [P] Show password   [S] Stop sharing\n>",
        ) else {
            break;
        };
        let result = match choice.to_ascii_lowercase().as_str() {
            "l" | "2" => share(&config, &paths),
            "p" => require_daemon(&config, "lan", &json!({"action":"credentials"}), 5).map(|v| {
                println!(
                    "User: {}   Password: {}",
                    v["user"].as_str().unwrap_or_default(),
                    v["password"].as_str().unwrap_or_default()
                );
            }),
            "s" | "1" | "" => require_daemon(&config, "lan", &json!({"action":"off"}), 5)
                .map(|_| println!("Local only. Press L to share later.")),
            _ => continue,
        };
        if let Err(error) = result {
            eprintln!("{error:#}");
        }
    }
}
