//! Runtoy entry point.
//!
//! Thin on purpose: all wiring lives in the library so it can be unit-tested
//! without a binary, and so the same startup path serves the Tauri front end and
//! any future headless harness.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use tracing_subscriber::fmt;
use tracing_subscriber::EnvFilter;

fn main() -> std::process::ExitCode {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("runtoy_app=info,runtoy_config=info,warn"));

    // Logs go to stderr because a windowed subsystem has no console; the user can
    // redirect them when running from a shell. File logging is a later concern.
    fmt().with_env_filter(filter).with_target(true).init();

    tracing::info!(version = env!("CARGO_PKG_VERSION"), "runtoy starting");

    let started = runtoy_app::bootstrap::startup();
    for warning in &started.warnings {
        tracing::warn!(%warning, "startup warning");
    }

    // The store moves into the window: it both keeps the config watcher alive and
    // lets the settings screen persist what the user changes.
    match runtoy_app::window::run(started.palette, started.store) {
        Ok(()) => {
            tracing::info!("runtoy exited");
            std::process::ExitCode::SUCCESS
        }
        Err(error) => {
            tracing::error!(%error, "runtoy could not start its window");
            std::process::ExitCode::FAILURE
        }
    }
}
