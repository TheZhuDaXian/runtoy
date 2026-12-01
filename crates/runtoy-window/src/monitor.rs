//! Monitor enumeration and DPI, via EnumDisplayMonitors / GetMonitorInfoW.

use tracing::{debug, warn};
use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, TRUE};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, HDC, HMONITOR,
    MONITORINFO, MONITOR_FROM_FLAGS,
};
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

use crate::geometry::Rect;

/// 96 DPI is the 100% scaling baseline Windows uses.
const BASE_DPI: u32 = 96;

/// MONITOR_DEFAULTTOPRIMARY: always resolve to the primary monitor.
/// MONITORINFOF_PRIMARY is still a plain `u32` flag in the 0.62 projection,
/// but the named constant is not exported, so the SDK value is written out.
/// MONITOR_DEFAULTTOPRIMARY / MONITOR_DEFAULTTONEAREST travel as
/// [MONITOR_FROM_FLAGS], which 0.62 does export.
const MONITORINFOF_PRIMARY: u32 = 0x0000_0001;
const DEFAULT_TO_PRIMARY: MONITOR_FROM_FLAGS = MONITOR_FROM_FLAGS(1);

/// MONITOR_DEFAULTTONEAREST: fall back to the closest monitor when the point
/// or window is not on any monitor.
const DEFAULT_TO_NEAREST: MONITOR_FROM_FLAGS = MONITOR_FROM_FLAGS(2);

/// One monitor plus everything Runtoy needs to place a panel on it.
#[derive(Debug, Clone, PartialEq)]
pub struct MonitorInfo {
    /// The HMONITOR as a raw isize, so this struct stays comparable and
    /// loggable without a Windows handle wrapper.
    pub hmonitor: isize,
    /// The full monitor rectangle in virtual-screen coordinates.
    pub rect: Rect,
    /// The work area, i.e. the monitor minus taskbar and docked appbars.
    pub work_area: Rect,
    /// True for the monitor Windows considers primary.
    pub is_primary: bool,
    /// Effective DPI reported for the monitor (96 = 100% scaling).
    pub dpi: u32,
    /// dpi / 96, e.g. 1.5 for 150% scaling.
    pub scale_factor: f32,
}

impl MonitorInfo {
    /// Build a MonitorInfo from the raw MONITORINFO, computing the scale factor.
    ///
    /// Kept separate from the Win32 calls so the arithmetic stays testable.
    pub fn from_parts(hmonitor: isize, info: &MONITORINFO, dpi: u32) -> Self {
        let dpi = if dpi == 0 { BASE_DPI } else { dpi };
        Self {
            hmonitor,
            rect: Rect {
                left: info.rcMonitor.left,
                top: info.rcMonitor.top,
                right: info.rcMonitor.right,
                bottom: info.rcMonitor.bottom,
            },
            work_area: Rect {
                left: info.rcWork.left,
                top: info.rcWork.top,
                right: info.rcWork.right,
                bottom: info.rcWork.bottom,
            },
            is_primary: info.dwFlags & MONITORINFOF_PRIMARY != 0,
            dpi,
            scale_factor: dpi as f32 / BASE_DPI as f32,
        }
    }
}

/// Why monitor queries failed.
#[derive(Debug, thiserror::Error)]
pub enum MonitorError {
    /// No monitors were reported at all, which means the call itself failed.
    #[error("no monitors were reported by the system")]
    None,

    /// The monitor under the cursor could not be resolved.
    #[error("could not resolve the monitor under the cursor")]
    CursorMonitor,

    /// The cursor position could not be read.
    #[error("could not read the cursor position")]
    Cursor,

    /// Monitor information could not be read for a handle.
    #[error("could not read monitor information")]
    Info,

    /// Per-monitor DPI awareness could not be enabled.
    #[error("could not enable per-monitor DPI awareness (the host process may already set it)")]
    DpiAwareness,
}

