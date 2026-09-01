//! Thin wrapper over the `litra` crate for selecting and driving the light.

use anyhow::Result;
use litra::{DeviceHandle, Litra};

/// Open every connected Litra light. With `serial` set, only the one matching
/// it (0 or 1 devices); otherwise all of them. Useful when you have more than
/// one light (e.g. a home and an office key light) and want them all to follow
/// the webcam.
pub fn open_all(litra: &Litra, serial: Option<&str>) -> Vec<DeviceHandle> {
    litra
        .get_connected_devices()
        .filter_map(|device| device.open(litra).ok())
        .filter(|handle| match serial {
            Some(want) => handle.serial_number().ok().flatten().as_deref() == Some(want),
            None => true,
        })
        .collect()
}

/// Map a 0-100 percentage onto the device's supported lumen range and apply it.
pub fn set_brightness_percent(handle: &DeviceHandle, percent: u16) -> Result<()> {
    let percent = percent.min(100) as u32;
    let min = handle.minimum_brightness_in_lumen() as u32;
    let max = handle.maximum_brightness_in_lumen() as u32;
    let lumen = (min + (max - min) * percent / 100) as u16;
    handle.set_brightness_in_lumen(lumen)?;
    Ok(())
}

/// Convert a lumen reading back to an approximate 0-100 percentage for display.
pub fn brightness_to_percent(handle: &DeviceHandle, lumen: u16) -> u16 {
    let min = handle.minimum_brightness_in_lumen() as u32;
    let max = handle.maximum_brightness_in_lumen() as u32;
    if max <= min {
        return 0;
    }
    (((lumen as u32).saturating_sub(min)) * 100 / (max - min)) as u16
}
