//! Tauri interop: turn a Tauri webview window into a Win32 HWND.
//!
//! The trait is implemented for every Tauri window type so runtoys window
//! helpers can be called on a Tauri window without the app crate re-deriving
//! the handle. The HWND is borrowed from Tauri and must not be destroyed by us.

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use tauri::{Runtime, WebviewWindow};
use windows::Win32::Foundation::HWND;

/// Anything that can hand out its native Win32 window handle.
pub trait HasHwnd {
    /// The platform window handle.
    ///
    /// Tauri 2 on Windows exposes it through raw-window-handle; the handle is
    /// only valid while the window is alive.
    fn hwnd(&self) -> Result<HWND, HwndError>;
}

/// Why a HWND could not be obtained.
#[derive(Debug, thiserror::Error)]
pub enum HwndError {
    /// Tauri refused to hand out a handle (window already destroyed).
    #[error("window handle is unavailable; the window was probably destroyed")]
    Unavailable,

    /// The handle is not a Win32 one, which only happens if this crate is
    /// compiled for a non-Windows target by mistake.
    #[error("the native window handle is not a Win32 handle")]
    NotWin32,
}

impl<R: Runtime> HasHwnd for WebviewWindow<R> {
    fn hwnd(&self) -> Result<HWND, HwndError> {
        let handle = self.window_handle().map_err(|_e| HwndError::Unavailable)?;
        match handle.as_raw() {
            RawWindowHandle::Win32(win32) => Ok(HWND(win32.hwnd.get() as *mut core::ffi::c_void)),
            _ => Err(HwndError::NotWin32),
        }
    }
}

#[cfg(test)]
mod tests {
    // The conversion is only exercised against a live WebView2 window, which a
    // unit test cannot create. The pieces that CAN be checked without Windows
    // are that the error type renders sensibly and that the trait is object
    // safe enough to be used behind a reference.
    use super::*;

    #[test]
    fn errors_render_readably() {
        assert!(HwndError::Unavailable.to_string().contains("destroyed"));
        assert!(HwndError::NotWin32.to_string().contains("Win32"));
    }

    #[test]
    fn trait_is_object_safe() {
        // Compile-time check: a trait object must be constructible for dynamic
        // dispatch. Using it in a binding (rather than an unused nested fn)
        // keeps this free of dead_code warnings under -D warnings.
        let probe: Option<&dyn HasHwnd> = None;
        assert!(probe.is_none());
    }
}
