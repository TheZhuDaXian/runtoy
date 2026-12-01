//! The Tauri 2 front end: a transparent, borderless, topmost palette window.
//!
//! This module is the only place that knows Tauri exists. It does four things and
//! nothing else:
//!
//! 1. builds the window from `tauri.conf.json`;
//! 2. forwards WebView messages into [`crate::app::Palette::handle`];
//! 3. applies the resulting [`PaletteEffect`]s to the real window;
//! 4. asks [`runtoy_window`] for the Win32 work (centring, topmost, focus).
//!
//! Everything about *what* to show lives upstream. If the IME spike says Tauri's
//! transparent window cannot host a Chinese IME properly, this file and `ui/` are
//! the only things that have to be thrown away.
//!
//! Window chrome (transparent, decorations, alwaysOnTop, skipTaskbar) is declared
//! in `tauri.conf.json` rather than set through API calls here. Declarative config
//! is applied by Tauri before the window is created, which is both more reliable
//! and far less API surface to get wrong in a crate that cannot be compiled
//! locally.

use std::sync::{Arc, Mutex};

use tauri::{AppHandle, Emitter, Manager, WebviewWindow};

use runtoy_window::{
    center_on_work_area, enable_per_monitor_dpi_awareness, monitor_under_cursor, VerticalAnchor,
};

use crate::app::Palette;
use crate::bridge::EffectView;
use crate::bridge::{BridgeMessage, BridgeResponse};
use crate::view::PaletteEffect;

/// The window label used in `tauri.conf.json`.
pub const PALETTE_LABEL: &str = "palette";

/// The event name the front end listens on for a new frame.
pub const FRAME_EVENT: &str = "runtoy://frame";

/// Whether a global hotkey can bring the palette back after it is hidden.
///
/// Flip this to true in the same commit that wires [`crate::window`]'s TODO for
/// `runtoy_hotkey`. Until then hiding on focus loss would strand the window:
/// the user clicks elsewhere once and has no way to reopen the palette short of
/// restarting the process.
const HOTKEY_WIRED: bool = true;

/// Palette width in device-independent pixels.
pub const PALETTE_WIDTH: i32 = 720;

/// Palette height in device-independent pixels.
pub const PALETTE_HEIGHT: i32 = 460;

/// The palette height when only the search box is shown.
///
/// TODO(ui): switch between the two when `PanelMode::CompactSearchBox` is selected.
/// Panel shape is not dock position: the dock is a separate window with its own
/// lifecycle.
pub const PALETTE_COMPACT_HEIGHT: i32 = 96;

/// Shared palette state behind one mutex.
///
/// Every operation is short (an in-memory search or one shell call) and events
/// arrive one keystroke at a time, so a plain mutex is more predictable here than
/// a channel pair.
pub type SharedPalette = Arc<Mutex<Palette>>;

/// The config store, shared with the IPC command so settings can be persisted.
///
/// `None` when the config directory could not be located: settings still apply to
/// the running app, they just are not written anywhere.
pub struct SharedStore(pub Option<Arc<runtoy_config::ConfigStore>>);

impl SharedStore {
    /// Borrow the store, if startup managed to reach one.
    pub fn get(&self) -> Option<&runtoy_config::ConfigStore> {
        self.0.as_deref()
    }
}

/// Build the shared palette handle.
pub fn shared(palette: Palette) -> SharedPalette {
    Arc::new(Mutex::new(palette))
}

/// The palette height for the given panel shape.
pub fn panel_height(compact: bool) -> i32 {
    if compact {
        PALETTE_COMPACT_HEIGHT
    } else {
        PALETTE_HEIGHT
    }
}

/// Where the palette sits vertically inside its work area.
///
/// A quarter of the way down is what PowerToys' spotlight does: near where the
/// eye already is, not floating in the middle of the screen.
pub fn anchor() -> VerticalAnchor {
    VerticalAnchor::Quarter
}

/// Take the palette state, tolerating a poisoned lock.
///
/// A panicking handler must not disable the palette permanently; the state behind
/// the lock is a plain value and is still consistent.
fn lock(state: &SharedPalette) -> std::sync::MutexGuard<'_, Palette> {
    match state.lock() {
        Ok(guard) => guard,
        Err(poisoned) => {
            tracing::error!("palette state was poisoned; recovering");
            poisoned.into_inner()
        }
    }
}

