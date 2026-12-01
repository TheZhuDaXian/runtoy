//! Window and monitor utilities for Runtoy.
//!
//! Responsibilities:
//!
//! * enumerate monitors and their work areas ([MonitorInfo], [enumerate_monitors]),
//! * pick "the monitor the mouse is on" or the primary monitor,
//! * place a window inside a monitor work area ([window]),
//! * apply topmost / DWM backdrop styling, with DPI handled correctly,
//! * expose a Tauri webview window's HWND ([HasHwnd]) so the app crate can pass
//!   it straight into these helpers.
//!
//! Not responsible for: creating windows, running the UI, or reading config.
//! Geometry that does not touch Win32 lives in [geometry] and is unit tested.

#![deny(clippy::undocumented_unsafe_blocks)]

pub mod backdrop;
pub mod geometry;
#[cfg(feature = "tauri-interop")]
pub mod interop;
pub mod monitor;
pub mod window;

pub use backdrop::{apply_backdrop, apply_rounded_corners, BackdropError, BackdropMaterial};
pub use geometry::{center_horizontally_weighted_down, center_in, fit_into, Placement, Rect};
#[cfg(feature = "tauri-interop")]
pub use interop::{HasHwnd, HwndError};
pub use monitor::{
    dpi_for_window, enable_per_monitor_dpi_awareness, enumerate_monitors, monitor_containing_point,
    monitor_from_window, monitor_under_cursor, primary_monitor, MonitorError, MonitorInfo,
};
pub use window::{
    apply_topmost, center_on_work_area, compute_placement, move_and_resize, set_no_activate,
    show_and_focus, show_without_activation, VerticalAnchor, WindowError,
};
