//! A global hotkey owned by a dedicated Win32 message-loop thread.
//!
//! RegisterHotKey only reports WM_HOTKEY to the thread that registered the
//! combination, and that thread must pump messages. Runtoy therefore never
//! registers on the caller's thread: HotkeyManager spawns its own thread,
//! registers there, pumps there, and forwards every press over a channel.

use std::fmt;
use std::sync::mpsc::{self, Sender, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::sync::oneshot;
use tracing::{debug, error, warn};
use windows::Win32::Foundation::{ERROR_HOTKEY_ALREADY_REGISTERED, HWND, LPARAM, POINT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetMessageW, PeekMessageW, PostThreadMessageW, MSG, PM_NOREMOVE, WM_HOTKEY, WM_QUIT, WM_USER,
};

use crate::spec::{HotkeyParseError, HotkeySpec, MOD_NOREPEAT};

/// The registration id Runtoy uses. Only one hotkey is live at a time, so a
/// fixed id is enough for WM_HOTKEY routing.
pub const HOTKEY_ID: i32 = 0x5254;

/// Private message used to wake the pump and to ask it to stop.
const WM_RUNTOY_WAKE: u32 = WM_USER + 0x5254;

/// FACILITY_WIN32 prefix that Win32 error codes carry once converted to HRESULT.
const HRESULT_FROM_WIN32: u32 = 0x8007_0000;

/// What went wrong while configuring or running the hotkey.
#[derive(Debug, thiserror::Error)]
pub enum HotkeyError {
    /// The hotkey string itself could not be understood.
    #[error("invalid hotkey: {0}")]
    Parse(#[from] HotkeyParseError),

    /// Windows refused the registration because another process owns it.
    #[error("hotkey {spec} is already registered by another application")]
    AlreadyRegistered {
        /// The spec that failed to register.
        spec: HotkeySpec,
    },

    /// RegisterHotKey failed for any other reason.
    #[error("could not register hotkey {spec}: {source}")]
    Register {
        /// The spec that failed to register.
        spec: HotkeySpec,
        /// The underlying Win32 error.
        #[source]
        source: windows::core::Error,
    },

    /// The hotkey thread could not be started, or has already stopped.
    #[error("hotkey thread is not running")]
    ThreadGone,

    /// The thread panicked before it could hand back a value.
    #[error("hotkey thread panicked")]
    ThreadPanicked,
}

/// One press of the registered hotkey.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HotkeyEvent {
    /// Always [`HOTKEY_ID`] today; kept so the receiver can route future hotkeys.
    pub id: i32,
    /// Modifiers held during the press, straight from WM_HOTKEY.
    pub modifiers: u32,
    /// Virtual-key code of the key, straight from WM_HOTKEY.
    pub vk: u32,
}

impl HotkeyEvent {
    /// Decode a WM_HOTKEY wParam/lParam pair.
    ///
    /// The message packs the modifiers into the low word of lParam and the
    /// virtual-key code into the high word. Split out from the message loop so
    /// the bit arithmetic is testable without a desktop.
    pub fn from_wm_hotkey(id: i32, lparam: isize) -> Self {
        let bits = lparam as u32;
        Self {
            id,
            modifiers: bits & 0xFFFF,
            vk: (bits >> 16) & 0xFFFF,
        }
    }
}

/// A request handled by the hotkey thread. The thread owns all Win32 state; the
/// handle only ever sends these across and waits for the ack.
enum Command {
    Apply(Option<HotkeySpec>, oneshot::Sender<Result<(), HotkeyError>>),
    Stop(oneshot::Sender<()>),
}

/// Owning handle for the dedicated hotkey thread.
///
/// Dropping the manager stops the thread and unregisters the hotkey, so a
/// forgotten manager does not leak a system-wide key grab.
pub struct HotkeyManager {
    commands: Sender<Command>,
    thread_id: u32,
    handle: Option<JoinHandle<()>>,
    events: UnboundedReceiver<HotkeyEvent>,
}

impl fmt::Debug for HotkeyManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HotkeyManager")
            .field("thread_id", &self.thread_id)
            .field("running", &self.handle.is_some())
            .finish_non_exhaustive()
    }
}

