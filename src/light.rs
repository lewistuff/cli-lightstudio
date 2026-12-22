//! Direct macOS IOKit HID driver for Logitech Litra lights (no hidapi/litra crate).

use anyhow::{bail, Result};
use core::ffi::c_void;
use std::fmt;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use crate::cf::{
    self, CFArrayCreate, CFArrayRef, CFDictionaryCreateMutable, CFDictionarySetValue, CFIndex,
    CFRelease, CFRetain, CFRunLoopGetCurrent, CFRunLoopRef, CFRunLoopRunInMode, CFSetGetCount,
    CFSetGetValues, CFSetRef, CFStringRef, CFTypeRef, CfOwned, K_CF_RUN_LOOP_RUN_FINISHED,
    K_CF_RUN_LOOP_RUN_TIMED_OUT, kCFTypeArrayCallBacks, kCFTypeDictionaryKeyCallBacks,
    kCFTypeDictionaryValueCallBacks,
};

pub type IOHIDManagerRef = *mut c_void;
pub type IOHIDDeviceRef = *mut c_void;
type IOReturn = i32;
type IOOptionBits = u32;
type IOHIDReportType = u32;

pub type IOHIDDeviceCallback = unsafe extern "C" fn(
    context: *mut c_void,
    result: IOReturn,
    sender: *mut c_void,
    device: IOHIDDeviceRef,
);

type IOHIDReportCallback = unsafe extern "C" fn(
    context: *mut c_void,
    result: IOReturn,
    sender: *mut c_void,
    report_type: IOHIDReportType,
    report_id: u32,
    report: *mut u8,
    report_length: CFIndex,
);

const K_IO_HID_OPTIONS_TYPE_NONE: IOOptionBits = 0;
const K_IO_HID_REPORT_TYPE_OUTPUT: IOHIDReportType = 1;
const K_IO_RETURN_SUCCESS: IOReturn = 0;
const K_IO_RETURN_NOT_OPEN: IOReturn = 0xe000_02cd_u32 as i32;

const VENDOR_ID: i32 = 0x046d;
const USAGE_PAGE: i32 = 0xff43;
const SUPPORTED_PIDS: [i32; 4] = [0xc900, 0xc901, 0xb901, 0xc903];

const MIN_TEMPERATURE_K: u16 = 2700;
const MAX_TEMPERATURE_K: u16 = 6500;
const REPORT_LEN: usize = 20;
const READ_TIMEOUT: Duration = Duration::from_secs(1);

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOHIDManagerCreate(allocator: CFTypeRef, options: IOOptionBits) -> IOHIDManagerRef;
    fn IOHIDManagerSetDeviceMatchingMultiple(manager: IOHIDManagerRef, multiple: CFArrayRef);
    fn IOHIDManagerOpen(manager: IOHIDManagerRef, options: IOOptionBits) -> IOReturn;
    fn IOHIDManagerClose(manager: IOHIDManagerRef, options: IOOptionBits) -> IOReturn;
    fn IOHIDManagerCopyDevices(manager: IOHIDManagerRef) -> CFSetRef;
    fn IOHIDManagerScheduleWithRunLoop(
        manager: IOHIDManagerRef,
        run_loop: CFRunLoopRef,
        run_loop_mode: CFStringRef,
    );
    fn IOHIDManagerUnscheduleFromRunLoop(
        manager: IOHIDManagerRef,
        run_loop: CFRunLoopRef,
        run_loop_mode: CFStringRef,
    );
    fn IOHIDManagerRegisterDeviceMatchingCallback(
        manager: IOHIDManagerRef,
        callback: Option<IOHIDDeviceCallback>,
        context: *mut c_void,
    );
    fn IOHIDManagerRegisterDeviceRemovalCallback(
        manager: IOHIDManagerRef,
        callback: Option<IOHIDDeviceCallback>,
        context: *mut c_void,
    );

    fn IOHIDDeviceOpen(device: IOHIDDeviceRef, options: IOOptionBits) -> IOReturn;
    fn IOHIDDeviceGetProperty(device: IOHIDDeviceRef, key: CFStringRef) -> CFTypeRef;
    fn IOHIDDeviceSetReport(
        device: IOHIDDeviceRef,
        report_type: IOHIDReportType,
        report_id: CFIndex,
        report: *const u8,
        report_length: CFIndex,
    ) -> IOReturn;
    fn IOHIDDeviceRegisterInputReportCallback(
        device: IOHIDDeviceRef,
        report: *mut u8,
        report_length: CFIndex,
        callback: Option<IOHIDReportCallback>,
        context: *mut c_void,
    );
    fn IOHIDDeviceScheduleWithRunLoop(
        device: IOHIDDeviceRef,
        run_loop: CFRunLoopRef,
        run_loop_mode: CFStringRef,
    );
    fn IOHIDDeviceUnscheduleFromRunLoop(
        device: IOHIDDeviceRef,
        run_loop: CFRunLoopRef,
        run_loop_mode: CFStringRef,
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceType {
    LitraGlow,
    LitraBeam,
    LitraBeamLX,
}

impl DeviceType {
    fn from_product_id(pid: i32) -> Option<Self> {
        match pid {
            0xc900 => Some(Self::LitraGlow),
            0xc901 | 0xb901 => Some(Self::LitraBeam),
            0xc903 => Some(Self::LitraBeamLX),
            _ => None,
        }
    }

    fn feature_byte(self) -> u8 {
        match self {
            Self::LitraGlow | Self::LitraBeam => 0x04,
            Self::LitraBeamLX => 0x06,
        }
    }

    pub fn min_lumen(self) -> u16 {
        match self {
            Self::LitraGlow => 20,
            Self::LitraBeam | Self::LitraBeamLX => 30,
        }
    }

    pub fn max_lumen(self) -> u16 {
        match self {
            Self::LitraGlow => 250,
            Self::LitraBeam | Self::LitraBeamLX => 400,
        }
    }
}

impl fmt::Display for DeviceType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LitraGlow => write!(f, "Litra Glow"),
            Self::LitraBeam => write!(f, "Litra Beam"),
            Self::LitraBeamLX => write!(f, "Litra Beam LX"),
        }
    }
}