/// Handle one message from the WebView and answer with the next frame.
///
/// Public so the IPC command and any future test harness share one code path.
pub fn dispatch(state: &SharedPalette, message: BridgeMessage) -> BridgeResponse {
    dispatch_with_store(state, None, message)
}

/// Same as [`dispatch`], but can persist settings when a store is supplied.
///
/// The store is optional because the test harness and the frameless paths do not
/// own one; without it a settings change still applies to the running app, it
/// just is not written to disk.
pub fn dispatch_with_store(
    state: &SharedPalette,
    store: Option<&runtoy_config::ConfigStore>,
    message: BridgeMessage,
) -> BridgeResponse {
    let mut palette = lock(state);

    // Settings messages are answered here rather than through the event
    // vocabulary: they read or change configuration, not the result list.
    if let BridgeMessage::GetConfig = &message {
        let mut frame = BridgeResponse::new(palette.snapshot(), &[PaletteEffect::Render]);
        frame.config = Some(crate::bridge::SettingsView::from_config(palette.config()));
        return frame;
    }

    if let BridgeMessage::SetConfig(patch) = &message {
        let mut config = palette.config().clone();
        let applied = crate::settings::apply(&mut config, patch);
        let effects = palette.set_config(config.clone());

        if let Some(store) = store {
            if let Err(error) = store.save(&config) {
                tracing::warn!(%error, "settings changed but could not be saved");
            }
        }

        tracing::info!(
            appearance = applied.appearance,
            limit = applied.limit,
            hotkey = applied.hotkey,
            "settings updated"
        );

        // Echo the effective values back: a rejected value (out of range, an
        // unknown palette name) must not leave the form showing what the user
        // typed when the app is running with something else.
        let mut frame = BridgeResponse::new(palette.snapshot(), &effects);
        frame.config = Some(crate::bridge::SettingsView::from_config(palette.config()));
        return frame;
    }

    match message.to_event() {
        // `Ready` carries no user intent: answer with a frame, change nothing.
        None => BridgeResponse::new(palette.snapshot(), &[PaletteEffect::Render]),
        Some(event) => {
            let effects = palette.handle(event);
            BridgeResponse::new(palette.snapshot(), &effects)
        }
    }
}

/// Send a frame to the WebView.
fn push_frame(window: &WebviewWindow, response: &BridgeResponse) {
    if let Err(error) = window.emit(FRAME_EVENT, response.to_json()) {
        tracing::warn!(%error, "could not deliver a frame to the WebView");
    }
}

/// Show, place and focus the palette on the monitor under the pointer.
fn show_palette(window: &WebviewWindow) {
    use runtoy_window::HasHwnd;

    match HasHwnd::hwnd(window) {
        Ok(hwnd) => match monitor_under_cursor() {
            Ok(monitor) => {
                if let Err(error) = center_on_work_area(
                    hwnd,
                    monitor.work_area,
                    PALETTE_WIDTH,
                    PALETTE_HEIGHT,
                    anchor(),
                ) {
                    tracing::warn!(%error, "could not place the palette");
                }
            }
            Err(error) => tracing::warn!(%error, "could not determine the cursor monitor"),
        },
        Err(error) => tracing::warn!(%error, "palette window handle is unavailable"),
    }

    if let Err(error) = window.show() {
        tracing::warn!(%error, "could not show the palette");
        return;
    }
    if let Err(error) = window.set_focus() {
        tracing::warn!(%error, "could not focus the palette");
    }
}

/// Apply the window-level effects, then render.
///
/// Takes the flattened [`EffectView`] rather than [`PaletteEffect`] because that
/// is what a [`BridgeResponse`] already carries: the frame is built once for both
/// the WebView and this function.
fn apply_window_effects(window: &WebviewWindow, effects: &[EffectView]) {
    for effect in effects {
        match effect {
            EffectView::ShowWindow => show_palette(window),
            EffectView::HideWindow => {
                if let Err(error) = window.hide() {
                    tracing::warn!(%error, "could not hide the palette");
                }
            }
            // Notify/Report reach the user through the snapshot's `notice` field;
            // the WebView renders them, so there is no window work to do.
            EffectView::Render | EffectView::Notify { .. } | EffectView::Report { .. } => {}
        }
    }
}

/// Handle a message and push the resulting frame to the WebView.
pub fn handle_and_render(window: &WebviewWindow, state: &SharedPalette, message: BridgeMessage) {
    let response = dispatch(state, message);
    apply_window_effects(window, &response.effects);
    push_frame(window, &response);
}

