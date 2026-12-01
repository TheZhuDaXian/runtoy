//! Turning a [`Action`] into a real side effect.
//!
//! [`ActionExecutor`] is the only place in this crate that talks to Windows. Its
//! three externalities — shell-executing a path, writing the clipboard, and
//! starting a process — sit behind [`externals`] so that every other decision
//! (which verb, which handler, which error) is unit-testable without a desktop.
//!
//! # Internal actions
//!
//! `Action::Internal` is the escape hatch for "the app itself should do this",
//! e.g. opening a settings page. The payload is `"<key> [argument]\"`: the first
//! whitespace-separated token selects a registered handler and the remainder is
//! passed to it verbatim. An unregistered key is a hard error, never a silent
//! no-op: a typo in a built-in command must surface, not look like a dead key.

use std::collections::HashMap;
use std::path::Path;
use std::process::Command;

use runtoy_types::{Action, Item};

/// What an action actually did, for the UI to acknowledge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionOutcome {
    /// The shell opened a path or URL.
    Opened(String),
    /// Text was placed on the clipboard.
    Copied(usize),
    /// A process was started; holds its id when the OS reported one.
    Spawned(u32),
    /// An internal handler ran.
    Handled {
        /// The key that was dispatched.
        key: String,
        /// Whatever the handler reported.
        detail: String,
    },
    /// The item asked for nothing.
    Nothing,
}

impl ActionOutcome {
    /// A short sentence the palette can flash at the user.
    pub fn describe(&self) -> String {
        match self {
            ActionOutcome::Opened(what) => format!("Opened {what}"),
            ActionOutcome::Copied(count) => format!("Copied {count} characters"),
            ActionOutcome::Spawned(pid) => format!("Started process {pid}"),
            ActionOutcome::Handled { key, .. } => format!("Ran {key}"),
            ActionOutcome::Nothing => String::new(),
        }
    }
}

/// Why an action could not be performed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ExecuteError {
    /// The shell refused to open the path or URL.
    #[error("could not open {target:?}: {reason}")]
    OpenFailed {
        /// What was being opened.
        target: String,
        /// Why it failed.
        reason: String,
    },

    /// The clipboard could not be written.
    #[error("could not copy to the clipboard: {0}")]
    Clipboard(String),

    /// A process could not be started.
    #[error("could not start {program:?}: {reason}")]
    SpawnFailed {
        /// The program that was requested.
        program: String,
        /// Why it failed.
        reason: String,
    },

    /// The path handed to an action was empty.
    #[error("action {0} has an empty target")]
    EmptyTarget(&'static str),

    /// `Action::Internal` named a key nothing handles.
    #[error("no internal handler is registered for {key:?}")]
    UnknownInternal {
        /// The key that was looked up.
        key: String,
    },

    /// `Action::Internal` was empty.
    #[error("internal action has no key")]
    EmptyInternal,

    /// A registered handler returned an error.
    #[error("internal handler {key:?} failed: {reason}")]
    InternalFailed {
        /// The key that was dispatched.
        key: String,
        /// What the handler reported.
        reason: String,
    },

    /// The provider that owns the item rejected the execution.
    #[error("provider {provider:?} refused to run the item: {reason}")]
    ProviderRefused {
        /// Provider id.
        provider: String,
        /// What the provider reported.
        reason: String,
    },
}

/// The signature of an internal action handler.
///
/// The argument is everything after the key, already trimmed; it is empty when
/// the user typed only the key.
pub type InternalHandler = Box<dyn Fn(&str) -> Result<String, String> + Send + Sync>;

/// Executes actions. Holds the internal handler table.
///
/// Cheap to construct and reusable across palettes; it has no per-window state.
#[derive(Default)]
pub struct ActionExecutor {
    handlers: HashMap<String, InternalHandler>,
}

impl std::fmt::Debug for ActionExecutor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ActionExecutor")
            .field("handlers", &self.handler_keys())
            .finish()
    }
}