/// Build an IOKit matching array restricted to supported Logitech Litra devices.
///
/// NOTE: On Litra Glow, `PrimaryUsagePage` is 12 (Consumer Control), while `0xff43`
/// lives inside `DeviceUsagePairs`. We MUST match on `DeviceUsagePage`, never
/// `PrimaryUsagePage`.
fn build_litra_matching_array() -> CfOwned {
    let k_vendor = cf::cf_string("VendorID");
    let k_product = cf::cf_string("ProductID");
    let k_usage_page = cf::cf_string("DeviceUsagePage");
    let v_vendor = cf::cf_number_i32(VENDOR_ID);
    let v_usage_page = cf::cf_number_i32(USAGE_PAGE);

    let mut dicts = Vec::with_capacity(SUPPORTED_PIDS.len());
    let mut ptrs = Vec::with_capacity(SUPPORTED_PIDS.len());

    for pid in SUPPORTED_PIDS {
        let v_pid = cf::cf_number_i32(pid);
        let dict = unsafe {
            let d = CFDictionaryCreateMutable(
                null(),
                3,
                (&raw const kCFTypeDictionaryKeyCallBacks).cast::<c_void>(),
                (&raw const kCFTypeDictionaryValueCallBacks).cast::<c_void>(),
            );
            CFDictionarySetValue(d, k_vendor.as_ptr(), v_vendor.as_ptr());
            CFDictionarySetValue(d, k_product.as_ptr(), v_pid.as_ptr());
            CFDictionarySetValue(d, k_usage_page.as_ptr(), v_usage_page.as_ptr());
            CfOwned::from_owned(d)
        };
        ptrs.push(dict.as_ptr());
        dicts.push(dict);
    }

    unsafe {
        let arr = CFArrayCreate(
            null(),
            ptrs.as_ptr(),
            ptrs.len() as CFIndex,
            (&raw const kCFTypeArrayCallBacks).cast::<c_void>(),
        );
        CfOwned::from_owned(arr)
    }
}

fn device_property(raw: IOHIDDeviceRef, key: &str) -> CFTypeRef {
    let cf_key = cf::cf_string(key);
    unsafe { IOHIDDeviceGetProperty(raw, cf_key.as_ptr()) }
}

/// Retained handle to a matched Logitech Litra `IOHIDDevice`.
pub struct LitraDevice {
    raw: IOHIDDeviceRef,
    device_type: DeviceType,
}

impl LitraDevice {
    /// Validate and retain a borrowed `IOHIDDeviceRef`.
    pub fn from_raw(raw: IOHIDDeviceRef) -> Option<Self> {
        if raw.is_null() {
            return None;
        }
        let pid = cf::cf_number_to_i32(device_property(raw, "ProductID"))?;
        let device_type = DeviceType::from_product_id(pid)?;
        unsafe { CFRetain(raw) };
        Some(Self { raw, device_type })
    }