/// The IPC command the WebView calls.
///
/// Returns the serialised [`BridgeResponse`] as well as emitting it, so the
/// caller's promise resolves with the frame even if an event listener was not yet
/// attached — which is exactly the race the first frame would otherwise lose.
#[tauri::command]
fn runtow_dispatch(
    window: WebviewWindow,
    state: tauri::State<'_, SharedPalette>,
    store: tauri::State<'_, SharedStore>,
    message: BridgeMessage,
) -> Result<String, String> {
    let response = dispatch_with_store(state.inner(), store.get(), message);
    apply_window_effects(&window, &response.effects);
    Ok(response.to_json())
}

/// The hotkey string the user configured, read from the managed palette.
///
/// Falls back to the PowerToys-compatible default when the state lock is
/// poisoned; a startup warning beats refusing to register any hotkey at all.
fn state_config_hotkey(app: &tauri::AppHandle) -> String {
    let state = app.state::<SharedPalette>();
    let configured = match state.lock() {
        Ok(palette) => palette.config().hotkey.clone(),
        Err(poisoned) => {
            tracing::warn!("palette state was poisoned; using the default hotkey");
            poisoned.into_inner().config().hotkey.clone()
        }
    };
    configured
}

/// Fetch the first frame and push it to the WebView.
///
/// The page pulls its own first frame (`requestFrame()` at the end of ui/main.js),
/// so this exists only for the path where the host wants to push unprompted.
/// Tauri 2 has no `on_page_load` on a built `WebviewWindow` - the hook lives on
/// `WebviewWindowBuilder` - and the window here comes from tauri.conf.json, so
/// the page-driven pull is what actually runs.
fn bootstrap(window: &WebviewWindow) {
    let app = window.app_handle();
    let state = app.state::<SharedPalette>();
    let response = dispatch(state.inner(), BridgeMessage::Ready);
    push_frame(window, &response);
}

/// Build the Tauri application and run it.
///
/// Never returns on success, which is the normal shape of a GUI entry point.
pub fn run(palette: Palette, store: Option<runtoy_config::ConfigStore>) -> Result<(), String> {
    // Must happen before any window exists, or a mixed-DPI desk places the
    // palette with the wrong scale factor.
    if let Err(error) = enable_per_monitor_dpi_awareness() {
        tracing::warn!(%error, "per-monitor DPI awareness could not be enabled");
    }

    let state = shared(palette);

    tauri::Builder::default()
        .manage(state)
        .manage(SharedStore(store.map(Arc::new)))
        .invoke_handler(tauri::generate_handler![runtow_dispatch])
        .setup(|app| {
            let window = app
                .get_webview_window(PALETTE_LABEL)
                .ok_or("palette window is missing from tauri.conf.json")?;

            // Register the global hotkey first: if it fails (another app owns
            // the combination) the palette must still open, with a warning.
            let hotkey = state_config_hotkey(app.handle());
            match crate::hotkey::install(&window, &hotkey) {
                Ok(()) => tracing::info!(%hotkey, "global hotkey registered"),
                Err(error) => tracing::warn!(%error, "global hotkey unavailable"),
            }

            // Open visibly on first launch. Once the hotkey is working the
            // palette is normally summoned with it, but a freshly installed app
            // that starts with no window looks broken.
            show_palette(&window);
            bootstrap(&window);
            Ok(())
        })
        .on_window_event(|window, event| {
            // Hide on focus loss ONLY once the hotkey can bring the palette back.
            // Today the hotkey path is still a TODO, so hiding on blur would make
            // the window disappear on the first stray click with no way to
            // reopen it except restarting the app.
            if let tauri::WindowEvent::Focused(false) = event {
                if window.label() == PALETTE_LABEL && HOTKEY_WIRED {
                    if let Err(error) = window.hide() {
                        tracing::warn!(%error, "could not hide the palette on focus loss");
                    }
                }
            }
        })
        .run(tauri::generate_context!())
        .map_err(|error| format!("tauri failed to start: {error}"))
}

/// Emit a frame directly; kept for the hotkey path that has no incoming message.
pub fn render_current(app: &AppHandle, state: &SharedPalette) {
    if let Some(window) = app.get_webview_window(PALETTE_LABEL) {
        let response = dispatch(state, BridgeMessage::Ready);
        push_frame(&window, &response);
    }
}