impl ActionExecutor {
    /// An executor with no internal handlers.
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a handler for an internal action key.
    ///
    /// Returns `false` when the key was already taken, so a built-in command
    /// cannot be silently overridden by a plugin.
    pub fn register_internal(&mut self, key: impl Into<String>, handler: InternalHandler) -> bool {
        let key = key.into();
        if self.handlers.contains_key(&key) {
            tracing::warn!(key = %key, "duplicate internal handler ignored");
            return false;
        }
        self.handlers.insert(key, handler);
        true
    }

    /// Register a simple handler from any closure-like function.
    ///
    /// Convenience wrapper so callers do not have to box by hand.
    pub fn register_fn<F>(&mut self, key: impl Into<String>, handler: F) -> bool
    where
        F: Fn(&str) -> Result<String, String> + Send + Sync + 'static,
    {
        self.register_internal(key, Box::new(handler))
    }

    /// True when a key has a handler.
    pub fn has_handler(&self, key: &str) -> bool {
        self.handlers.contains_key(key)
    }

    /// Every registered key, sorted, for diagnostics and settings UI.
    pub fn handler_keys(&self) -> Vec<&str> {
        let mut keys: Vec<&str> = self.handlers.keys().map(|key| key.as_str()).collect();
        keys.sort_unstable();
        keys
    }

    /// Perform an action.
    pub fn execute(&self, action: &Action) -> Result<ActionOutcome, ExecuteError> {
        match action {
            Action::Open(path) => self.open_path(path),
            Action::OpenUrl(url) => self.open_url(url),
            Action::CopyText(text) => self.copy_text(text),
            Action::Spawn { program, args } => self.spawn(program, args),
            Action::Internal(payload) => self.run_internal(payload),
            Action::None => Ok(ActionOutcome::Nothing),
        }
    }

    /// Perform the action of a selected item.
    ///
    /// The item's own provider gets a veto and a chance to act first, which is
    /// what [`runtoy_types::Provider::execute`] is for. Only when it returns
    /// `Ok(())` does the palette perform the [`Action`] itself.
    pub fn execute_item(
        &self,
        registry: &crate::registry::ProviderRegistry,
        item: &Item,
    ) -> Result<ActionOutcome, ExecuteError> {
        // An item names its provider in `source`; a source with no provider is
        // normal (synthetic rows), so it simply proceeds to the action.
        if let Some(provider) = registry.provider(&item.source) {
            if let Err(reason) = provider.execute(item) {
                return Err(ExecuteError::ProviderRefused {
                    provider: provider.id().to_string(),
                    reason,
                });
            }
        }
        self.execute(&item.action)
    }

    /// Open a filesystem path with the shell.
    fn open_path(&self, path: &Path) -> Result<ActionOutcome, ExecuteError> {
        if path.as_os_str().is_empty() {
            return Err(ExecuteError::EmptyTarget("Open"));
        }
        externals::shell_execute(&path.to_string_lossy(), externals::Verb::Open).map_err(
            |reason| ExecuteError::OpenFailed {
                target: path.display().to_string(),
                reason,
            },
        )?;
        Ok(ActionOutcome::Opened(path.display().to_string()))
    }

    /// Open a URL with the shell.
    fn open_url(&self, url: &str) -> Result<ActionOutcome, ExecuteError> {
        if url.trim().is_empty() {
            return Err(ExecuteError::EmptyTarget("OpenUrl"));
        }
        externals::shell_execute(url, externals::Verb::Open).map_err(|reason| {
            ExecuteError::OpenFailed {
                target: url.to_string(),
                reason,
            }
        })?;
        Ok(ActionOutcome::Opened(url.to_string()))
    }

    /// Put literal text on the clipboard.
    fn copy_text(&self, text: &str) -> Result<ActionOutcome, ExecuteError> {
        externals::write_clipboard_text(text).map_err(ExecuteError::Clipboard)?;
        Ok(ActionOutcome::Copied(text.chars().count()))
    }