    pub fn raw_ptr(&self) -> usize {
        self.raw as usize
    }

    pub fn device_type(&self) -> DeviceType {
        self.device_type
    }

    pub fn serial_number(&self) -> Option<String> {
        cf::cf_string_to_rust(device_property(self.raw, "SerialNumber")).filter(|s| !s.is_empty())
    }

    pub fn location_id(&self) -> i32 {
        cf::cf_number_to_i32(device_property(self.raw, "LocationID")).unwrap_or(0)
    }

    pub fn is_on(&self) -> Result<bool> {
        let feat = self.device_type.feature_byte();
        let mut msg = [0u8; REPORT_LEN];
        msg[0] = 0x11;
        msg[1] = 0xff;
        msg[2] = feat;
        msg[3] = 0x01;
        let resp = self.query_report(&msg)?;
        Ok(resp[4] == 1)
    }

    pub fn set_on(&self, on: bool) -> Result<()> {
        let feat = self.device_type.feature_byte();
        let mut msg = [0u8; REPORT_LEN];
        msg[0] = 0x11;
        msg[1] = 0xff;
        msg[2] = feat;
        msg[3] = 0x1c;
        msg[4] = u8::from(on);
        self.send_report(&msg)
    }

    pub fn brightness_in_lumen(&self) -> Result<u16> {
        let feat = self.device_type.feature_byte();
        let mut msg = [0u8; REPORT_LEN];
        msg[0] = 0x11;
        msg[1] = 0xff;
        msg[2] = feat;
        msg[3] = 0x31;
        let resp = self.query_report(&msg)?;
        Ok(u16::from_be_bytes([resp[4], resp[5]]))
    }

    pub fn set_brightness_in_lumen(&self, lumen: u16) -> Result<()> {
        let min = self.device_type.min_lumen();
        let max = self.device_type.max_lumen();
        if lumen < min || lumen > max {
            bail!("Brightness {lumen} lm is not supported (range {min}-{max} lm)");
        }
        let feat = self.device_type.feature_byte();
        let bytes = lumen.to_be_bytes();
        let mut msg = [0u8; REPORT_LEN];
        msg[0] = 0x11;
        msg[1] = 0xff;
        msg[2] = feat;
        msg[3] = 0x4c;
        msg[4] = bytes[0];
        msg[5] = bytes[1];
        self.send_report(&msg)
    }

    pub fn set_brightness_percent(&self, percent: u16) -> Result<()> {
        let percent = percent.min(100) as u32;
        let min = self.device_type.min_lumen() as u32;
        let max = self.device_type.max_lumen() as u32;
        let lumen = (min + (max - min) * percent / 100) as u16;
        self.set_brightness_in_lumen(lumen)
    }

    pub fn brightness_to_percent(&self, lumen: u16) -> u16 {
        let min = self.device_type.min_lumen() as u32;
        let max = self.device_type.max_lumen() as u32;
        if max <= min {
            return 0;
        }
        (((lumen as u32).saturating_sub(min)) * 100 / (max - min)) as u16
    }

    pub fn temperature_in_kelvin(&self) -> Result<u16> {
        let feat = self.device_type.feature_byte();
        let mut msg = [0u8; REPORT_LEN];
        msg[0] = 0x11;
        msg[1] = 0xff;
        msg[2] = feat;
        msg[3] = 0x81;
        let resp = self.query_report(&msg)?;
        Ok(u16::from_be_bytes([resp[4], resp[5]]))
    }

    pub fn set_temperature_in_kelvin(&self, kelvin: u16) -> Result<()> {
        if !(MIN_TEMPERATURE_K..=MAX_TEMPERATURE_K).contains(&kelvin) || !kelvin.is_multiple_of(100) {
            bail!(
                "Temperature {kelvin} K is not supported ({MIN_TEMPERATURE_K}-{MAX_TEMPERATURE_K} K in steps of 100)"
            );
        }
        let feat = self.device_type.feature_byte();
        let bytes = kelvin.to_be_bytes();
        let mut msg = [0u8; REPORT_LEN];
        msg[0] = 0x11;
        msg[1] = 0xff;
        msg[2] = feat;
        msg[3] = 0x9c;
        msg[4] = bytes[0];
        msg[5] = bytes[1];
        self.send_report(&msg)
    }

