//! Global hotkey bridge.
//!
//! `runtoy-hotkey` registers the hotkey on its own Win32 message-loop thread and
//! delivers events over a tokio channel. Tauri owns the GUI thread and its own
//! event loop, and window calls (`show`, `set_focus`) must happen on that GUI
//! thread. This module is the seam between the two:
//!
//! * a small current-thread tokio runtime pumps [`HotkeyEvent`]s;
//! * each event is forwarded to the Tauri window with
//!   [`tauri::WebviewWindow::run_on_main_thread`], which is the only supported
//!   way to touch a window from a non-GUI thread.
//!
//! The runtime lives for the whole process. Dropping it would stop the hotkey
//! from ever firing again, so it is leaked deliberately with `mem::forget` on a
//! detached thread rather than being tied to a variable that could go out of
//! scope when `setup` returns.

use std::thread;

use runtoy_hotkey::{HotkeyManager, HotkeySpec};
use tauri::{AppHandle, Manager, WebviewWindow};

/// Register the global hotkey and start forwarding presses to `window`.
///
/// Returns the error message when the hotkey could not be parsed or registered,
/// so the caller can surface it as a startup warning instead of failing to
/// start: a palette without a hotkey is still usable from the taskbar.
pub fn install(window: &WebviewWindow, hotkey: &str) -> Result<(), String> {
    let spec = HotkeySpec::parse(hotkey).map_err(|error| {
        format!("invalid hotkey {hotkey:?}: {error}")
    })?;

    let manager = HotkeyManager::start(spec)
        .map_err(|error| format!("could not register hotkey {hotkey:?}: {error}"))?;

    let app: AppHandle = window.app_handle().clone();

    // The receiver must be pumped somewhere. A dedicated thread with its own
    // single-threaded runtime keeps that cost off the GUI thread.
    thread::Builder::new()
        .name("runtoy-hotkey-bridge".to_string())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => {
                    tracing::error!(%error, "could not build the hotkey runtime");
                    return;
                }
            };

            runtime.block_on(pump(manager, app));
        })
        .map_err(|error| format!("could not spawn the hotkey bridge: {error}"))?;

    Ok(())
}

/// Forward every hotkey press into a show-or-hide toggle on the GUI thread.
async fn pump(mut manager: HotkeyManager, app: AppHandle) {
    while let Some(event) = manager.recv().await {
        tracing::debug!(id = event.id, "hotkey pressed");

        let app = app.clone();
        // Toggling on the GUI thread keeps the visible/hidden decision and the
        // window call in one place, so two fast presses cannot interleave.
        if let Err(error) = app.clone().run_on_main_thread(move || {
            toggle(&app);
        }) {
            tracing::warn!(%error, "could not dispatch the hotkey to the GUI thread");
        }
    }

    tracing::warn!("hotkey event stream ended; the hotkey will no longer fire");
}

/// Show and focus the palette, or hide it when it is already visible.
fn toggle(app: &AppHandle) {
    let Some(window) = app.get_webview_window(crate::window::PALETTE_LABEL) else {
        tracing::warn!("hotkey fired but the palette window is gone");
        return;
    };

    // is_visible() reflects the real window state, which is what makes the
    // toggle correct even after the user hid the palette some other way.
    let visible = window.is_visible().unwrap_or(false);
    if visible {
        if let Err(error) = window.hide() {
            tracing::warn!(%error, "could not hide the palette");
        }
        return;
    }

    if let Err(error) = window.show() {
        tracing::warn!(%error, "could not show the palette");
    }
    if let Err(error) = window.set_focus() {
        tracing::warn!(%error, "could not focus the palette");
    }
}