    /// Start a program without a shell.
    fn spawn(&self, program: &Path, args: &[String]) -> Result<ActionOutcome, ExecuteError> {
        if program.as_os_str().is_empty() {
            return Err(ExecuteError::EmptyTarget("Spawn"));
        }
        // Dropping the Child detaches it: the launcher must not be the parent that
        // reaps a long-running program, and it must not wait for it either.
        let child = Command::new(program).args(args).spawn().map_err(|error| {
            ExecuteError::SpawnFailed {
                program: program.display().to_string(),
                reason: error.to_string(),
            }
        })?;
        Ok(ActionOutcome::Spawned(child.id()))
    }

    /// Dispatch an internal action key.
    fn run_internal(&self, payload: &str) -> Result<ActionOutcome, ExecuteError> {
        let trimmed = payload.trim();
        if trimmed.is_empty() {
            return Err(ExecuteError::EmptyInternal);
        }
        let (key, argument) = match trimmed.split_once(char::is_whitespace) {
            Some((key, rest)) => (key, rest.trim()),
            None => (trimmed, ""),
        };

        let Some(handler) = self.handlers.get(key) else {
            tracing::warn!(key = %key, "internal action has no handler");
            return Err(ExecuteError::UnknownInternal {
                key: key.to_string(),
            });
        };

        let detail = handler(argument).map_err(|reason| ExecuteError::InternalFailed {
            key: key.to_string(),
            reason,
        })?;
        Ok(ActionOutcome::Handled {
            key: key.to_string(),
            detail,
        })
    }
}