/// Enumerate every monitor with its work area.
///
/// The DPI reported per monitor here is the system baseline (96), because
/// GetDpiForMonitor lives in shcore and would pull in a second windows crate
/// version. For palette placement that is accurate enough; use
/// [crate::monitor::dpi_for_window] when the exact per-window value matters.
pub fn enumerate_monitors() -> Result<Vec<MonitorInfo>, MonitorError> {
    let mut collected: Vec<MonitorInfo> = Vec::new();
    let out = &mut collected as *mut Vec<MonitorInfo> as isize;

    // SAFETY: the callback below only ever casts this pointer back to the same
    // Vec, and the Vec outlives this synchronous EnumDisplayMonitors call.
    let ok = unsafe { EnumDisplayMonitors(None, None, Some(enum_proc), LPARAM(out)) };

    if collected.is_empty() {
        debug!(ok = ok.as_bool(), "monitor enumeration produced nothing");
        return Err(MonitorError::None);
    }
    collected.sort_by_key(|m| (m.rect.left, m.rect.top));
    Ok(collected)
}

/// Build a zeroed, correctly sized MONITORINFO for GetMonitorInfoW.
///
/// Written out rather than using a Default impl so this does not depend on how
/// a particular windows-rs generation derives defaults for C structs.
fn empty_monitor_info() -> MONITORINFO {
    MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        rcMonitor: RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        },
        rcWork: RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        },
        dwFlags: 0,
    }
}

/// Callback invoked by EnumDisplayMonitors once per monitor.
///
/// # Safety
///
/// lparam must be the pointer to a live Vec of MonitorInfo handed to
/// EnumDisplayMonitors by [enumerate_monitors].
unsafe extern "system" fn enum_proc(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let mut info = empty_monitor_info();
    // SAFETY: info is a correctly sized, writable MONITORINFO for this call.
    if !unsafe { GetMonitorInfoW(hmonitor, &mut info) }.as_bool() {
        debug!("GetMonitorInfoW failed for a monitor; skipping it");
        // Keep enumerating the remaining monitors.
        return TRUE;
    }
    // SAFETY: lparam carries the Vec pointer established by enumerate_monitors,
    // which stays alive for the duration of the synchronous enumeration.
    let sink = unsafe { &mut *(lparam.0 as *mut Vec<MonitorInfo>) };
    sink.push(MonitorInfo::from_parts(
        hmonitor.0 as isize,
        &info,
        BASE_DPI,
    ));
    TRUE
}

/// The primary monitor, if Windows reports one.
pub fn primary_monitor() -> Result<Option<MonitorInfo>, MonitorError> {
    let point = POINT { x: 0, y: 0 };
    // SAFETY: pure query taking a value argument.
    let hmonitor = unsafe { MonitorFromPoint(point, DEFAULT_TO_PRIMARY) };
    if hmonitor.0.is_null() {
        return Ok(None);
    }
    info_for(hmonitor).map(Some)
}

/// The monitor whose rectangle contains the point, falling back to the nearest.
pub fn monitor_containing_point(x: i32, y: i32) -> Result<Option<MonitorInfo>, MonitorError> {
    let point = POINT { x, y };
    // SAFETY: pure query taking a value argument.
    let hmonitor = unsafe { MonitorFromPoint(point, DEFAULT_TO_NEAREST) };
    if hmonitor.0.is_null() {
        return Ok(None);
    }
    info_for(hmonitor).map(Some)
}

/// The monitor the mouse pointer is currently on.
///
/// This is what the palette uses: pressing the hotkey opens Runtoy on whichever
/// screen the user is looking at, not always the primary one.
pub fn monitor_under_cursor() -> Result<MonitorInfo, MonitorError> {
    let mut point = POINT::default();
    // SAFETY: point is a valid out-parameter.
    if unsafe { GetCursorPos(&mut point) }.is_err() {
        // A session without an interactive desktop has no cursor; fall back to
        // the primary monitor rather than failing the whole hotkey press.
        debug!("GetCursorPos failed; falling back to the primary monitor");
        return primary_monitor()
            .map_err(|_e| MonitorError::Cursor)?
            .ok_or(MonitorError::CursorMonitor);
    }
    monitor_containing_point(point.x, point.y)
        .map_err(|_e| MonitorError::CursorMonitor)?
        .ok_or(MonitorError::CursorMonitor)
}

