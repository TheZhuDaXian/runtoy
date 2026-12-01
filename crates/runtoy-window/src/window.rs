//! Placing and styling a top-level window: centre, topmost, no-activate show.

use tracing::debug;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    SetWindowPos, ShowWindow, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    SWP_SHOWWINDOW, SW_SHOWNOACTIVATE,
};

use crate::geometry::{
    center_horizontally_weighted_down, center_in, fit_into, Placement, Rect,
};

/// Where a panel is placed inside its work area.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VerticalAnchor {
    /// Dead centre vertically.
    Center,
    /// A fraction of the free space down from the top, e.g. 250 = 25%.
    ///
    /// This is what a spotlight palette wants: high on screen, where the eye
    /// already is, not floating in the middle.
    #[default]
    Quarter,
    /// A custom fraction of the free vertical space, in permille.
    Custom(i32),
}

impl VerticalAnchor {
    /// The permille value this anchor maps to.
    pub fn permille(self) -> Option<i32> {
        match self {
            Self::Center => None,
            Self::Quarter => Some(250),
            Self::Custom(p) => Some(p.clamp(0, 1000)),
        }
    }
}

/// Why a window operation failed.
#[derive(Debug, thiserror::Error)]
pub enum WindowError {
    /// SetWindowPos was rejected.
    #[error("SetWindowPos failed: {0}")]
    SetPos(#[from] windows::core::Error),

    /// The window handle was null.
    #[error("the window handle is null")]
    NullHandle,
}

/// Compute the placement for a panel of the given size in a work area.
///
/// Pure function: the Win32 wrapper below calls this, and tests call it too.
pub fn compute_placement(
    work_area: Rect,
    width: i32,
    height: i32,
    anchor: VerticalAnchor,
) -> (Placement, i32, i32) {
    let (width, height) = fit_into(work_area, width, height);
    let placement = match anchor.permille() {
        None => center_in(work_area, width, height),
        Some(permille) => center_horizontally_weighted_down(work_area, width, height, permille),
    };
    (placement, width, height)
}

/// Centre a window inside the given work area and show it without stealing focus.
///
/// Taking an explicit work area keeps this testable and lets the caller choose
/// the monitor the user is looking at.
pub fn center_on_work_area(
    hwnd: HWND,
    work_area: Rect,
    width: i32,
    height: i32,
    anchor: VerticalAnchor,
) -> Result<(), WindowError> {
    if hwnd.0.is_null() {
        return Err(WindowError::NullHandle);
    }
    let (placement, width, height) = compute_placement(work_area, width, height, anchor);
    move_and_resize(hwnd, placement.x, placement.y, width, height)
}

/// Move and resize a window without touching its z-order or activation state.
pub fn move_and_resize(
    hwnd: HWND,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) -> Result<(), WindowError> {
    if hwnd.0.is_null() {
        return Err(WindowError::NullHandle);
    }
    // SAFETY: hwnd was checked non-null; SetWindowPos validates it and reports
    // failure through Result rather than undefined behaviour.
    unsafe {
        SetWindowPos(
            hwnd,
            None,
            x,
            y,
            width,
            height,
            SWP_NOACTIVATE | SWP_NOZORDER,
        )?;
    }
    Ok(())
}

/// Make a window topmost.
///
/// The palette is always topmost; without this, clicking the taskbar or another
/// app buries it while the user is still typing.
pub fn apply_topmost(hwnd: HWND) -> Result<(), WindowError> {
    if hwnd.0.is_null() {
        return Err(WindowError::NullHandle);
    }
    // SAFETY: hwnd checked non-null. SWP_NOMOVE|SWP_NOSIZE keep the geometry,
    // only the z-order changes.
    unsafe {
        SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE,
        )?;
    }
    Ok(())
}

/// Stop a window from activating on show, which is what a palette needs so the
/// previously focused application keeps its caret.
pub fn set_no_activate(hwnd: HWND) -> Result<(), WindowError> {
    if hwnd.0.is_null() {
        return Err(WindowError::NullHandle);
    }
    // SAFETY: hwnd checked non-null; SWP_NOACTIVATE only affects this call.
    unsafe {
        SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER,
        )?;
    }
    Ok(())
}

/// Show a window without activating it.
pub fn show_without_activation(hwnd: HWND) -> Result<(), WindowError> {
    if hwnd.0.is_null() {
        return Err(WindowError::NullHandle);
    }
    // SAFETY: hwnd checked non-null; SW_SHOWNOACTIVATE is a valid show command.
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
    Ok(())
}

/// Show a window and bring it to the foreground, used when the palette opens.
pub fn show_and_focus(hwnd: HWND) -> Result<(), WindowError> {
    if hwnd.0.is_null() {
        return Err(WindowError::NullHandle);
    }
    // SAFETY: hwnd checked non-null.
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
        )?;
    }
    debug!("palette shown");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Rect;

    fn wa(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect::from_xywh(x, y, w, h)
    }

    #[test]
    fn quarter_anchor_sits_above_the_vertical_centre() {
        let work = wa(0, 0, 1000, 1000);
        let (centered, _, _) = compute_placement(work, 400, 200, VerticalAnchor::Center);
        let (quarter, _, _) = compute_placement(work, 400, 200, VerticalAnchor::Quarter);
        assert_eq!(centered.y, 400);
        // 800 free pixels * 25% = 200.
        assert_eq!(quarter.y, 200);
        assert!(quarter.y < centered.y);
        assert_eq!(centered.x, quarter.x);
    }

    #[test]
    fn placement_keeps_negative_monitor_origins() {
        let work = wa(-1920, 0, 1920, 1040);
        let (p, w, h) = compute_placement(work, 800, 480, VerticalAnchor::Center);
        assert_eq!(w, 800);
        assert_eq!(h, 480);
        assert!(p.x < 0);
        assert!(p.x >= -1920);
    }

    #[test]
    fn oversized_panel_is_shrunk_to_the_work_area() {
        let work = wa(0, 0, 640, 480);
        let (p, w, h) = compute_placement(work, 2000, 2000, VerticalAnchor::Center);
        assert_eq!((w, h), (640, 480));
        assert_eq!((p.x, p.y), (0, 0));
    }

    #[test]
    fn custom_anchor_is_clamped() {
        assert_eq!(VerticalAnchor::Custom(-10).permille(), Some(0));
        assert_eq!(VerticalAnchor::Custom(9999).permille(), Some(1000));
        assert_eq!(VerticalAnchor::Center.permille(), None);
    }

    #[test]
    fn null_handle_is_rejected_before_any_win32_call() {
        // HWND is a newtype around *mut c_void in windows-rs.
        let null = HWND(std::ptr::null_mut());
        assert!(matches!(
            move_and_resize(null, 0, 0, 10, 10),
            Err(WindowError::NullHandle)
        ));
        assert!(matches!(apply_topmost(null), Err(WindowError::NullHandle)));
        assert!(matches!(show_and_focus(null), Err(WindowError::NullHandle)));
    }
}