    fn send_report(&self, report: &[u8; REPORT_LEN]) -> Result<()> {
        let mut ret = unsafe {
            IOHIDDeviceSetReport(
                self.raw,
                K_IO_HID_REPORT_TYPE_OUTPUT,
                report[0] as CFIndex,
                report.as_ptr(),
                report.len() as CFIndex,
            )
        };
        if ret == K_IO_RETURN_NOT_OPEN {
            let open_ret = unsafe { IOHIDDeviceOpen(self.raw, K_IO_HID_OPTIONS_TYPE_NONE) };
            if open_ret != K_IO_RETURN_SUCCESS {
                bail!("IOHIDDeviceOpen failed: 0x{:08x}", open_ret as u32);
            }
            ret = unsafe {
                IOHIDDeviceSetReport(
                    self.raw,
                    K_IO_HID_REPORT_TYPE_OUTPUT,
                    report[0] as CFIndex,
                    report.as_ptr(),
                    report.len() as CFIndex,
                )
            };
        }
        if ret != K_IO_RETURN_SUCCESS {
            bail!("IOHIDDeviceSetReport failed: 0x{:08x}", ret as u32);
        }
        Ok(())
    }

    /// Send a query report and wait for the matching 0x11 input report using a
    /// private `CFRunLoopMode` (no background reader threads).
    fn query_report(&self, query: &[u8; REPORT_LEN]) -> Result<[u8; REPORT_LEN]> {
        struct ReadCtx {
            expected_feat: u8,
            expected_cmd: u8,
            got: bool,
            response: [u8; REPORT_LEN],
        }

        unsafe extern "C" fn on_input_report(
            context: *mut c_void,
            result: IOReturn,
            _sender: *mut c_void,
            _report_type: IOHIDReportType,
            report_id: u32,
            report: *mut u8,
            report_length: CFIndex,
        ) {
            if result != K_IO_RETURN_SUCCESS || report.is_null() || report_length < 6 {
                return;
            }
            let slice = unsafe { std::slice::from_raw_parts(report, report_length as usize) };
            let ctx = unsafe { &mut *(context.cast::<ReadCtx>()) };
            if report_id == 0x11
                && slice[0] == 0x11
                && slice[2] == ctx.expected_feat
                && slice[3] == ctx.expected_cmd
            {
                let n = slice.len().min(REPORT_LEN);
                ctx.response[..n].copy_from_slice(&slice[..n]);
                ctx.got = true;
            }
        }

        struct ReadGuard {
            device: IOHIDDeviceRef,
            buf_ptr: *mut u8,
            run_loop: CFRunLoopRef,
            mode: CFStringRef,
        }

        impl Drop for ReadGuard {
            fn drop(&mut self) {
                unsafe {
                    IOHIDDeviceRegisterInputReportCallback(
                        self.device,
                        self.buf_ptr,
                        0,
                        None,
                        null_mut(),
                    );
                    IOHIDDeviceUnscheduleFromRunLoop(self.device, self.run_loop, self.mode);
                }
            }
        }

        // Open explicitly if not already open before scheduling for input reports.
        let open_ret = unsafe { IOHIDDeviceOpen(self.raw, K_IO_HID_OPTIONS_TYPE_NONE) };
        if open_ret != K_IO_RETURN_SUCCESS && open_ret != K_IO_RETURN_NOT_OPEN {
            bail!("IOHIDDeviceOpen failed: 0x{:08x}", open_ret as u32);
        }

        let mode = cf::cf_string("litra-studio-read");
        let run_loop = unsafe { CFRunLoopGetCurrent() };
        let mut input_buf = [0u8; 64];
        let mut ctx = ReadCtx {
            expected_feat: query[2],
            expected_cmd: query[3],
            got: false,
            response: [0u8; REPORT_LEN],
        };

        let _guard = ReadGuard {
            device: self.raw,
            buf_ptr: input_buf.as_mut_ptr(),
            run_loop,
            mode: mode.as_ptr(),
        };

        unsafe {
            IOHIDDeviceRegisterInputReportCallback(
                self.raw,
                input_buf.as_mut_ptr(),
                input_buf.len() as CFIndex,
                Some(on_input_report),
                (&mut ctx as *mut ReadCtx).cast::<c_void>(),
            );
            IOHIDDeviceScheduleWithRunLoop(self.raw, run_loop, mode.as_ptr());
        }

        self.send_report(query)?;

        let deadline = Instant::now() + READ_TIMEOUT;
        while !ctx.got {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                break;
            };
            let ret = unsafe { CFRunLoopRunInMode(mode.as_ptr(), remaining.as_secs_f64(), 1) };
            if ret == K_CF_RUN_LOOP_RUN_FINISHED || ret == K_CF_RUN_LOOP_RUN_TIMED_OUT {
                break;
            }
        }