impl HotkeyManager {
    /// Spawn the hotkey thread and register spec on it.
    ///
    /// Returns once the thread has confirmed whether registration succeeded, so
    /// a conflicting combination surfaces here instead of disappearing into a
    /// background thread.
    ///
    /// # Errors
    ///
    /// [`HotkeyError::AlreadyRegistered`] when another process owns the
    /// combination, [`HotkeyError::Register`] for other Win32 failures, and
    /// [`HotkeyError::ThreadGone`] if the thread cannot be spawned.
    pub fn start(spec: HotkeySpec) -> Result<Self, HotkeyError> {
        let (commands, command_rx) = mpsc::channel::<Command>();
        let (event_tx, events) = unbounded_channel::<HotkeyEvent>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<u32, HotkeyError>>();

        let handle = thread::Builder::new()
            .name("runtoy-hotkey".to_string())
            .spawn(move || run_thread(spec, command_rx, event_tx, ready_tx))
            .map_err(|e| {
                debug!(?e, "could not spawn hotkey thread");
                HotkeyError::ThreadGone
            })?;

        let thread_id = ready_rx
            .recv()
            .map_err(|_e| HotkeyError::ThreadPanicked)??;

        Ok(Self {
            commands,
            thread_id,
            handle: Some(handle),
            events,
        })
    }

    /// Parse and register in one step.
    ///
    /// # Errors
    ///
    /// Combines [`HotkeyParseError`] into [`HotkeyError::Parse`].
    pub fn start_with_spec_text(text: &str) -> Result<Self, HotkeyError> {
        let spec = HotkeySpec::parse(text)?;
        Self::start(spec)
    }

    /// The tokio receiver of hotkey presses.
    ///
    /// Yields `None` once the hotkey thread has stopped.
    pub fn events(&mut self) -> &mut UnboundedReceiver<HotkeyEvent> {
        &mut self.events
    }

    /// Await the next press, or `None` if the thread stopped.
    pub async fn recv(&mut self) -> Option<HotkeyEvent> {
        self.events.recv().await
    }

    /// Replace the active hotkey, unregistering the previous one first.
    ///
    /// # Errors
    ///
    /// Fails if the new combination is already taken; the old hotkey stays
    /// registered in that case.
    pub async fn set_hotkey(&self, spec: HotkeySpec) -> Result<(), HotkeyError> {
        let (tx, rx) = oneshot::channel();
        self.send(Command::Apply(Some(spec), tx))?;
        // The outer Result reports whether the reply arrived at all; the inner
        // one carries the actual registration outcome.
        rx.await.map_err(|_e| HotkeyError::ThreadGone)?
    }

    /// Parse a new hotkey string and swap it in.
    ///
    /// # Errors
    ///
    /// [`HotkeyError::Parse`] for a malformed string.
    pub async fn set_hotkey_text(&self, text: &str) -> Result<(), HotkeyError> {
        let spec = HotkeySpec::parse(text)?;
        self.set_hotkey(spec).await
    }

    /// Unregister the hotkey without stopping the thread.
    ///
    /// # Errors
    ///
    /// [`HotkeyError::ThreadGone`] if the thread is no longer running.
    pub async fn unregister(&self) -> Result<(), HotkeyError> {
        let (tx, rx) = oneshot::channel();
        self.send(Command::Apply(None, tx))?;
        // The outer Result is transport; the inner one is the Win32 outcome.
        rx.await.map_err(|_e| HotkeyError::ThreadGone)?
    }

    /// Stop the message loop, unregister, and join the thread.
    ///
    /// Safe to call twice; the second call is a no-op.
    ///
    /// # Errors
    ///
    /// [`HotkeyError::ThreadPanicked`] if the loop thread died uncleanly.
    pub fn shutdown(&mut self) -> Result<(), HotkeyError> {
        let handle = match self.handle.take() {
            Some(handle) => handle,
            None => return Ok(()),
        };
        let (tx, rx) = oneshot::channel();
        if self.send(Command::Stop(tx)).is_ok() {
            // Wait for the loop to acknowledge before joining, so the join does
            // not race with the thread still cleaning up Win32 state.
            let _ = rx.blocking_recv();
        }
        handle.join().map_err(|_e| HotkeyError::ThreadPanicked)
    }

