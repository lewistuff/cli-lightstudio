//! macOS webcam detection via CoreMediaIO.
//!
//! Queries `kCMIODevicePropertyDeviceIsRunningSomewhere` and subscribes to
//! CoreMediaIO property listener notifications for instant, zero-polling
//! detection of camera start/stop and hot-plug events.

use anyhow::{bail, Result};
use core::ffi::c_void;
use std::collections::HashSet;
use std::ptr::null;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::cf::{self, CFRunLoopRef, CFRunLoopSourceRef, CFRunLoopSourceSignal, CFRunLoopWakeUp};

type OSStatus = i32;
pub type CMIOObjectID = u32;

#[repr(C)]
struct CMIOObjectPropertyAddress {
    selector: u32,
    scope: u32,
    element: u32,
}

type CMIOObjectPropertyListenerProc = unsafe extern "C" fn(
    object_id: CMIOObjectID,
    number_addresses: u32,
    addresses: *const CMIOObjectPropertyAddress,
    client_data: *mut c_void,
) -> OSStatus;

// fourcc constants (verified on this machine)
const SYSTEM_OBJECT: CMIOObjectID = 1;
const PROP_DEVICES: u32 = 0x6465_7623; // 'dev#'
const SCOPE_GLOBAL: u32 = 0x676C_6F62; // 'glob'
const ELEMENT_MAIN: u32 = 0;
const PROP_IS_RUNNING_SOMEWHERE: u32 = 0x676F_6E65; // 'gone'
const PROP_NAME: u32 = 0x6C6E_616D; // 'lnam'

#[link(name = "CoreMediaIO", kind = "framework")]
unsafe extern "C" {
    fn CMIOObjectGetPropertyDataSize(
        object_id: CMIOObjectID,
        address: *const CMIOObjectPropertyAddress,
        qualifier_data_size: u32,
        qualifier_data: *const c_void,
        data_size: *mut u32,
    ) -> OSStatus;

    fn CMIOObjectGetPropertyData(
        object_id: CMIOObjectID,
        address: *const CMIOObjectPropertyAddress,
        qualifier_data_size: u32,
        qualifier_data: *const c_void,
        data_size: u32,
        data_used: *mut u32,
        data: *mut c_void,
    ) -> OSStatus;

    fn CMIOObjectAddPropertyListener(
        object_id: CMIOObjectID,
        address: *const CMIOObjectPropertyAddress,
        listener: CMIOObjectPropertyListenerProc,
        client_data: *mut c_void,
    ) -> OSStatus;

    fn CMIOObjectRemovePropertyListener(
        object_id: CMIOObjectID,
        address: *const CMIOObjectPropertyAddress,
        listener: CMIOObjectPropertyListenerProc,
        client_data: *mut c_void,
    ) -> OSStatus;
}

fn address(selector: u32) -> CMIOObjectPropertyAddress {
    CMIOObjectPropertyAddress {
        selector,
        scope: SCOPE_GLOBAL,
        element: ELEMENT_MAIN,
    }
}

fn device_ids() -> Vec<CMIOObjectID> {
    let addr = address(PROP_DEVICES);
    let mut size: u32 = 0;
    unsafe {
        if CMIOObjectGetPropertyDataSize(SYSTEM_OBJECT, &addr, 0, null(), &mut size) != 0 {
            return Vec::new();
        }
    }
    let count = size as usize / std::mem::size_of::<CMIOObjectID>();
    if count == 0 {
        return Vec::new();
    }
    let mut ids = vec![0u32; count];
    let mut used: u32 = 0;
    unsafe {
        if CMIOObjectGetPropertyData(
            SYSTEM_OBJECT,
            &addr,
            0,
            null(),
            size,
            &mut used,
            ids.as_mut_ptr().cast::<c_void>(),
        ) != 0
        {
            return Vec::new();
        }
    }
    let actual = (used as usize / std::mem::size_of::<CMIOObjectID>()).min(ids.len());
    ids.truncate(actual);
    ids
}

fn device_name(id: CMIOObjectID) -> String {
    cf::autoreleasepool(|| {
        let addr = address(PROP_NAME);
        let mut size: u32 = 0;
        unsafe {
            if CMIOObjectGetPropertyDataSize(id, &addr, 0, null(), &mut size) != 0 {
                return String::new();
            }
        }
        let mut cf_ref: *const c_void = null();
        let mut used: u32 = 0;
        unsafe {
            if CMIOObjectGetPropertyData(
                id,
                &addr,
                0,
                null(),
                size,
                &mut used,
                (&mut cf_ref as *mut *const c_void).cast::<c_void>(),
            ) != 0
                || cf_ref.is_null()
            {
                return String::new();
            }
            let owned = cf::CfOwned::from_owned(cf_ref);
            cf::cf_string_to_rust(owned.as_ptr()).unwrap_or_default()
        }
    })
}