/// The monitor a window is currently on.
pub fn monitor_from_window(hwnd: HWND) -> Result<Option<MonitorInfo>, MonitorError> {
    // SAFETY: pure query; a null hwnd yields the nearest/default monitor.
    let hmonitor = unsafe { MonitorFromWindow(hwnd, DEFAULT_TO_NEAREST) };
    if hmonitor.0.is_null() {
        return Ok(None);
    }
    info_for(hmonitor).map(Some)
}

/// Read MONITORINFO for a handle.
fn info_for(hmonitor: HMONITOR) -> Result<MonitorInfo, MonitorError> {
    let mut info = empty_monitor_info();
    // SAFETY: info is correctly sized and writable.
    if !unsafe { GetMonitorInfoW(hmonitor, &mut info) }.as_bool() {
        return Err(MonitorError::Info);
    }
    Ok(MonitorInfo::from_parts(
        hmonitor.0 as isize,
        &info,
        BASE_DPI,
    ))
}

/// Effective DPI for a window, falling back to 96 when the system reports none.
pub fn dpi_for_window(hwnd: HWND) -> u32 {
    // SAFETY: pure query; returns 0 for an invalid window, handled below.
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 {
        warn!("GetDpiForWindow returned 0; assuming 96 DPI");
        BASE_DPI
    } else {
        dpi
    }
}

/// Opt this process into per-monitor-v2 DPI awareness.
///
/// Must run before any window is created. Returns an error when the awareness
/// mode is already set (by an application manifest, or by the host process as
/// with a Tauri app); that is worth logging but is not a hard failure.
pub fn enable_per_monitor_dpi_awareness() -> Result<(), MonitorError> {
    // SAFETY: no preconditions; fails cleanly when awareness is already set.
    match unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) } {
        Ok(()) => Ok(()),
        Err(e) => {
            warn!(?e, "per-monitor DPI awareness was not applied");
            Err(MonitorError::DpiAwareness)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(rc: (i32, i32, i32, i32), work: (i32, i32, i32, i32), primary: bool) -> MONITORINFO {
        MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            rcMonitor: RECT {
                left: rc.0,
                top: rc.1,
                right: rc.2,
                bottom: rc.3,
            },
            rcWork: RECT {
                left: work.0,
                top: work.1,
                right: work.2,
                bottom: work.3,
            },
            dwFlags: if primary { MONITORINFOF_PRIMARY } else { 0 },
        }
    }

    #[test]
    fn converts_rectangles_and_primary_flag() {
        let raw = info((0, 0, 1920, 1080), (0, 0, 1920, 1040), true);
        let m = MonitorInfo::from_parts(1, &raw, 96);
        assert!(m.is_primary);
        assert_eq!(m.rect.width(), 1920);
        assert_eq!(m.work_area.height(), 1040);
        assert_eq!(m.dpi, 96);
        assert!((m.scale_factor - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn scale_factor_tracks_dpi() {
        let raw = info((0, 0, 2560, 1440), (0, 0, 2560, 1400), false);
        let m = MonitorInfo::from_parts(2, &raw, 144);
        assert!((m.scale_factor - 1.5).abs() < 0.001);
        assert!(!m.is_primary);
    }

    #[test]
    fn zero_dpi_falls_back_to_baseline() {
        let raw = info((0, 0, 800, 600), (0, 0, 800, 600), false);
        let m = MonitorInfo::from_parts(3, &raw, 0);
        assert_eq!(m.dpi, 96);
        assert!((m.scale_factor - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn negative_origin_monitor_is_preserved() {
        let raw = info((-1920, 0, 0, 1080), (-1920, 0, 0, 1040), false);
        let m = MonitorInfo::from_parts(4, &raw, 96);
        assert_eq!(m.rect.left, -1920);
        assert_eq!(m.work_area.right, 0);
    }
}
