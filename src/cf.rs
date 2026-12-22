//! Minimal CoreFoundation and Objective-C autorelease pool FFI helpers.

use core::ffi::c_void;
use std::ptr::null;

pub type CFTypeRef = *const c_void;
pub type CFStringRef = *const c_void;
pub type CFNumberRef = *const c_void;
pub type CFMutableDictionaryRef = *mut c_void;
pub type CFArrayRef = *const c_void;
pub type CFSetRef = *const c_void;
pub type CFRunLoopRef = *mut c_void;
pub type CFRunLoopSourceRef = *mut c_void;
pub type CFIndex = isize;
pub type CFTypeID = usize;
pub type CFTimeInterval = f64;
pub type Boolean = u8;

pub const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
pub const K_CF_NUMBER_SINT32_TYPE: CFIndex = 3;
pub const K_CF_RUN_LOOP_RUN_FINISHED: i32 = 1;
#[allow(dead_code)]
pub const K_CF_RUN_LOOP_RUN_STOPPED: i32 = 2;
pub const K_CF_RUN_LOOP_RUN_TIMED_OUT: i32 = 3;
#[allow(dead_code)]
pub const K_CF_RUN_LOOP_RUN_HANDLED_SOURCE: i32 = 4;

#[repr(C)]
pub struct OpaqueCallBacks {
    _private: [u8; 0],
}

#[repr(C)]
pub struct CFRunLoopSourceContext {
    pub version: CFIndex,
    pub info: *mut c_void,
    pub retain: Option<unsafe extern "C" fn(*const c_void) -> *const c_void>,
    pub release: Option<unsafe extern "C" fn(*const c_void)>,
    pub copy_description: Option<unsafe extern "C" fn(*const c_void) -> CFStringRef>,
    pub equal: Option<unsafe extern "C" fn(*const c_void, *const c_void) -> Boolean>,
    pub hash: Option<unsafe extern "C" fn(*const c_void) -> usize>,
    pub schedule: Option<unsafe extern "C" fn(*mut c_void, CFRunLoopRef, CFStringRef)>,
    pub cancel: Option<unsafe extern "C" fn(*mut c_void, CFRunLoopRef, CFStringRef)>,
    pub perform: Option<unsafe extern "C" fn(*mut c_void)>,
}

impl CFRunLoopSourceContext {
    pub fn new(info: *mut c_void, perform: unsafe extern "C" fn(*mut c_void)) -> Self {
        Self {
            version: 0,
            info,
            retain: None,
            release: None,
            copy_description: None,
            equal: None,
            hash: None,
            schedule: None,
            cancel: None,
            perform: Some(perform),
        }
    }
}

