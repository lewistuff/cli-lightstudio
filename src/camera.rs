//! macOS webcam detection via CoreMediaIO.
//!
//! Queries the `kCMIODevicePropertyDeviceIsRunningSomewhere` property, which
//! reports whether *any* process is actively streaming from a given camera.
//! This needs no admin rights and no fragile log parsing. The fourcc constants
//! below were confirmed live against the Acer WBC-0E01 on macOS 15.

use core::ffi::c_void;
use std::ptr::null;

type OSStatus = i32;
type CMIOObjectID = u32;

#[repr(C)]
struct CMIOObjectPropertyAddress {
    selector: u32,
    scope: u32,
    element: u32,
}

// fourcc constants (verified on this machine)
const SYSTEM_OBJECT: CMIOObjectID = 1;
const PROP_DEVICES: u32 = 0x6465_7623; // 'dev#'
const SCOPE_GLOBAL: u32 = 0x676C_6F62; // 'glob'
const ELEMENT_MAIN: u32 = 0;
const PROP_IS_RUNNING_SOMEWHERE: u32 = 0x676F_6E65; // 'gone'
const PROP_NAME: u32 = 0x6C6E_616D; // 'lnam'
const CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;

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
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFStringGetCString(
        the_string: *const c_void,
        buffer: *mut u8,
        buffer_size: isize,
        encoding: u32,
    ) -> u8;
    fn CFRelease(cf: *const c_void);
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
            ids.as_mut_ptr() as *mut c_void,
        ) != 0
        {
            return Vec::new();
        }
    }
    ids
}

fn device_name(id: CMIOObjectID) -> String {
    let addr = address(PROP_NAME);
    let mut size: u32 = 0;
    unsafe {
        if CMIOObjectGetPropertyDataSize(id, &addr, 0, null(), &mut size) != 0 {
            return String::new();
        }
    }
    let mut cf: *const c_void = null();
    let mut used: u32 = 0;
    unsafe {
        if CMIOObjectGetPropertyData(
            id,
            &addr,
            0,
            null(),
            size,
            &mut used,
            &mut cf as *mut *const c_void as *mut c_void,
        ) != 0
            || cf.is_null()
        {
            return String::new();
        }
        let mut buf = [0u8; 256];
        let ok = CFStringGetCString(cf, buf.as_mut_ptr(), buf.len() as isize, CF_STRING_ENCODING_UTF8);
        CFRelease(cf);
        if ok == 0 {
            return String::new();
        }
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        String::from_utf8_lossy(&buf[..end]).into_owned()
    }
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
            &mut value as *mut u32 as *mut c_void,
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
    device_ids()
        .into_iter()
        .map(|id| Camera {
            name: device_name(id),
            running: is_running(id),
        })
        .collect()
}

/// Is any camera currently streaming?
///
/// If `filter` is `Some`, only cameras whose name contains it (case-insensitive)
/// are considered.
pub fn any_running(filter: Option<&str>) -> bool {
    let needle = filter.map(|f| f.to_lowercase());
    device_ids().into_iter().any(|id| {
        if let Some(needle) = &needle {
            if !device_name(id).to_lowercase().contains(needle) {
                return false;
            }
        }
        is_running(id)
    })
}
