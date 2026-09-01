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

    // Everything else operates on one open light.
    let litra = Litra::new()?;
    let handle = light::open(&litra, cli.serial.as_deref())?;

    match cli.command {
        Command::On => {
            handle.set_on(true)?;
            println!("Light on.");
        }
        Command::Off => {
            handle.set_on(false)?;
            println!("Light off.");
        }
        Command::Toggle => {
            let now = !handle.is_on()?;
            handle.set_on(now)?;
            println!("Light {}.", if now { "on" } else { "off" });
        }
        Command::Brightness { value, lumen } => {
            if lumen {
                handle.set_brightness_in_lumen(value)?;
                println!("Brightness set to {value} lumen.");
            } else {
                light::set_brightness_percent(&handle, value)?;
                println!("Brightness set to {}%.", value.min(100));
            }
        }
        Command::Temperature { kelvin } => {
            handle.set_temperature_in_kelvin(kelvin)?;
            println!("Color temperature set to {kelvin}K.");
        }
        Command::Status => print_status(&handle)?,
        Command::Watch(_) | Command::Service { .. } | Command::Devices => unreachable!(),
    }

    Ok(())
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
                let selected = serial.map_or(false, |s| s == sn);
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
