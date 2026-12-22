//! Event-driven watcher that makes Litra lights follow the webcam.
//!
//! Blocks inside `CFRunLoopRun()` with zero polling:
//! - Camera start/stop & plug/unplug arrive via CoreMediaIO property listeners.
//! - Litra hot-plug/unplug arrive via a persistent `IOHIDManager` filtered to
//!   Logitech Litra VID/PID/UsagePage.
//! - Every callback runs inside an Objective-C autorelease pool so memory stays
//!   flat indefinitely.

use anyhow::{bail, Result};
use core::ffi::c_void;
use std::collections::HashMap;
use std::io::Write;
use std::ptr::null;

use crate::camera::{self, CameraWatcher};
use crate::cf::{
    self, CFRelease, CFRetain, CFRunLoopAddSource, CFRunLoopGetCurrent, CFRunLoopRemoveSource,
    CFRunLoopRun, CFRunLoopRunInMode, CFRunLoopSourceContext, CFRunLoopSourceCreate,
    CFRunLoopSourceInvalidate, K_CF_RUN_LOOP_RUN_FINISHED, K_CF_RUN_LOOP_RUN_TIMED_OUT,
    SendRunLoop, kCFRunLoopDefaultMode,
};
use crate::light::{HidManager, IOHIDDeviceRef, LitraDevice};

pub struct WatchConfig {
    pub serial: Option<String>,
    pub camera_filter: Option<String>,
    pub brightness: Option<u16>,
    pub temperature: Option<u16>,
    /// Turn the light off when the camera stops.
    pub auto_off: bool,
}

struct WatchState {
    cfg: WatchConfig,
    /// Camera state reflected onto at least one light (`None` before first sync).
    applied: Option<bool>,
    warned_no_light: bool,
    initializing: bool,
    lights: HashMap<usize, LitraDevice>,
    camera_watcher: Option<CameraWatcher>,
}

impl WatchState {
    fn apply_device(&self, dev: &LitraDevice, on: bool) -> Result<()> {
        dev.set_on(on)?;
        if on {
            if let Some(b) = self.cfg.brightness {
                dev.set_brightness_percent(b)?;
            }
            if let Some(t) = self.cfg.temperature {
                dev.set_temperature_in_kelvin(t)?;
            }
        }
        Ok(())
    }

    fn apply_all(&self, on: bool) -> Result<usize> {
        let mut count = 0usize;
        for dev in self.lights.values() {
            self.apply_device(dev, on)?;
            count += 1;
        }
        Ok(count)
    }

    fn matches_serial(&self, dev: &LitraDevice) -> bool {
        match &self.cfg.serial {
            Some(want) => dev.serial_number().as_deref() == Some(want.as_str()),
            None => true,
        }
    }

    fn sync_camera(&mut self) {
        let cam_on = camera::any_running(self.cfg.camera_filter.as_deref());
        if Some(cam_on) == self.applied {
            return;
        }

        if cam_on {
            match self.apply_all(true) {
                Ok(0) => {
                    if !self.warned_no_light {
                        println!("camera on, waiting for a light to connect...");
                        let _ = std::io::stdout().flush();
                        self.warned_no_light = true;
                    }
                }
                Ok(_) => {
                    println!(
                        "camera {} -> light on",
                        if self.applied.is_none() {
                            "already on"
                        } else {
                            "on "
                        }
                    );
                    let _ = std::io::stdout().flush();
                    self.applied = Some(true);
                    self.warned_no_light = false;
                }
                Err(e) => eprintln!("camera on, but turning light on failed: {e}"),
            }
        } else {
            // Never force the light off at startup (applied == None).
            if self.applied == Some(true) {
                if self.cfg.auto_off {
                    match self.apply_all(false) {
                        Ok(_) => println!("camera off -> light off"),
                        Err(e) => eprintln!("camera off, but turning light off failed: {e}"),
                    }
                } else {
                    println!("camera off (leaving light as-is)");
                }
                let _ = std::io::stdout().flush();
            }
            self.applied = Some(false);
            self.warned_no_light = false;
        }
    }
}

unsafe extern "C" fn on_camera_event(info: *mut c_void) {
    cf::autoreleasepool(|| {
        let state = unsafe { &mut *(info.cast::<WatchState>()) };
        let devices_changed = state
            .camera_watcher
            .as_ref()
            .is_some_and(CameraWatcher::take_devices_changed);
        if devices_changed
            && let Some(watcher) = state.camera_watcher.as_mut()
        {
            watcher.sync_device_listeners();
        }
        state.sync_camera();
    });
}

