//! Runtoy application shell.
//!
//! This crate is the top of the dependency graph: it assembles the providers,
//! owns the palette state machine, performs the actions that items carry, and
//! hosts the Tauri window.
//!
//! # What lives here
//!
//! | Module | Responsibility |
//! | --- | --- |
//! | [`registry`] | route a query to providers, merge and rank their results |
//! | [`state`] | query text, result list, selection, load state |
//! | [`action`] | turn an [`runtoy_types::Action`] into a side effect |
//! | [`event`] | the only vocabulary a UI sends in |
//! | [`view`] | the snapshot a UI draws and the effects it must apply |
//! | [`bridge`] | the JSON protocol between the WebView and the core |
//! | [`app`] | the controller that ties the above together |
//! | [`bootstrap`] | startup: config, providers, executor |
//! | [`window`] | the Tauri front end (feature-gated) |
//!
//! # The rule that keeps the escape hatch open
//!
//! [`registry`], [`state`], [`action`], [`event`], [`view`], [`bridge`] and [`app`]
//! contain **no UI toolkit types**. The current front end is Tauri 2, but the IME
//! spike is still the one result that could overturn that choice: a transparent,
//! borderless, always-on-top window whose IME candidate list misbehaves is a
//! fatal defect, not a polish item. If it happens, [`window`] and `ui/` are
//! replaced and nothing above changes.
//!
//! # What deliberately does NOT live here
//!
//! Alias and prefix matching. That lives in `runtoy-config`, including the
//! direct/indirect distinction, and this crate only consumes it. Duplicating it
//! here would create a second source of truth for what the user types.
//!
//! Window placement, topmost and DPI handling. Those live in `runtoy-window` and
//! are called with the HWND obtained from the Tauri window.

#![forbid(unsafe_op_in_unsafe_fn)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
#![deny(clippy::undocumented_unsafe_blocks)]

pub mod action;
pub mod app;
pub mod bootstrap;
pub mod bridge;
pub mod event;
pub mod registry;
pub mod settings;
pub mod state;
pub mod view;

#[cfg(feature = "tauri-host")]
pub mod hotkey;

#[cfg(feature = "tauri-host")]
pub mod window;