/// Everything that actually touches the outside world.
///
/// Split out so the dispatch logic above can be tested on any machine, and so a
/// future headless test harness can swap the implementation.
pub mod externals {
    /// Which shell verb to use.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Verb {
        /// "open" — the default association.
        Open,
        /// "runas" — elevated.
        RunAs,
    }

    impl Verb {
        /// The verb as a wide-string literal source.
        pub fn as_str(self) -> &'static str {
            match self {
                Verb::Open => "open",
                Verb::RunAs => "runas",
            }
        }
    }

    /// Ask the shell to open a path or URL.
    ///
    /// Returns the failure reason on error. Success is `ShellExecuteW`'s
    /// documented "greater than 32" rule rather than an HRESULT.
    #[cfg(target_os = "windows")]
    pub fn shell_execute(target: &str, verb: Verb) -> Result<(), String> {
        use windows::core::PCWSTR;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        let operation = wide(verb.as_str());
        let file = wide(target);

        // SAFETY: both wide buffers are NUL-terminated and outlive the call;
        // the remaining parameters are null/0 by design, and the function is
        // called on the thread that owns no window state it depends on.
        let result = unsafe {
            ShellExecuteW(
                None,
                PCWSTR(operation.as_ptr()),
                PCWSTR(file.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };

        // ShellExecuteW's documented contract: it returns an HINSTANCE-shaped
        // value above 32 on success and a legacy error code at or below 32. It is
        // neither an HRESULT nor a BOOL, so neither `ok()` nor `as_bool()` apply.
        let code = result.0 as isize;
        if code > 32 {
            Ok(())
        } else {
            // SAFETY: GetLastError reads thread-local state and has no
            // preconditions; it is called immediately after the failing API.
            let last = unsafe { windows::Win32::Foundation::GetLastError().0 };
            Err(format!(
                "ShellExecuteW returned {code} (Win32 error {last})"
            ))
        }
    }

    /// Non-Windows stub so the crate still builds for tests elsewhere.
    #[cfg(not(target_os = "windows"))]
    pub fn shell_execute(target: &str, _verb: Verb) -> Result<(), String> {
        Err(format!("opening {target:?} is only implemented on Windows"))
    }

    /// Replace the clipboard contents with `text` as UTF-16.
    ///
    /// `CF_UNICODETEXT` is 13 on every Win32 version; the constant is written
    /// out because the `windows` crate binds it in a module this crate would
    /// otherwise have to enable a whole feature for.
    #[cfg(target_os = "windows")]
    pub fn write_clipboard_text(text: &str) -> Result<(), String> {
        use windows::Win32::Foundation::{GlobalFree, HANDLE};
        use windows::Win32::System::DataExchange::{
            CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
        };
        use windows::Win32::System::Memory::{
            GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE,
        };

        const CF_UNICODETEXT: u32 = 13;

        let buffer = wide(text);
        let bytes = std::mem::size_of_val(buffer.as_slice());

        // SAFETY: OpenClipboard takes no precondition beyond being on a thread;
        // the matching CloseClipboard runs on every exit path below.
        unsafe { OpenClipboard(None) }.map_err(|error| error.to_string())?;

        // A guard would be nicer, but the Windows calls are all raw; the closure
        // keeps the pairing visible in one place instead.
        let result = (|| -> Result<(), String> {
            // SAFETY: the call empties a clipboard this thread just opened.
            unsafe { EmptyClipboard() }.map_err(|error| error.to_string())?;

            // SAFETY: moveable allocation of a nonzero size; the handle is only
            // reinterpreted as HANDLE below, which is its documented ABI.
            let handle =
                unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes) }.map_err(|error| error.to_string())?;

            // SAFETY: the handle came from GlobalAlloc and is unlocked.
            let destination = unsafe { GlobalLock(handle) };
            if destination.is_null() {
                return Err("GlobalLock returned a null pointer".to_string());
            }
            // SAFETY: GlobalLock mapped at least `bytes` bytes of writable
            // memory (that is the size we allocated) and the source slice is
            // exactly that long.
            unsafe {
                std::ptr::copy_nonoverlapping(
                    buffer.as_ptr(),
                    destination.cast::<u16>(),
                    buffer.len(),
                )
            };

            // SAFETY: the handle is still locked exactly once.
            let _ = unsafe { GlobalUnlock(handle) };

            // SAFETY: HGLOBAL and HANDLE are both a single pointer, which is the
            // documented equivalence for clipboard ownership transfer.
            let raw = HANDLE(handle.0);
            // SAFETY: the memory is unlocked, so the system may take ownership.
            // SetClipboardData takes Option<HANDLE> in this generation of the
            // bindings, hence the Some.
            if unsafe { SetClipboardData(CF_UNICODETEXT, Some(raw)) }.is_err() {
                // Ownership was NOT transferred on failure, so the allocation is
                // still ours and must be released here.
                // SAFETY: the handle came from GlobalAlloc and was never freed;
                // SetClipboardData rejected it, so freeing it is exactly right.
                let _ = unsafe { GlobalFree(Some(handle)) };
                return Err("SetClipboardData rejected the text".to_string());
            }
            Ok(())
        })();

        // SAFETY: pairs with the OpenClipboard above.
        let _ = unsafe { CloseClipboard() };
        result
    }

    /// Non-Windows stub.
    #[cfg(not(target_os = "windows"))]
    pub fn write_clipboard_text(_text: &str) -> Result<(), String> {
        Err("the clipboard is only implemented on Windows".to_string())
    }

    /// UTF-16 encode with a trailing NUL, ready for a Win32 wide-string call.
    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Split a program-and-argument command line the way the shell would.
    ///
    /// Only used for the error message when `Spawn` fails; kept here so the
    /// quoting behaviour is documented next to the executor.
    pub fn describe_program(program: &std::path::Path, args: &[String]) -> String {
        let mut rendered = program.display().to_string();
        for argument in args {
            rendered.push(' ');
            if argument.contains(' ') {
                rendered.push('"');
                rendered.push_str(argument);
                rendered.push('"');
            } else {
                rendered.push_str(argument);
            }
        }
        rendered
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use runtoy_types::Icon;

    use std::path::PathBuf;

    fn item_with(source: &str, action: Action) -> Item {
        Item {
            id: "test".to_string(),
            title: "test".to_string(),
            subtitle: String::new(),
            icon: Icon::None,
            source: source.to_string(),
            score: 1,
            action,
        }
    }

    #[test]
    fn internal_action_dispatches_to_its_registered_handler() {
        let mut executor = ActionExecutor::new();
        assert!(executor.register_fn("open-settings", |argument| Ok(format!("opened {argument}"))));

        let outcome = executor
            .execute(&Action::Internal("open-settings privacy".to_string()))
            .expect("handler is registered");

        assert_eq!(
            outcome,
            ActionOutcome::Handled {
                key: "open-settings".to_string(),
                detail: "opened privacy".to_string()
            }
        );
    }

    #[test]
    fn internal_action_hands_the_argument_through_trimmed() {
        let mut executor = ActionExecutor::new();
        executor.register_fn("echo", |argument| Ok(argument.to_string()));

        let outcome = executor
            .execute(&Action::Internal("  echo    one two  ".to_string()))
            .expect("handler is registered");
        assert_eq!(
            outcome,
            ActionOutcome::Handled {
                key: "echo".to_string(),
                detail: "one two".to_string(),
            }
        );
    }

    #[test]
    fn internal_action_without_an_argument_passes_an_empty_string() {
        let mut executor = ActionExecutor::new();
        executor.register_fn("reload", |argument| Ok(format!("[{argument}]")));
        let outcome = executor
            .execute(&Action::Internal("reload".to_string()))
            .expect("registered");
        assert_eq!(
            outcome,
            ActionOutcome::Handled {
                key: "reload".to_string(),
                detail: "[]".to_string(),
            }
        );
    }

    #[test]
    fn an_unregistered_internal_key_is_an_explicit_error() {
        let executor = ActionExecutor::new();
        let error = executor
            .execute(&Action::Internal("no-such-command".to_string()))
            .expect_err("must not be silently ignored");
        assert_eq!(
            error,
            ExecuteError::UnknownInternal {
                key: "no-such-command".to_string()
            }
        );
        // The message must name the key, otherwise the user cannot act on it.
        assert!(error.to_string().contains("no-such-command"));
    }

    #[test]
    fn an_empty_internal_action_is_rejected() {
        let executor = ActionExecutor::new();
        assert_eq!(
            executor
                .execute(&Action::Internal("   ".to_string()))
                .expect_err("empty"),
            ExecuteError::EmptyInternal
        );
    }

    #[test]
    fn a_failing_handler_surfaces_the_reason_and_the_key() {
        let mut executor = ActionExecutor::new();
        executor.register_fn("explode", |_| Err("disk on fire".to_string()));

        let error = executor
            .execute(&Action::Internal("explode now".to_string()))
            .expect_err("fails");
        match &error {
            ExecuteError::InternalFailed { key, reason } => {
                assert_eq!(key, "explode");
                assert_eq!(reason, "disk on fire");
            }
            other => panic!("expected InternalFailed, got {other:?}"),
        }
        assert!(error.to_string().contains("explode"));
        assert!(error.to_string().contains("disk on fire"));
    }

    #[test]
    fn duplicate_handler_registration_is_refused() {
        let mut executor = ActionExecutor::new();
        assert!(executor.register_fn("k", |_| Ok("first".to_string())));
        assert!(!executor.register_fn("k", |_| Ok("second".to_string())));

        let outcome = executor
            .execute(&Action::Internal("k".to_string()))
            .expect("registered");
        assert_eq!(
            outcome,
            ActionOutcome::Handled {
                key: "k".to_string(),
                detail: "first".to_string(),
            }
        );
    }

    #[test]
    fn handler_keys_are_listable_and_sorted() {
        let mut executor = ActionExecutor::new();
        executor.register_fn("zeta", |_| Ok(String::new()));
        executor.register_fn("alpha", |_| Ok(String::new()));
        assert_eq!(executor.handler_keys(), vec!["alpha", "zeta"]);
        assert!(executor.has_handler("alpha"));
        assert!(!executor.has_handler("beta"));
    }

    #[test]
    fn none_action_does_nothing() {
        let executor = ActionExecutor::new();
        assert_eq!(
            executor.execute(&Action::None).expect("infallible"),
            ActionOutcome::Nothing
        );
    }

    #[test]
    fn empty_targets_are_rejected_before_touching_the_system() {
        let executor = ActionExecutor::new();
        assert_eq!(
            executor
                .execute(&Action::Open(PathBuf::new()))
                .expect_err("empty"),
            ExecuteError::EmptyTarget("Open")
        );
        assert_eq!(
            executor
                .execute(&Action::OpenUrl("  ".to_string()))
                .expect_err("empty"),
            ExecuteError::EmptyTarget("OpenUrl")
        );
        assert_eq!(
            executor
                .execute(&Action::Spawn {
                    program: PathBuf::new(),
                    args: Vec::new(),
                })
                .expect_err("empty"),
            ExecuteError::EmptyTarget("Spawn")
        );
    }

    #[test]
    fn a_spawn_failure_names_the_program() {
        let executor = ActionExecutor::new();
        let missing = PathBuf::from("runtoy-definitely-not-a-real-program-xyz");
        let error = executor
            .execute(&Action::Spawn {
                program: missing,
                args: vec!["--help".to_string()],
            })
            .expect_err("the program does not exist");
        match &error {
            ExecuteError::SpawnFailed { program, .. } => {
                assert!(program.contains("runtoy-definitely-not-a-real-program-xyz"));
            }
            other => panic!("expected SpawnFailed, got {other:?}"),
        }
    }

    #[test]
    fn a_provider_veto_stops_the_action() {
        use crate::registry::ProviderRegistry;

        struct Refusing;
        impl runtoy_types::Provider for Refusing {
            fn id(&self) -> &str {
                "apps"
            }
            fn name(&self) -> &str {
                "Apps"
            }
            fn search(&self, _query: &runtoy_types::Query, _limit: usize) -> Vec<Item> {
                Vec::new()
            }
            fn execute(&self, _item: &Item) -> Result<(), String> {
                Err("not allowed".to_string())
            }
        }

        let mut registry = ProviderRegistry::new();
        assert!(registry.register(Box::new(Refusing)));

        let executor = ActionExecutor::new();
        let error = executor
            .execute_item(&registry, &item_with("apps", Action::None))
            .expect_err("the provider refused");
        match error {
            ExecuteError::ProviderRefused { provider, reason } => {
                assert_eq!(provider, "apps");
                assert_eq!(reason, "not allowed");
            }
            other => panic!("expected ProviderRefused, got {other:?}"),
        }
    }

    #[test]
    fn an_item_without_a_matching_provider_falls_through_to_its_action() {
        let registry = crate::registry::ProviderRegistry::new();
        let mut executor = ActionExecutor::new();
        executor.register_fn("ping", |_| Ok("pong".to_string()));

        let outcome = executor
            .execute_item(
                &registry,
                &item_with("nobody", Action::Internal("ping".to_string())),
            )
            .expect("no provider to refuse");
        assert_eq!(
            outcome,
            ActionOutcome::Handled {
                key: "ping".to_string(),
                detail: "pong".to_string(),
            }
        );
    }

    #[test]
    fn outcomes_describe_themselves() {
        assert_eq!(
            ActionOutcome::Opened("C:\\x".to_string()).describe(),
            "Opened C:\\x"
        );
        assert_eq!(ActionOutcome::Copied(3).describe(), "Copied 3 characters");
        assert_eq!(ActionOutcome::Spawned(42).describe(), "Started process 42");
        assert_eq!(ActionOutcome::Nothing.describe(), "");
    }

    #[test]
    fn commands_are_rendered_with_quoting() {
        let rendered = externals::describe_program(
            Path::new("C:\\Program Files\\app.exe"),
            &["--flag".to_string(), "two words".to_string()],
        );
        assert!(rendered.contains("two words\"") || rendered.contains("\"two words\""));
        assert!(rendered.contains("--flag"));
    }

    #[test]
    fn verbs_render_as_their_shell_names() {
        assert_eq!(externals::Verb::Open.as_str(), "open");
        assert_eq!(externals::Verb::RunAs.as_str(), "runas");
    }
}
