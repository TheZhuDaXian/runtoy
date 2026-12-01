//! Global hotkey support for Runtoy.
//!
//! Parses user-facing strings like "Win+Alt+Space" into Win32 modifier flags
//! plus a virtual-key code ([`HotkeySpec`]), and owns a dedicated thread that
//! registers that combination and pumps its message loop
//! ([`HotkeyManager`]).
//!
//! This crate also carries the tiny amount of registry code Runtoy needs for
//! "start with Windows" ([`autostart`]). It is deliberately hand written with
//! RegSetValueExW rather than pulled from a crate: every helper crate in this
//! space drags its own `windows` version in, and two `windows` majors in one
//! binary means two copies of the entire Win32 metadata (and HWND types that no
//! longer unify across crates).
//!
//! What this crate does NOT do: it does not draw a window, decide when the
//! palette opens, or read Runtoy's own configuration file.

#![deny(clippy::undocumented_unsafe_blocks)]

pub mod autostart;
mod manager;
mod spec;

pub use manager::{wait_timeout, HotkeyError, HotkeyEvent, HotkeyManager, HOTKEY_ID};
pub use spec::{
    HotkeyParseError, HotkeySpec, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN,
};