fn is_running(id: CMIOObjectID) -> bool {
    let addr = address(PROP_IS_RUNNING_SOMEWHERE);
    let mut value: u32 = 0;
    let mut used: u32 = 0;
    unsafe {
        if CMIOObjectGetPropertyData(
            id,
            &addr,
            0,
            null(),
            std::mem::size_of::<u32>() as u32,
            &mut used,
            (&mut value as *mut u32).cast::<c_void>(),
        ) != 0
        {
            return false;
        }
    }
    value != 0
}

/// A camera device visible to the system.
pub struct Camera {
    pub name: String,
    pub running: bool,
}

/// Enumerate all cameras and whether each is currently streaming.
pub fn list_cameras() -> Vec<Camera> {
    cf::autoreleasepool(|| {
        device_ids()
            .into_iter()
            .map(|id| Camera {
                name: device_name(id),
                running: is_running(id),
            })
            .collect()
    })
}

/// Is any camera currently streaming?
///
/// If `filter` is `Some`, only cameras whose name contains it (case-insensitive)
/// are considered.
pub fn any_running(filter: Option<&str>) -> bool {
    cf::autoreleasepool(|| {
        let needle = filter.map(|f| f.to_lowercase());
        device_ids().into_iter().any(|id| {
            if let Some(needle) = &needle
                && !device_name(id).to_lowercase().contains(needle)
            {
                return false;
            }
            is_running(id)
        })
    })
}

/// Shared signal passed to CoreMediaIO's listener thread.
/// Only atomic + thread-safe CoreFoundation signaling functions are used inside
/// the listener callback.
struct CameraSignal {
    run_loop: CFRunLoopRef,
    source: CFRunLoopSourceRef,
    devices_changed: AtomicBool,
}

unsafe extern "C" fn cmio_listener(
    object_id: CMIOObjectID,
    _number_addresses: u32,
    _addresses: *const CMIOObjectPropertyAddress,
    client_data: *mut c_void,
) -> OSStatus {
    if client_data.is_null() {
        return 0;
    }
    let signal = unsafe { &*(client_data.cast::<CameraSignal>()) };
    if object_id == SYSTEM_OBJECT {
        signal.devices_changed.store(true, Ordering::Release);
    }
    unsafe {
        CFRunLoopSourceSignal(signal.source);
        CFRunLoopWakeUp(signal.run_loop);
    }
    0
}

/// Event-driven watcher that listens for CoreMediaIO camera list and running-state
/// changes and signals a `CFRunLoopSource` on the main thread.
pub struct CameraWatcher {
    watched_ids: HashSet<CMIOObjectID>,
    signal: Box<CameraSignal>,
}

impl CameraWatcher {
    pub fn new(run_loop: CFRunLoopRef, source: CFRunLoopSourceRef) -> Result<Self> {
        let mut watcher = Self {
            watched_ids: HashSet::new(),
            signal: Box::new(CameraSignal {
                run_loop,
                source,
                devices_changed: AtomicBool::new(false),
            }),
        };

        let addr = address(PROP_DEVICES);
        let status = unsafe {
            CMIOObjectAddPropertyListener(
                SYSTEM_OBJECT,
                &addr,
                cmio_listener,
                (&mut *watcher.signal as *mut CameraSignal).cast::<c_void>(),
            )
        };
        if status != 0 {
            bail!("CMIOObjectAddPropertyListener(devices) failed: {status}");
        }

        watcher.sync_device_listeners();
        Ok(watcher)
    }

    pub fn take_devices_changed(&self) -> bool {
        self.signal.devices_changed.swap(false, Ordering::AcqRel)
    }

    /// Reconcile per-device `is_running_somewhere` listeners after a camera
    /// list change. Must be called on the main `CFRunLoop` thread.
    pub fn sync_device_listeners(&mut self) {
        let current: HashSet<CMIOObjectID> = device_ids().into_iter().collect();
        let addr = address(PROP_IS_RUNNING_SOMEWHERE);
        let ctx = (&mut *self.signal as *mut CameraSignal).cast::<c_void>();

        for &id in self.watched_ids.difference(&current) {
            unsafe {
                CMIOObjectRemovePropertyListener(id, &addr, cmio_listener, ctx);
            }
        }
        for &id in current.difference(&self.watched_ids) {
            unsafe {
                CMIOObjectAddPropertyListener(id, &addr, cmio_listener, ctx);
            }
        }
        self.watched_ids = current;
    }
}

impl Drop for CameraWatcher {
    fn drop(&mut self) {
        let ctx = (&mut *self.signal as *mut CameraSignal).cast::<c_void>();
        let running_addr = address(PROP_IS_RUNNING_SOMEWHERE);
        for &id in &self.watched_ids {
            unsafe {
                CMIOObjectRemovePropertyListener(id, &running_addr, cmio_listener, ctx);
            }
        }
        let devices_addr = address(PROP_DEVICES);
        unsafe {
            CMIOObjectRemovePropertyListener(SYSTEM_OBJECT, &devices_addr, cmio_listener, ctx);
        }
    }
}