        if !ctx.got {
            bail!("Timed out waiting for Litra HID response");
        }
        Ok(ctx.response)
    }
}

impl Drop for LitraDevice {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe { CFRelease(self.raw) };
        }
    }
}

/// Thin wrapper over `IOHIDManager` filtered strictly to Logitech Litra devices.
pub struct HidManager {
    raw: IOHIDManagerRef,
    opened: bool,
}

impl HidManager {
    /// Create a manager scoped to supported Litra devices, without opening it yet.
    /// Useful when scheduling on a `CFRunLoop` and registering callbacks first.
    pub fn new_unopened() -> Result<Self> {
        let raw = unsafe { IOHIDManagerCreate(null(), K_IO_HID_OPTIONS_TYPE_NONE) };
        if raw.is_null() {
            bail!("IOHIDManagerCreate returned null");
        }
        let matching = build_litra_matching_array();
        unsafe { IOHIDManagerSetDeviceMatchingMultiple(raw, matching.as_ptr()) };
        Ok(Self { raw, opened: false })
    }

    /// Create and immediately open a manager for one-shot CLI commands.
    pub fn new() -> Result<Self> {
        let mut mgr = Self::new_unopened()?;
        mgr.open()?;
        Ok(mgr)
    }

    pub fn open(&mut self) -> Result<()> {
        let ret = unsafe { IOHIDManagerOpen(self.raw, K_IO_HID_OPTIONS_TYPE_NONE) };
        if ret != K_IO_RETURN_SUCCESS {
            bail!("IOHIDManagerOpen failed: 0x{:08x}", ret as u32);
        }
        self.opened = true;
        Ok(())
    }

    pub fn register_callbacks(
        &self,
        on_matched: IOHIDDeviceCallback,
        on_removed: IOHIDDeviceCallback,
        context: *mut c_void,
    ) {
        unsafe {
            IOHIDManagerRegisterDeviceMatchingCallback(self.raw, Some(on_matched), context);
            IOHIDManagerRegisterDeviceRemovalCallback(self.raw, Some(on_removed), context);
        }
    }

    pub fn clear_callbacks(&self) {
        unsafe {
            IOHIDManagerRegisterDeviceMatchingCallback(self.raw, None, null_mut());
            IOHIDManagerRegisterDeviceRemovalCallback(self.raw, None, null_mut());
        }
    }

    pub fn schedule(&self, run_loop: CFRunLoopRef, mode: CFStringRef) {
        unsafe { IOHIDManagerScheduleWithRunLoop(self.raw, run_loop, mode) };
    }

    pub fn unschedule(&self, run_loop: CFRunLoopRef, mode: CFStringRef) {
        unsafe { IOHIDManagerUnscheduleFromRunLoop(self.raw, run_loop, mode) };
    }

    /// Snapshot connected Litra devices, optionally filtered by serial number.
    pub fn devices(&self, serial: Option<&str>) -> Vec<LitraDevice> {
        let set_ref = unsafe { IOHIDManagerCopyDevices(self.raw) };
        if set_ref.is_null() {
            return Vec::new();
        }
        let _set_guard = unsafe { CfOwned::from_owned(set_ref) };

        let count = unsafe { CFSetGetCount(set_ref) };
        if count <= 0 {
            return Vec::new();
        }

        let mut raw_devs: Vec<CFTypeRef> = vec![null(); count as usize];
        unsafe { CFSetGetValues(set_ref, raw_devs.as_mut_ptr()) };

        let mut out: Vec<LitraDevice> = raw_devs
            .into_iter()
            .filter_map(|p| LitraDevice::from_raw(p as IOHIDDeviceRef))
            .filter(|dev| match serial {
                Some(want) => dev.serial_number().as_deref() == Some(want),
                None => true,
            })
            .collect();

        out.sort_by(|a, b| {
            a.serial_number()
                .cmp(&b.serial_number())
                .then_with(|| a.location_id().cmp(&b.location_id()))
        });
        out
    }
}

impl Drop for HidManager {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe {
                if self.opened {
                    IOHIDManagerClose(self.raw, K_IO_HID_OPTIONS_TYPE_NONE);
                }
                CFRelease(self.raw);
            }
        }
    }
}