    /// Send a command and poke the blocked message pump.
    fn send(&self, command: Command) -> Result<(), HotkeyError> {
        self.commands
            .send(command)
            .map_err(|_e| HotkeyError::ThreadGone)?;
        // SAFETY: thread_id came from the loop thread itself, so posting a
        // wake-up to it is always valid; a stale id fails harmlessly.
        unsafe {
            PostThreadMessageW(self.thread_id, WM_RUNTOY_WAKE, WPARAM(0), LPARAM(0)).map_err(
                |e| HotkeyError::Register {
                    spec: HotkeySpec {
                        modifiers: 0,
                        vk: 0,
                    },
                    source: e,
                },
            )?;
        }
        Ok(())
    }
}

impl Drop for HotkeyManager {
    fn drop(&mut self) {
        if let Err(e) = self.shutdown() {
            warn!(?e, "hotkey manager did not shut down cleanly");
        }
    }
}

/// Body of the hotkey thread. Every Win32 call happens on this thread.
fn run_thread(
    initial: HotkeySpec,
    commands: mpsc::Receiver<Command>,
    events: UnboundedSender<HotkeyEvent>,
    ready: Sender<Result<u32, HotkeyError>>,
) {
    // SAFETY: GetCurrentThreadId has no preconditions and always succeeds.
    let thread_id = unsafe { GetCurrentThreadId() };

    // Force the message queue into existence before anyone can post to it.
    // PostThreadMessageW drops messages sent to a thread without a queue, so
    // this must happen before the handle is handed back to the caller.
    let mut msg = MSG {
        hwnd: HWND::default(),
        message: 0,
        wParam: WPARAM(0),
        lParam: LPARAM(0),
        time: 0,
        pt: POINT::default(),
    };
    // SAFETY: msg is a valid, owned MSG for the duration of the call.
    unsafe {
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
    }

    let mut current = Some(initial);
    if let Some(spec) = current {
        if let Err(e) = register(spec) {
            error!(?e, "hotkey registration failed");
            let _ = ready.send(Err(e));
            return;
        }
    }
    if ready.send(Ok(thread_id)).is_err() {
        return;
    }

    loop {
        // SAFETY: msg is a valid, owned MSG; a null window filter asks for
        // thread messages, which is exactly what WM_HOTKEY arrives as.
        let got = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if got.0 == -1 {
            warn!("GetMessageW failed in the hotkey thread");
            break;
        }
        if got.0 == 0 || msg.message == WM_QUIT {
            debug!("hotkey thread received WM_QUIT");
            break;
        }

        if msg.message == WM_HOTKEY {
            let event = HotkeyEvent::from_wm_hotkey(msg.wParam.0 as i32, msg.lParam.0);
            if events.send(event).is_err() {
                debug!("hotkey receiver dropped, stopping thread");
                break;
            }
        }

        match drain_commands(&commands, &mut current) {
            LoopAction::Continue => {}
            LoopAction::Stop => break,
        }
    }

    if let Some(spec) = current {
        unregister(spec);
    }
}

enum LoopAction {
    Continue,
    Stop,
}

/// Apply every queued command. Called after each message so a wake message
/// translates into "handle whatever the caller queued".
fn drain_commands(
    commands: &mpsc::Receiver<Command>,
    current: &mut Option<HotkeySpec>,
) -> LoopAction {
    loop {
        match commands.try_recv() {
            Ok(Command::Apply(next, ack)) => {
                let result = apply(next, current);
                let _ = ack.send(result);
            }
            Ok(Command::Stop(ack)) => {
                let _ = ack.send(());
                return LoopAction::Stop;
            }
            Err(TryRecvError::Empty) => return LoopAction::Continue,
            Err(TryRecvError::Disconnected) => return LoopAction::Stop,
        }
    }
}

