//! Foreground watcher that makes the light follow the webcam.

use anyhow::{anyhow, Result};
use litra::Litra;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crate::{camera, light};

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
    let filter = cfg.camera_filter.clone();

    // Initial sync: if a call is already in progress when we start, turn the
    // light on now. We never force the light off at startup — only genuine
    // camera-off transitions do that.
    let mut last = camera::any_running(filter.as_deref());
    if last {
        match apply(&cfg, true) {
            Ok(()) => println!("camera already on -> light on"),
            Err(e) => eprintln!("camera on, but turning light on failed: {e}"),
        }
    }

    while running.load(Ordering::SeqCst) {
        std::thread::sleep(interval);
        let cam_on = camera::any_running(filter.as_deref());
        if cam_on != last {
            if cam_on {
                match apply(&cfg, true) {
                    Ok(()) => println!("camera on  -> light on"),
                    Err(e) => eprintln!("camera on, but turning light on failed: {e}"),
                }
            } else if cfg.auto_off {
                match apply(&cfg, false) {
                    Ok(()) => println!("camera off -> light off"),
                    Err(e) => eprintln!("camera off, but turning light off failed: {e}"),
                }
            } else {
                println!("camera off (leaving light as-is)");
            }
            last = cam_on;
        }
    }

    println!("\nlitra-studio: stopped watching.");
    Ok(())
}

/// Open the lights fresh on each transition so the watcher tolerates a light
/// being unplugged and reconnected while running. Drives every connected light
/// (or the one matching `serial`) so multiple lights follow the webcam together.
fn apply(cfg: &WatchConfig, on: bool) -> Result<()> {
    let litra = Litra::new()?;
    let handles = light::open_all(&litra, cfg.serial.as_deref());
    if handles.is_empty() {
        return Err(anyhow!("no Litra light found"));
    }
    for handle in &handles {
        handle.set_on(on)?;
        if on {
            if let Some(b) = cfg.brightness {
                light::set_brightness_percent(handle, b)?;
            }
            if let Some(t) = cfg.temperature {
                handle.set_temperature_in_kelvin(t)?;
            }
        }
    }
    Ok(())
}
