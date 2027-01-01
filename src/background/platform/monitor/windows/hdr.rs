//! Reads and writes the HDR state of a display target.
//!
//! The original "advanced color" requests report a single enabled flag, which is also set when
//! Windows 11 "Automatically manage color for apps" (Auto Color Management) is on while HDR is
//! off. Windows 11 24H2 added requests that tell both apart, so those are preferred and the
//! original ones are only used on systems that don't know them.

use windows::Win32::{
    Devices::Display::{
        DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO, DISPLAYCONFIG_DEVICE_INFO_HEADER,
        DISPLAYCONFIG_DEVICE_INFO_SET_ADVANCED_COLOR_STATE, DISPLAYCONFIG_DEVICE_INFO_TYPE,
        DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO, DISPLAYCONFIG_PATH_INFO,
        DISPLAYCONFIG_SET_ADVANCED_COLOR_STATE, DisplayConfigGetDeviceInfo,
        DisplayConfigSetDeviceInfo,
    },
    Foundation::{ERROR_SUCCESS, WIN32_ERROR},
};

use crate::error::Result;

// Not available in the `windows` crate yet (wingdi.h, Windows SDK 26100).
const DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO_2: DISPLAYCONFIG_DEVICE_INFO_TYPE =
    DISPLAYCONFIG_DEVICE_INFO_TYPE(15);
const DISPLAYCONFIG_DEVICE_INFO_SET_HDR_STATE: DISPLAYCONFIG_DEVICE_INFO_TYPE =
    DISPLAYCONFIG_DEVICE_INFO_TYPE(16);

/// `DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO_2`
#[repr(C)]
#[derive(Default)]
struct AdvancedColorInfo2 {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    flags: u32,
    color_encoding: i32,
    bits_per_color_channel: u32,
    active_color_mode: i32,
}

/// `DISPLAYCONFIG_SET_HDR_STATE`
#[repr(C)]
#[derive(Default)]
struct SetHdrState {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    flags: u32,
}

/// State of the target, `None` if it can't be read.
/// The inner value is `None` if the target doesn't support HDR.
pub fn read(path: &DISPLAYCONFIG_PATH_INFO) -> Option<Option<bool>> {
    if let Some(flags) = color_info_2_flags(path) {
        return Some(hdr_from_info_2(flags));
    }

    let mut info = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO {
        header: header::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>(
            path,
            DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
        ),
        ..Default::default()
    };
    unsafe {
        if DisplayConfigGetDeviceInfo(&mut info.header) != 0 {
            return None;
        }
        Some(hdr_from_info(info.Anonymous.value))
    }
}

/// Turns HDR on/off. Auto Color Management is left untouched where the system allows it.
pub fn write(path: &DISPLAYCONFIG_PATH_INFO, enabled: bool) -> Result<()> {
    let code = if color_info_2_flags(path).is_some() {
        let state = SetHdrState {
            header: header::<SetHdrState>(path, DISPLAYCONFIG_DEVICE_INFO_SET_HDR_STATE),
            flags: enabled as u32,
        };
        unsafe { DisplayConfigSetDeviceInfo(&state.header) }
    } else {
        let mut state = DISPLAYCONFIG_SET_ADVANCED_COLOR_STATE {
            header: header::<DISPLAYCONFIG_SET_ADVANCED_COLOR_STATE>(
                path,
                DISPLAYCONFIG_DEVICE_INFO_SET_ADVANCED_COLOR_STATE,
            ),
            ..Default::default()
        };
        state.Anonymous.value = enabled as u32;
        unsafe { DisplayConfigSetDeviceInfo(&state.header) }
    };

    let code = WIN32_ERROR(code as u32);
    if code != ERROR_SUCCESS {
        return Err(windows_core::Error::from(code.to_hresult()).into());
    }
    Ok(())
}

/// Returns `None` on systems older than Windows 11 24H2, which don't know this request.
fn color_info_2_flags(path: &DISPLAYCONFIG_PATH_INFO) -> Option<u32> {
    let mut info = AdvancedColorInfo2 {
        header: header::<AdvancedColorInfo2>(
            path,
            DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO_2,
        ),
        ..Default::default()
    };
    let code = unsafe { DisplayConfigGetDeviceInfo(&mut info.header) };
    (code == 0).then_some(info.flags)
}

fn header<T>(
    path: &DISPLAYCONFIG_PATH_INFO,
    kind: DISPLAYCONFIG_DEVICE_INFO_TYPE,
) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
    DISPLAYCONFIG_DEVICE_INFO_HEADER {
        r#type: kind,
        size: std::mem::size_of::<T>() as u32,
        adapterId: path.targetInfo.adapterId,
        id: path.targetInfo.id,
    }
}

/// `highDynamicRangeSupported` (bit 4) and `highDynamicRangeUserEnabled` (bit 5).
fn hdr_from_info_2(flags: u32) -> Option<bool> {
    (flags & (1 << 4) != 0).then_some(flags & (1 << 5) != 0)
}

/// `advancedColorSupported` (bit 0) and `advancedColorEnabled` (bit 1).
fn hdr_from_info(flags: u32) -> Option<bool> {
    (flags & 1 != 0).then_some(flags & (1 << 1) != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_match_wingdi() {
        assert_eq!(std::mem::size_of::<AdvancedColorInfo2>(), 36);
        assert_eq!(std::mem::size_of::<SetHdrState>(), 24);
    }

    #[test]
    fn hdr_on_is_reported_as_enabled() {
        // advanced color supported + active, HDR supported + enabled, wide color supported
        assert_eq!(hdr_from_info_2(0x73), Some(true));
    }

    #[test]
    fn auto_color_management_is_not_hdr() {
        // advanced color supported + active, HDR supported, wide color supported + enabled
        assert_eq!(hdr_from_info_2(0xD3), Some(false));
    }

    #[test]
    fn wide_color_only_monitors_do_not_support_hdr() {
        assert_eq!(hdr_from_info_2(0xC3), None);
    }

    #[test]
    fn original_request_uses_the_advanced_color_flags() {
        assert_eq!(hdr_from_info(0x0), None);
        assert_eq!(hdr_from_info(0x1), Some(false));
        assert_eq!(hdr_from_info(0x3), Some(true));
    }
}