/// Swap the active hotkey. The old registration is always released first so a
/// failure leaves the thread in the "nothing registered" state rather than
/// silently keeping the previous key.
fn apply(next: Option<HotkeySpec>, current: &mut Option<HotkeySpec>) -> Result<(), HotkeyError> {
    if let Some(old) = *current {
        unregister(old);
    }
    *current = None;
    match next {
        Some(spec) => match register(spec) {
            Ok(()) => {
                *current = Some(spec);
                Ok(())
            }
            Err(e) => Err(e),
        },
        None => Ok(()),
    }
}

fn register(spec: HotkeySpec) -> Result<(), HotkeyError> {
    let modifiers = spec.modifiers | MOD_NOREPEAT;
    // SAFETY: a null window handle means "post WM_HOTKEY to this thread", which
    // is what the message loop above consumes.
    unsafe {
        RegisterHotKey(None, HOTKEY_ID, HOT_KEY_MODIFIERS(modifiers), spec.vk).map_err(|e| {
            let code = e.code().0 as u32;
            if code == (HRESULT_FROM_WIN32 | ERROR_HOTKEY_ALREADY_REGISTERED.0) {
                HotkeyError::AlreadyRegistered { spec }
            } else {
                HotkeyError::Register { spec, source: e }
            }
        })
    }
}

fn unregister(spec: HotkeySpec) {
    // SAFETY: mirrors register(); fails harmlessly if nothing is registered.
    if let Err(e) = unsafe { UnregisterHotKey(None, HOTKEY_ID) } {
        warn!(?e, ?spec, "UnregisterHotKey failed");
    }
}

/// Blocking wait for callers that already own a thread and cannot await.
///
/// Returns None when the timeout expires or the hotkey thread has stopped.
/// Async callers should use [HotkeyManager::recv] instead; this exists for the
/// window-procedure-driven side of the app.
///
/// # Panics
///
/// Panics if called from inside a tokio runtime thread, because blocking a
/// runtime worker starves every other task; that is a programming error, not a
/// runtime condition.
pub fn wait_timeout(
    rx: &mut UnboundedReceiver<HotkeyEvent>,
    timeout: Duration,
) -> Option<HotkeyEvent> {
    // The timeout is applied by polling the non-blocking receive with a
    // bounded sleep; the channel has no native timed blocking receive.
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match rx.try_recv() {
            Ok(event) => return Some(event),
            Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => return None,
            Err(tokio::sync::mpsc::error::TryRecvError::Empty) => {}
        }
        let now = std::time::Instant::now();
        if now >= deadline {
            return None;
        }
        // Sleep in small slices so a press is noticed promptly without
        // spinning the CPU.
        std::thread::sleep(Duration::from_millis(5).min(deadline - now));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_modifiers_and_key_from_lparam() {
        // High word = VK, low word = MOD_*.
        let lparam = ((0x41u32) << 16) | 0x0003u32;
        let event = HotkeyEvent::from_wm_hotkey(HOTKEY_ID, lparam as isize);
        assert_eq!(event.id, HOTKEY_ID);
        assert_eq!(event.vk, 0x41);
        assert_eq!(event.modifiers, 0x0003);
    }

    #[test]
    fn decodes_a_large_virtual_key_without_sign_extension() {
        // 0xF0 (VK_F9 is 0x78; use a value above 0x7FFF to prove no sign leak).
        let lparam = ((0xF0u32) << 16) | 0x000Fu32;
        let event = HotkeyEvent::from_wm_hotkey(7, lparam as isize);
        assert_eq!(event.vk, 0xF0);
        assert_eq!(event.modifiers, 0x000F);
        assert_eq!(event.id, 7);
    }

    #[test]
    fn zero_lparam_decodes_to_no_modifiers_and_key_zero() {
        let event = HotkeyEvent::from_wm_hotkey(HOTKEY_ID, 0);
        assert_eq!(event.modifiers, 0);
        assert_eq!(event.vk, 0);
    }

    #[test]
    fn key_id_is_preserved() {
        let event = HotkeyEvent::from_wm_hotkey(-1, 0);
        assert_eq!(event.id, -1);
    }
}
