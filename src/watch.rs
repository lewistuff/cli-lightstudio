//! Foreground watcher that makes the light follow the webcam.

use anyhow::Result;
use litra::Litra;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::{camera, light};

/// Never re-scan connected lights faster than this, even on a fast poll
/// interval — opening HID devices to read their serials has a small cost and
/// there's no benefit to doing it many times a second.
const LIGHT_SCAN_FLOOR: Duration = Duration::from_secs(2);

pub struct WatchConfig {
    pub serial: Option<String>,
    pub camera_filter: Option<String>,
    pub brightness: Option<u16>,
    pub temperature: Option<u16>,
    pub interval_ms: u64,
    /// Turn the light off when the camera stops.
    pub auto_off: bool,
}

pub fn run(cfg: WatchConfig) -> Result<()> {
    let running = Arc::new(AtomicBool::new(true));
    {
        let r = running.clone();
        ctrlc::set_handler(move || r.store(false, Ordering::SeqCst))
            .expect("failed to install Ctrl-C handler");
    }

    let scope = cfg
        .camera_filter
        .as_deref()
        .map(|c| format!(" matching \"{c}\""))
        .unwrap_or_default();
    println!(
        "litra-studio: watching webcam{scope}; the light will follow. Poll {}ms. Ctrl-C to stop.",
        cfg.interval_ms
    );

    let interval = Duration::from_millis(cfg.interval_ms.max(100));
    let scan_every = interval.max(LIGHT_SCAN_FLOOR);
    let filter = cfg.camera_filter.clone();

    // The camera state we've successfully reflected onto the light(s). `None`
    // means we haven't driven anything yet (startup). We only advance this once
    // an apply actually reaches a light, so if the camera turns on before the
    // light is plugged in (e.g. just moved desks / woke from sleep) we keep
    // retrying every poll instead of assuming the job is done.
    let mut applied: Option<bool> = None;
    // Serials connected as of the last scan, so we can spot a light that gets
    // plugged in while the camera is already running and sync it on the spot.
    let mut seen: HashSet<String> = HashSet::new();
    let mut last_scan = Instant::now();
    let mut warned_no_light = false;

    while running.load(Ordering::SeqCst) {
        let cam_on = camera::any_running(filter.as_deref());

        if Some(cam_on) != applied {
            // Camera state differs from what the light reflects: (re)sync all lights.
            if cam_on {
                match apply(&cfg, true, None) {
                    Ok((0, _)) => {
                        // Camera is on but no light is connected yet — hold
                        // `applied` so we retry until one appears.
                        if !warned_no_light {
                            println!("camera on, waiting for a light to connect...");
                            warned_no_light = true;
                        }
                    }
                    Ok((_, serials)) => {
                        println!(
                            "camera {} -> light on",
                            if applied.is_none() { "already on" } else { "on " }
                        );
                        seen = serials;
                        applied = Some(true);
                        warned_no_light = false;
                    }
                    Err(e) => eprintln!("camera on, but turning light on failed: {e}"),
                }
            } else {
                // Camera off. Only force the light off on a genuine on->off
                // transition; never at startup (applied == None).
                if applied == Some(true) {
                    if cfg.auto_off {
                        match apply(&cfg, false, None) {
                            Ok(_) => println!("camera off -> light off"),
                            Err(e) => eprintln!("camera off, but turning light off failed: {e}"),
                        }
                    } else {
                        println!("camera off (leaving light as-is)");
                    }
                }
                seen = light::connected_serials(cfg.serial.as_deref());
                applied = Some(false);
                warned_no_light = false;
            }
        } else if last_scan.elapsed() >= scan_every {
            // Camera state is already reflected. Watch for a newly plugged-in
            // light and, if the camera is on, bring it on to match. We only
            // drive lights that just appeared, so manual on/off between events
            // is left untouched.
            last_scan = Instant::now();
            let current = light::connected_serials(cfg.serial.as_deref());
            if cam_on {
                let fresh: HashSet<String> = current.difference(&seen).cloned().collect();
                if !fresh.is_empty() {
                    match apply(&cfg, true, Some(&fresh)) {
                        Ok((n, _)) if n > 0 => println!("new light connected -> light on"),
                        Ok(_) => {}
                        Err(e) => eprintln!("new light connected, but turning it on failed: {e}"),
                    }
                }
            }
            seen = current;
        }

        std::thread::sleep(interval);
    }

    println!("\nlitra-studio: stopped watching.");
    Ok(())
}

/// Open the lights fresh on each call so the watcher tolerates a light being
/// unplugged and reconnected while running. Drives every connected light (or the
/// one matching `cfg.serial`); with `only` set, restricts to those serials —
/// used to sync just a light that was hot-plugged. Returns how many lights were
/// driven and the serials among them (a light may not report a serial), so the
/// caller can tell "nothing there yet" from "done" and track the connected set.
fn apply(
    cfg: &WatchConfig,
    on: bool,
    only: Option<&HashSet<String>>,
) -> Result<(usize, HashSet<String>)> {
    let litra = Litra::new()?;
    let handles = light::open_all(&litra, cfg.serial.as_deref());
    let mut count = 0usize;
    let mut serials = HashSet::new();
    for handle in &handles {
        let sn = handle.serial_number().ok().flatten();
        if let Some(only) = only {
            match &sn {
                Some(s) if only.contains(s) => {}
                _ => continue,
            }
        }
        handle.set_on(on)?;
        if on {
            if let Some(b) = cfg.brightness {
                light::set_brightness_percent(handle, b)?;
            }
            if let Some(t) = cfg.temperature {
                handle.set_temperature_in_kelvin(t)?;
            }
        }
        count += 1;
        if let Some(s) = sn {
            serials.insert(s);
        }
    }
    Ok((count, serials))
}
