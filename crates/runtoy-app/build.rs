//! Build script for the Tauri front end.
//!
//! `tauri-build` generates the platform glue from tauri.conf.json and must run
//! before the binary compiles. It is gated behind the `tauri-host` feature so
//! the UI-agnostic core keeps building with no GUI toolchain involved - that is
//! the point of the gate: if the IME spike invalidates Tauri, the core crates
//! still build exactly as they do today.
//!
//! The gate uses `#[cfg(feature = ...)]` rather than an `if` on an environment
//! variable: a runtime `if` would still require `tauri_build` to resolve at
//! compile time, which breaks the moment the feature is off.

fn main() {
    println!("cargo:rerun-if-changed=tauri.conf.json");

    #[cfg(feature = "tauri-host")]
    {
        tauri_build::build();
    }
}