#[link(name = "objc")]
unsafe extern "C" {
    fn objc_autoreleasePoolPush() -> *mut c_void;
    fn objc_autoreleasePoolPop(pool: *mut c_void);
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    pub static kCFRunLoopDefaultMode: CFStringRef;
    pub static kCFTypeDictionaryKeyCallBacks: OpaqueCallBacks;
    pub static kCFTypeDictionaryValueCallBacks: OpaqueCallBacks;
    pub static kCFTypeArrayCallBacks: OpaqueCallBacks;

    pub fn CFRetain(cf: CFTypeRef) -> CFTypeRef;
    pub fn CFRelease(cf: CFTypeRef);
    pub fn CFGetTypeID(cf: CFTypeRef) -> CFTypeID;
    pub fn CFStringGetTypeID() -> CFTypeID;
    pub fn CFNumberGetTypeID() -> CFTypeID;

    pub fn CFStringCreateWithBytes(
        alloc: CFTypeRef,
        bytes: *const u8,
        num_bytes: CFIndex,
        encoding: u32,
        is_external_representation: Boolean,
    ) -> CFStringRef;
    pub fn CFStringGetCString(
        the_string: CFStringRef,
        buffer: *mut u8,
        buffer_size: CFIndex,
        encoding: u32,
    ) -> Boolean;

    pub fn CFNumberCreate(
        alloc: CFTypeRef,
        the_type: CFIndex,
        value_ptr: *const c_void,
    ) -> CFNumberRef;
    pub fn CFNumberGetValue(
        number: CFNumberRef,
        the_type: CFIndex,
        value_ptr: *mut c_void,
    ) -> Boolean;

    pub fn CFDictionaryCreateMutable(
        alloc: CFTypeRef,
        capacity: CFIndex,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> CFMutableDictionaryRef;
    pub fn CFDictionarySetValue(dict: CFMutableDictionaryRef, key: CFTypeRef, value: CFTypeRef);

    pub fn CFArrayCreate(
        alloc: CFTypeRef,
        values: *const CFTypeRef,
        num_values: CFIndex,
        callbacks: *const c_void,
    ) -> CFArrayRef;

    pub fn CFSetGetCount(the_set: CFSetRef) -> CFIndex;
    pub fn CFSetGetValues(the_set: CFSetRef, values: *mut CFTypeRef);

    pub fn CFRunLoopGetCurrent() -> CFRunLoopRef;
    pub fn CFRunLoopRun();
    pub fn CFRunLoopRunInMode(
        mode: CFStringRef,
        seconds: CFTimeInterval,
        return_after_source_handled: Boolean,
    ) -> i32;
    pub fn CFRunLoopStop(rl: CFRunLoopRef);
    pub fn CFRunLoopWakeUp(rl: CFRunLoopRef);

    pub fn CFRunLoopSourceCreate(
        allocator: CFTypeRef,
        order: CFIndex,
        context: *mut CFRunLoopSourceContext,
    ) -> CFRunLoopSourceRef;
    pub fn CFRunLoopAddSource(rl: CFRunLoopRef, source: CFRunLoopSourceRef, mode: CFStringRef);
    pub fn CFRunLoopRemoveSource(rl: CFRunLoopRef, source: CFRunLoopSourceRef, mode: CFStringRef);
    pub fn CFRunLoopSourceSignal(source: CFRunLoopSourceRef);
    pub fn CFRunLoopSourceInvalidate(source: CFRunLoopSourceRef);
}

/// Run `f` inside an Objective-C autorelease pool so any autoreleased objects
/// created by IOKit / CoreMediaIO / HID.framework are freed immediately.
pub fn autoreleasepool<R>(f: impl FnOnce() -> R) -> R {
    struct PoolGuard(*mut c_void);
    impl Drop for PoolGuard {
        fn drop(&mut self) {
            unsafe { objc_autoreleasePoolPop(self.0) };
        }
    }
    let _guard = PoolGuard(unsafe { objc_autoreleasePoolPush() });
    f()
}

/// Owned CoreFoundation object released on drop.
pub struct CfOwned(CFTypeRef);

impl CfOwned {
    /// Wrap a CoreFoundation pointer following the Create/Copy ownership rule.
    pub unsafe fn from_owned(ptr: CFTypeRef) -> Self {
        Self(ptr)
    }

    pub fn as_ptr(&self) -> CFTypeRef {
        self.0
    }
}

impl Drop for CfOwned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) };
        }
    }
}

/// Create an owned UTF-8 `CFString`.
pub fn cf_string(s: &str) -> CfOwned {
    unsafe {
        let ptr = CFStringCreateWithBytes(
            null(),
            s.as_ptr(),
            s.len() as CFIndex,
            K_CF_STRING_ENCODING_UTF8,
            0,
        );
        CfOwned::from_owned(ptr)
    }
}

/// Create an owned 32-bit signed `CFNumber`.
pub fn cf_number_i32(v: i32) -> CfOwned {
    unsafe {
        let ptr = CFNumberCreate(
            null(),
            K_CF_NUMBER_SINT32_TYPE,
            (&v as *const i32).cast::<c_void>(),
        );
        CfOwned::from_owned(ptr)
    }
}

/// Extract a Rust `String` from a borrowed `CFString` if non-null and of string type.
pub fn cf_string_to_rust(cf: CFTypeRef) -> Option<String> {
    if cf.is_null() {
        return None;
    }
    unsafe {
        if CFGetTypeID(cf) != CFStringGetTypeID() {
            return None;
        }
        let mut buf = [0u8; 512];
        let ok = CFStringGetCString(
            cf,
            buf.as_mut_ptr(),
            buf.len() as CFIndex,
            K_CF_STRING_ENCODING_UTF8,
        );
        if ok == 0 {
            return None;
        }
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        Some(String::from_utf8_lossy(&buf[..end]).into_owned())
    }
}

/// Extract an `i32` from a borrowed `CFNumber` if non-null and of number type.
pub fn cf_number_to_i32(cf: CFTypeRef) -> Option<i32> {
    if cf.is_null() {
        return None;
    }
    unsafe {
        if CFGetTypeID(cf) != CFNumberGetTypeID() {
            return None;
        }
        let mut out: i32 = 0;
        let ok = CFNumberGetValue(
            cf,
            K_CF_NUMBER_SINT32_TYPE,
            (&mut out as *mut i32).cast::<c_void>(),
        );
        if ok == 0 { None } else { Some(out) }
    }
}

/// Send-safe wrapper around a retained `CFRunLoopRef` for cross-thread `CFRunLoopStop`.
#[derive(Clone, Copy)]
pub struct SendRunLoop(pub CFRunLoopRef);

unsafe impl Send for SendRunLoop {}
unsafe impl Sync for SendRunLoop {}

impl SendRunLoop {
    pub fn stop(self) {
        unsafe { CFRunLoopStop(self.0) };
    }
}
