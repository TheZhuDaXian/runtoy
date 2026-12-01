//! Build script for the Tauri front end.
//!
//! `tauri-build` generates the platform glue from tauri.conf.json and must run
//! before the binary compiles. It is skipped when the `tauri-host` feature is off,
//! so the UI-agnostic core keeps building with no GUI toolchain involved — that
//! is the point of the feature gate: if the IME spike invalidates Tauri, the core
//! crates still build exactly as they do today.

fn main() {
    println!("cargo:rerun-if-changed=tauri.conf.json");

    if std::env::var_os("CARGO_FEATURE_TAURI_HOST").is_some() {
        tauri_build::build();
    }
}
