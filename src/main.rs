mod camera;
mod cli;
mod light;
mod service;
mod watch;

use anyhow::Result;
use clap::Parser;
use litra::Litra;

use cli::{Cli, Command};
use watch::WatchConfig;

fn main() {
    if let Err(e) = run(parse_cli()) {
        eprintln!("Error: {e:#}");
        std::process::exit(1);
    }
}

/// Support convenience symlinks: invoking the binary as `lon`, `loff` or `lst`
/// is a shortcut for the `on`, `off` and `status` subcommands. Any extra
/// arguments (e.g. `lon --serial ABC`) are preserved.
fn parse_cli() -> Cli {
    let mut args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    let alias = args
        .first()
        .and_then(|a| std::path::Path::new(a).file_name())
        .and_then(|n| n.to_str())
        .and_then(|name| match name {
            "lon" => Some("on"),
            "loff" => Some("off"),
            "lst" => Some("status"),
            _ => None,
        });
    if let Some(subcommand) = alias {
        args.insert(1, subcommand.into());
    }
    Cli::parse_from(args)
}

fn run(cli: Cli) -> Result<()> {

    // Commands that don't open a single light directly.
    match cli.command {
        Command::Watch(args) => {
            return watch::run(WatchConfig {
                serial: cli.serial,
                camera_filter: args.camera,
                brightness: args.brightness,
                temperature: args.temperature,
                interval_ms: args.interval,
                auto_off: !args.no_off,
            });
        }
        Command::Service { action } => {
            return service::dispatch(action, cli.serial);
        }
        Command::Devices => {
            return show_devices(cli.serial.as_deref());
        }
        _ => {}
    }

    // Everything else operates on the open lights. With no --serial this is
    // every connected light; with --serial it's the single matching one.
    let litra = Litra::new()?;
    let handles = light::open_all(&litra, cli.serial.as_deref());
    if handles.is_empty() {
        return Err(no_light_error(cli.serial.as_deref()));
    }

    match cli.command {
        Command::On => {
            for handle in &handles {
                handle.set_on(true)?;
            }
            println!("{}", lights_msg(&handles, "on"));
        }
        Command::Off => {
            for handle in &handles {
                handle.set_on(false)?;
            }
            println!("{}", lights_msg(&handles, "off"));
        }
        Command::Toggle => {
            for handle in &handles {
                let now = !handle.is_on()?;
                handle.set_on(now)?;
                println!("Light {}.", if now { "on" } else { "off" });
            }
        }
        Command::Brightness { value, lumen } => {
            for handle in &handles {
                if lumen {
                    handle.set_brightness_in_lumen(value)?;
                } else {
                    light::set_brightness_percent(handle, value)?;
                }
            }
            if lumen {
                println!("Brightness set to {value} lumen.");
            } else {
                println!("Brightness set to {}%.", value.min(100));
            }
        }
        Command::Temperature { kelvin } => {
            for handle in &handles {
                handle.set_temperature_in_kelvin(kelvin)?;
            }
            println!("Color temperature set to {kelvin}K.");
        }
        Command::Status => {
            for (i, handle) in handles.iter().enumerate() {
                if i > 0 {
                    println!();
                }
                print_status(handle)?;
            }
        }
        Command::Watch(_) | Command::Service { .. } | Command::Devices => unreachable!(),
    }

    Ok(())
}

/// Concise confirmation line that reads naturally for one or several lights.
fn lights_msg(handles: &[litra::DeviceHandle], state: &str) -> String {
    if handles.len() == 1 {
        format!("Light {state}.")
    } else {
        format!("{} lights {state}.", handles.len())
    }
}

/// The error shown when no light matched the selection.
fn no_light_error(serial: Option<&str>) -> anyhow::Error {
    match serial {
        Some(want) => anyhow::anyhow!(
            "No Litra light with serial '{want}' found. Run `litra-studio devices` to list them."
        ),
        None => anyhow::anyhow!(
            "No Litra light found. Is it plugged in? Run `litra-studio devices` to check."
        ),
    }
}

fn print_status(handle: &litra::DeviceHandle) -> Result<()> {
    let on = handle.is_on()?;
    println!("Device:      {}", handle.device_type());
    if let Ok(Some(sn)) = handle.serial_number() {
        println!("Serial:      {sn}");
    }
    println!("Power:       {}", if on { "on" } else { "off" });
    if let Ok(lumen) = handle.brightness_in_lumen() {
        println!(
            "Brightness:  {lumen} lumen (~{}%)",
            light::brightness_to_percent(handle, lumen)
        );
    }
    if let Ok(k) = handle.temperature_in_kelvin() {
        println!("Temperature: {k}K");
    }
    Ok(())
}

fn show_devices(serial: Option<&str>) -> Result<()> {
    println!("Litra lights:");
    let litra = Litra::new()?;
    let mut found = false;
    for device in litra.get_connected_devices() {
        found = true;
        let kind = device.device_type();
        match device.open(&litra) {
            Ok(handle) => {
                let sn = handle.serial_number().ok().flatten().unwrap_or_default();
                let selected = serial.is_some_and(|s| s == sn);
                let on = handle
                    .is_on()
                    .map(|b| if b { "on" } else { "off" })
                    .unwrap_or("?");
                println!(
                    "  - {kind}  serial={sn}  ({on}){}",
                    if selected { "  <- selected" } else { "" }
                );
            }
            Err(e) => println!("  - {kind}  (could not open: {e})"),
        }
    }
    if !found {
        println!("  (none found)");
    }

    println!("\nCameras:");
    let cams = camera::list_cameras();
    if cams.is_empty() {
        println!("  (none found)");
    }
    for cam in cams {
        println!(
            "  - {}{}",
            if cam.name.is_empty() {
                "<unnamed>"
            } else {
                &cam.name
            },
            if cam.running { "  [RUNNING]" } else { "" }
        );
    }
    Ok(())
}
