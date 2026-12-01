//! DWM backdrop materials (the Windows 11 "acrylic" / "mica" look).
//!
//! Everything here degrades quietly on older Windows: an unsupported attribute
//! returns an error from DWM, which callers log and ignore rather than treating
//! as fatal, because a palette without transparency still works.

use tracing::debug;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_DONOTROUND, DWMWCP_ROUND, DWMWCP_ROUNDSMALL, DWM_WINDOW_CORNER_PREFERENCE,
};

/// A DWM system backdrop material (Windows 11 22H2 and later).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BackdropMaterial {
    /// Plain opaque window; the safe choice on Windows 10.
    #[default]
    None,
    /// Subtle translucent material, the Windows 11 default for flyouts.
    Acrylic,
    /// Heavier blur, what older Windows 11 builds exposed as "Acrylic".
    Mica,
    /// Desktop-wallpaper tinted material.
    MicaAlt,
}

impl BackdropMaterial {
    /// The raw DWMWA_SYSTEMBACKDROP_TYPE value (DWMSBT_* in the Windows SDK).
    ///
    /// The windows crate types this as an enum, so the values are spelled out
    /// here rather than imported, which keeps the mapping explicit.
    pub fn raw_value(self) -> i32 {
        match self {
            Self::None => 1,    // DWMSBT_NONE
            Self::Acrylic => 3, // DWMSBT_TRANSIENTWINDOW
            Self::Mica => 2,    // DWMSBT_MAINWINDOW
            Self::MicaAlt => 4, // DWMSBT_TABBEDWINDOW
        }
    }
}

/// How rounded the window corners should be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CornerPreference {
    /// Let Windows decide (the default on the OS).
    #[default]
    Default,
    /// Do not round.
    Square,
    /// Standard rounding, appropriate for a floating palette.
    Round,
    /// Small rounding.
    RoundSmall,
}

/// Why a backdrop call failed.
#[derive(Debug, thiserror::Error)]
pub enum BackdropError {
    /// DWM rejected the attribute, which is normal before Windows 11 22H2.
    #[error("DWM rejected the attribute (unsupported OS build?)")]
    Unsupported(#[source] windows::core::Error),

    /// The window handle was null.
    #[error("the window handle is null")]
    NullHandle,
}

/// Ask DWM for a system backdrop material.
///
/// Callers should treat an error as "the window stays opaque" rather than as a
/// failure to show the palette.
pub fn apply_backdrop(hwnd: HWND, material: BackdropMaterial) -> Result<(), BackdropError> {
    if hwnd.0.is_null() {
        return Err(BackdropError::NullHandle);
    }
    if material == BackdropMaterial::None {
        // Nothing to ask for; leave the window as the compositor made it.
        return Ok(());
    }
    let value = material.raw_value();
    // SAFETY: hwnd is non-null; value lives for the duration of the call and
    // the size passed matches its type, which is what DWM expects.
    let result = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            &value as *const i32 as *const core::ffi::c_void,
            std::mem::size_of::<i32>() as u32,
        )
    };
    match result {
        Ok(()) => {
            debug!(?material, "backdrop applied");
            Ok(())
        }
        Err(e) => {
            debug!(
                ?e,
                ?material,
                "backdrop not supported by this Windows build"
            );
            Err(BackdropError::Unsupported(e))
        }
    }
}

/// Ask DWM to round (or square off) the window corners.
pub fn apply_rounded_corners(
    hwnd: HWND,
    preference: CornerPreference,
) -> Result<(), BackdropError> {
    if hwnd.0.is_null() {
        return Err(BackdropError::NullHandle);
    }
    let raw: DWM_WINDOW_CORNER_PREFERENCE = match preference {
        CornerPreference::Default => return Ok(()),
        CornerPreference::Square => DWMWCP_DONOTROUND,
        CornerPreference::Round => DWMWCP_ROUND,
        CornerPreference::RoundSmall => DWMWCP_ROUNDSMALL,
    };
    // SAFETY: hwnd is non-null; the enum value lives across the call and the
    // size matches the expected DWORD-sized attribute payload.
    let result = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &raw as *const DWM_WINDOW_CORNER_PREFERENCE as *const core::ffi::c_void,
            std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        )
    };
    match result {
        Ok(()) => Ok(()),
        Err(e) => Err(BackdropError::Unsupported(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backdrop_values_match_the_windows_sdk() {
        // DWMSBT_NONE=1, DWMSBT_MAINWINDOW=2, DWMSBT_TRANSIENTWINDOW=3,
        // DWMSBT_TABBEDWINDOW=4. Getting these wrong silently selects the wrong
        // material, so they are pinned by test.
        assert_eq!(BackdropMaterial::None.raw_value(), 1);
        assert_eq!(BackdropMaterial::Mica.raw_value(), 2);
        assert_eq!(BackdropMaterial::Acrylic.raw_value(), 3);
        assert_eq!(BackdropMaterial::MicaAlt.raw_value(), 4);
    }

    #[test]
    fn default_material_is_opaque() {
        assert_eq!(BackdropMaterial::default(), BackdropMaterial::None);
        assert_eq!(CornerPreference::default(), CornerPreference::Default);
    }

    #[test]
    fn null_handles_are_rejected() {
        // HWND is a newtype around *mut c_void in windows-rs.
        let null = HWND(std::ptr::null_mut());
        assert!(matches!(
            apply_backdrop(null, BackdropMaterial::Mica),
            Err(BackdropError::NullHandle)
        ));
        assert!(matches!(
            apply_rounded_corners(null, CornerPreference::Round),
            Err(BackdropError::NullHandle)
        ));
        // Even the no-op material rejects a dead window, so a caller cannot
        // believe styling was applied to something that no longer exists.
        assert!(matches!(
            apply_backdrop(null, BackdropMaterial::None),
            Err(BackdropError::NullHandle)
        ));
    }
}
