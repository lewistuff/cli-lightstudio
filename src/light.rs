//! Thin wrapper over the `litra` crate for selecting and driving the light.

use anyhow::{anyhow, Result};
use litra::{DeviceHandle, Litra};

/// Open the light. With `serial` set, opens that specific device; otherwise the
/// first connected Litra found.
pub fn open(litra: &Litra, serial: Option<&str>) -> Result<DeviceHandle> {
    for device in litra.get_connected_devices() {
        let handle = match device.open(litra) {
            Ok(h) => h,
            Err(_) => continue,
        };
        match serial {
            Some(want) => {
                if handle.serial_number().ok().flatten().as_deref() == Some(want) {
                    return Ok(handle);
                }
            }
            None => return Ok(handle),
        }
    }
    match serial {
        Some(want) => Err(anyhow!(
            "No Litra light with serial '{want}' found. Run `litra-studio devices` to list them."
        )),
        None => Err(anyhow!(
            "No Litra light found. Is it plugged in? Run `litra-studio devices` to check."
        )),
    }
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