unsafe extern "C" fn on_light_matched(
    context: *mut c_void,
    _result: i32,
    _sender: *mut c_void,
    device: IOHIDDeviceRef,
) {
    cf::autoreleasepool(|| {
        let state = unsafe { &mut *(context.cast::<WatchState>()) };
        let Some(dev) = LitraDevice::from_raw(device) else {
            return;
        };
        if !state.matches_serial(&dev) {
            return;
        }
        let key = dev.raw_ptr();
        if state.lights.contains_key(&key) {
            return;
        }
        state.lights.insert(key, dev);

        if state.initializing {
            return;
        }
        let cam_on = camera::any_running(state.cfg.camera_filter.as_deref());
        if cam_on {
            let dev = state.lights.get(&key).expect("just inserted");
            match state.apply_device(dev, true) {
                Ok(()) => {
                    if state.applied != Some(true) {
                        println!(
                            "camera {} -> light on",
                            if state.applied.is_none() {
                                "already on"
                            } else {
                                "on "
                            }
                        );
                        state.applied = Some(true);
                        state.warned_no_light = false;
                    } else {
                        println!("new light connected -> light on");
                    }
                    let _ = std::io::stdout().flush();
                }
                Err(e) => eprintln!("new light connected, but turning it on failed: {e}"),
            }
        }
    });
}

unsafe extern "C" fn on_light_removed(
    context: *mut c_void,
    _result: i32,
    _sender: *mut c_void,
    device: IOHIDDeviceRef,
) {
    cf::autoreleasepool(|| {
        let state = unsafe { &mut *(context.cast::<WatchState>()) };
        state.lights.remove(&(device as usize));
    });
}

pub fn run(cfg: WatchConfig) -> Result<()> {
    let scope = cfg
        .camera_filter
        .as_deref()
        .map(|c| format!(" matching \"{c}\""))
        .unwrap_or_default();
    println!("litra-studio: watching webcam{scope} (event-driven). Ctrl-C to stop.");
    let _ = std::io::stdout().flush();

    let run_loop = unsafe { CFRunLoopGetCurrent() };
    unsafe { CFRetain(run_loop) };
    let send_rl = SendRunLoop(run_loop);
    ctrlc::set_handler(move || {
        send_rl.stop();
    })
    .expect("failed to install signal handler");

    let mut state = Box::new(WatchState {
        cfg,
        applied: None,
        warned_no_light: false,
        initializing: true,
        lights: HashMap::new(),
        camera_watcher: None,
    });
    let state_ptr = (&mut *state as *mut WatchState).cast::<c_void>();

    let mut source_ctx = CFRunLoopSourceContext::new(state_ptr, on_camera_event);
    let source = unsafe { CFRunLoopSourceCreate(null(), 0, &mut source_ctx) };
    if source.is_null() {
        unsafe { CFRelease(run_loop) };
        bail!("CFRunLoopSourceCreate returned null");
    }

    let mode = unsafe { kCFRunLoopDefaultMode };
    unsafe { CFRunLoopAddSource(run_loop, source, mode) };

    let camera_watcher = match CameraWatcher::new(run_loop, source) {
        Ok(w) => w,
        Err(e) => {
            unsafe {
                CFRunLoopRemoveSource(run_loop, source, mode);
                CFRunLoopSourceInvalidate(source);
                CFRelease(source);
                CFRelease(run_loop);
            }
            return Err(e);
        }
    };
    state.camera_watcher = Some(camera_watcher);

    let mut hid_mgr = match HidManager::new_unopened() {
        Ok(m) => m,
        Err(e) => {
            drop(state.camera_watcher.take());
            unsafe {
                CFRunLoopRemoveSource(run_loop, source, mode);
                CFRunLoopSourceInvalidate(source);
                CFRelease(source);
                CFRelease(run_loop);
            }
            return Err(e);
        }
    };
    hid_mgr.register_callbacks(on_light_matched, on_light_removed, state_ptr);
    hid_mgr.schedule(run_loop, mode);

    if let Err(e) = hid_mgr.open() {
        hid_mgr.clear_callbacks();
        hid_mgr.unschedule(run_loop, mode);
        drop(hid_mgr);
        drop(state.camera_watcher.take());
        unsafe {
            CFRunLoopRemoveSource(run_loop, source, mode);
            CFRunLoopSourceInvalidate(source);
            CFRelease(source);
            CFRelease(run_loop);
        }
        return Err(e);
    }

    // Drain initial IOHIDManager matching callbacks before the first camera sync.
    cf::autoreleasepool(|| {
        loop {
            let ret = unsafe { CFRunLoopRunInMode(mode, 0.05, 1) };
            if ret == K_CF_RUN_LOOP_RUN_TIMED_OUT || ret == K_CF_RUN_LOOP_RUN_FINISHED {
                break;
            }
        }
        // Fallback snapshot in case callbacks hadn't fired yet.
        for dev in hid_mgr.devices(state.cfg.serial.as_deref()) {
            state.lights.entry(dev.raw_ptr()).or_insert(dev);
        }
        state.initializing = false;
        state.sync_camera();
    });

    // Block indefinitely with zero polling until signalled by CMIO, IOKit, or SIGINT/SIGTERM.
    unsafe { CFRunLoopRun() };

    // Teardown in strict reverse order while `state` is still alive.
    hid_mgr.clear_callbacks();
    hid_mgr.unschedule(run_loop, mode);
    drop(hid_mgr);
    drop(state.camera_watcher.take());
    unsafe {
        CFRunLoopRemoveSource(run_loop, source, mode);
        CFRunLoopSourceInvalidate(source);
        CFRelease(source);
        CFRelease(run_loop);
    }
    drop(state);

    println!("\nlitra-studio: stopped watching.");
    let _ = std::io::stdout().flush();
    Ok(())
}
