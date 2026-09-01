//! Install/remove the launchd LaunchAgent that runs `watch` in the background.

use anyhow::{anyhow, bail, Context, Result};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use crate::cli::{ServiceAction, WatchArgs};

const LABEL: &str = "com.litra-studio.autotoggle";

fn home() -> Result<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| anyhow!("HOME is not set"))
}

fn plist_path() -> Result<PathBuf> {
    Ok(home()?.join("Library/LaunchAgents").join(format!("{LABEL}.plist")))
}

fn log_path() -> Result<PathBuf> {
    Ok(home()?.join("Library/Logs/litra-studio.log"))
}

pub fn dispatch(action: ServiceAction, serial: Option<String>) -> Result<()> {
    match action {
        ServiceAction::Install(args) => install(args, serial),
        ServiceAction::Uninstall => uninstall(),
        ServiceAction::Status => status(),
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Build the `watch` argument list that the agent should run.
fn watch_args(args: &WatchArgs, serial: &Option<String>) -> Vec<String> {
    let mut out = vec!["watch".to_string()];
    if let Some(s) = serial {
        out.push("--serial".into());
        out.push(s.clone());
    }
    if let Some(c) = &args.camera {
        out.push("--camera".into());
        out.push(c.clone());
    }
    if let Some(b) = args.brightness {
        out.push("--brightness".into());
        out.push(b.to_string());
    }
    if let Some(t) = args.temperature {
        out.push("--temperature".into());
        out.push(t.to_string());
    }
    out.push("--interval".into());
    out.push(args.interval.to_string());
    if args.no_off {
        out.push("--no-off".into());
    }
    out
}

fn install(args: WatchArgs, serial: Option<String>) -> Result<()> {
    let exe = std::env::current_exe().context("could not determine own executable path")?;
    let plist = plist_path()?;
    let log = log_path()?;

    if let Some(dir) = plist.parent() {
        std::fs::create_dir_all(dir).ok();
    }
    if let Some(dir) = log.parent() {
        std::fs::create_dir_all(dir).ok();
    }

    let mut program_args = vec![exe.to_string_lossy().into_owned()];
    program_args.extend(watch_args(&args, &serial));

    let args_xml: String = program_args
        .iter()
        .map(|a| format!("        <string>{}</string>\n", xml_escape(a)))
        .collect();

    let plist_body = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{label}</string>
    <key>ProgramArguments</key>
    <array>
{args_xml}    </array>
    <key>RunAtLoad</key>
    <true/>
    <key>KeepAlive</key>
    <true/>
    <key>ProcessType</key>
    <string>Background</string>
    <key>StandardOutPath</key>
    <string>{log}</string>
    <key>StandardErrorPath</key>
    <string>{log}</string>
</dict>
</plist>
"#,
        label = LABEL,
        args_xml = args_xml,
        log = xml_escape(&log.to_string_lossy()),
    );

    std::fs::write(&plist, plist_body)
        .with_context(|| format!("writing {}", plist.display()))?;

    // Reload cleanly: unload if already present (silently — it's expected to
    // fail on a first install), then load.
    let _ = Command::new("launchctl")
        .args(["unload", &plist.to_string_lossy()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    launchctl(&["load", "-w", &plist.to_string_lossy()])
        .context("launchctl load failed")?;

    println!("Installed and started the login agent '{LABEL}'.");
    println!("  Executable: {}", exe.display());
    println!("  Plist:      {}", plist.display());
    println!("  Log:        {}", log.display());
    println!("It will now start at login and toggle the light when the webcam turns on.");
    println!("Note: if you move or rebuild the binary to a new path, re-run `service install`.");
    Ok(())
}

fn uninstall() -> Result<()> {
    let plist = plist_path()?;
    if plist.exists() {
        let _ = Command::new("launchctl")
            .args(["unload", "-w", &plist.to_string_lossy()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        std::fs::remove_file(&plist)
            .with_context(|| format!("removing {}", plist.display()))?;
        println!("Removed the login agent '{LABEL}'.");
    } else {
        println!("No login agent installed ({} not found).", plist.display());
    }
    Ok(())
}

fn status() -> Result<()> {
    let plist = plist_path()?;
    println!("Label:     {LABEL}");
    println!("Plist:     {}", plist.display());
    println!("Installed: {}", if plist.exists() { "yes" } else { "no" });

    let out = Command::new("launchctl").arg("list").output();
    let loaded = match out {
        Ok(o) => String::from_utf8_lossy(&o.stdout)
            .lines()
            .any(|l| l.contains(LABEL)),
        Err(_) => false,
    };
    println!("Loaded:    {}", if loaded { "yes (running)" } else { "no" });
    println!("Logs:      {}", log_path()?.display());
    Ok(())
}

fn launchctl(args: &[&str]) -> Result<()> {
    let status = Command::new("launchctl")
        .args(args)
        .status()
        .context("failed to run launchctl")?;
    if !status.success() {
        bail!("launchctl {:?} exited with {}", args, status);
    }
    Ok(())
}
