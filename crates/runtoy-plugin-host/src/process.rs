//! One sidecar plugin process and its JSON-RPC channel.
//!
//! PluginProcess owns the child process, the stdin writer, the reader thread and
//! the request/response correlation table. It is the only place that talks to a
//! plugin binary.
//!
//! Design notes:
//!
//! * A dedicated reader thread parses stdout line by line and hands each
//!   response to the thread waiting on that request id through a per-request
//!   channel. std::sync::mpsc is used on purpose: the palette asks one plugin for
//!   results on a worker thread, so this module stays runtime-free and can be
//!   unit tested without a tokio runtime.
//! * At most one call per plugin is in flight at a time, because every public
//!   method takes the state lock for the duration of the call. That serialises
//!   writes to the plugin stdin, which is what a line protocol wants.
//! * A timeout never kills the process (protocol section 9); a dead process is
//!   marked unhealthy, its in-flight requests fail immediately, and the next call
//!   restarts it with exponential backoff up to a bounded number of restarts
//!   (protocol section 10).
//!
//! Nothing here panics on plugin misbehaviour: malformed lines, broken pipes,
//! dead children and silent plugins are all ordinary PluginError values.

use std::collections::HashMap;
use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use runtoy_plugin_sdk::io::JsonLineReader;
use runtoy_plugin_sdk::{
    codes, methods, version_compatible, ExecuteResult, InitializeParams, InitializeResult,
    ItemJson, QueryJson, SearchParams, SearchResult, WireMessage, PROTOCOL_VERSION,
};
use serde_json::{json, Value};

use crate::error::PluginError;

/// Version of the host application reported during the handshake.
pub const HOST_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Who the plugin thinks it is talking to.
pub const HOST_NAME: &str = "Runtoy";

/// Per-call time budgets from protocol section 9.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timeouts {
    /// Budget for the whole start-up handshake.
    pub handshake: Duration,
    /// Budget for one search or defaults call.
    pub search: Duration,
    /// Budget for one execute call.
    pub execute: Duration,
    /// How long the plugin gets to exit after being told to shut down.
    pub shutdown_grace: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Self {
            handshake: Duration::from_millis(5000),
            search: Duration::from_millis(500),
            execute: Duration::from_millis(2000),
            shutdown_grace: Duration::from_millis(300),
        }
    }
}

/// How often a crashing plugin is restarted before it is given up on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestartPolicy {
    /// Restarts allowed before the plugin is disabled for this session.
    pub max_restarts: u32,
    /// First backoff; doubles on every further restart.
    pub initial_backoff: Duration,
    /// Backoff ceiling.
    pub max_backoff: Duration,
    /// Consecutive timeouts that put the plugin into a cooldown.
    pub timeouts_before_cooldown: u32,
    /// How long that cooldown lasts.
    pub cooldown: Duration,
    /// How long a plugin has to stay healthy before its restart budget resets.
    pub healthy_reset: Duration,
}

impl Default for RestartPolicy {
    fn default() -> Self {
        Self {
            max_restarts: 3,
            initial_backoff: Duration::from_millis(200),
            max_backoff: Duration::from_secs(5),
            timeouts_before_cooldown: 5,
            cooldown: Duration::from_secs(30),
            healthy_reset: Duration::from_secs(60),
        }
    }
}

impl RestartPolicy {
    /// Delay before a given restart attempt, doubling from the initial value and
    /// clamped to the ceiling.
    pub fn backoff_for(&self, attempt: u32) -> Duration {
        let factor = 1u32.checked_shl(attempt.min(16)).unwrap_or(u32::MAX);
        let scaled = self
            .initial_backoff
            .checked_mul(factor)
            .unwrap_or(self.max_backoff);
        scaled.min(self.max_backoff)
    }
}

/// Everything needed to launch one plugin.
#[derive(Debug, Clone, PartialEq)]
pub struct PluginSpec {
    /// Plugin id, already resolved from the manifest or directory name.
    pub id: String,
    /// Executable to run.
    pub entry: PathBuf,
    /// Working directory, normally the plugin own directory.
    pub working_dir: PathBuf,
    /// plugin.toml settings passed through the handshake.
    pub settings: Value,
}

impl PluginSpec {
    /// Build a spec for a plugin living in a directory.
    pub fn new(id: impl Into<String>, entry: impl Into<PathBuf>, dir: impl Into<PathBuf>) -> Self {
        Self {
            id: id.into(),
            entry: entry.into(),
            working_dir: dir.into(),
            settings: Value::Null,
        }
    }
}

/// Sender half of a single in-flight request.
type PendingSender = mpsc::Sender<Result<Value, runtoy_plugin_sdk::ErrorObject>>;

/// Everything about one live child process.
#[derive(Debug)]
struct Running {
    child: Child,
    /// Wrapped in a mutex so a write needs only an immutable borrow of the
    /// process; the state lock already serialises callers.
    stdin: Mutex<ChildStdin>,
    pending: Arc<Mutex<HashMap<u64, PendingSender>>>,
    alive: Arc<AtomicBool>,
    /// stdout reader thread; joined when the process is dropped.
    reader: Option<JoinHandle<()>>,
    /// stderr forwarding thread; joined when the process is dropped.
    stderr: Option<JoinHandle<()>>,
}

/// Health and restart bookkeeping, exposed so the manager and the UI can report it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Health {
    /// True when a process is running.
    pub running: bool,
    /// How many restarts were spent.
    pub restarts: u32,
    /// True when the plugin will not be retried again this session.
    pub disabled: bool,
    /// Set while a cooldown after repeated timeouts is in effect.
    pub cooling_down: bool,
    /// Consecutive timeouts since the last successful call.
    pub consecutive_timeouts: u32,
    /// Last failure, for the settings UI.
    pub last_error: Option<String>,
    /// Incremented when the plugin announces that its items changed.
    pub revision: u64,
}

/// Mutable state guarded by the plugin single lock.
#[derive(Debug)]
struct State {
    running: Option<Running>,
    handshake: Option<InitializeResult>,
    health: Health,
    backoff_until: Option<Instant>,
    cooldown_until: Option<Instant>,
    healthy_since: Option<Instant>,
    next_id: u64,
}

impl State {
    fn new() -> Self {
        Self {
            running: None,
            handshake: None,
            health: Health::default(),
            backoff_until: None,
            cooldown_until: None,
            healthy_since: None,
            next_id: 1,
        }
    }
}

/// One plugin, one child process, one JSON-RPC channel.
#[derive(Debug)]
pub struct PluginProcess {
    spec: PluginSpec,
    timeouts: Timeouts,
    policy: RestartPolicy,
    state: Mutex<State>,
    /// Bumped by the reader thread whenever the plugin announces itemsChanged.
    revision: Arc<AtomicU64>,
}

impl PluginProcess {
    /// Create a handle. Nothing starts until the plugin is first used.
    pub fn new(spec: PluginSpec) -> Self {
        Self {
            spec,
            timeouts: Timeouts::default(),
            policy: RestartPolicy::default(),
            state: Mutex::new(State::new()),
            revision: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Replace the default time budgets.
    pub fn with_timeouts(mut self, timeouts: Timeouts) -> Self {
        self.timeouts = timeouts;
        self
    }

    /// Replace the default restart policy.
    pub fn with_policy(mut self, policy: RestartPolicy) -> Self {
        self.policy = policy;
        self
    }

    /// The plugin id this process was created for.
    pub fn plugin_id(&self) -> &str {
        &self.spec.id
    }

    /// The executable that gets spawned.
    pub fn entry(&self) -> &Path {
        &self.spec.entry
    }

    /// The settings table handed to the plugin during the handshake.
    pub fn settings(&self) -> &Value {
        &self.spec.settings
    }

    /// A snapshot of the health bookkeeping.
    pub fn health(&self) -> Health {
        let state = lock(&self.state);
        let mut health = state.health.clone();
        health.running = match &state.running {
            Some(running) => running.alive.load(Ordering::SeqCst),
            None => false,
        };
        health.cooling_down = matches!(state.cooldown_until, Some(until) if until > Instant::now());
        health.revision = self.revision.load(Ordering::SeqCst);
        health
    }

    /// The handshake result, once the plugin has answered one.
    pub fn handshake(&self) -> Option<InitializeResult> {
        lock(&self.state).handshake.clone()
    }

    /// True when the process is alive and the handshake completed.
    pub fn is_ready(&self) -> bool {
        let state = lock(&self.state);
        state.handshake.is_some()
            && match &state.running {
                Some(running) => running.alive.load(Ordering::SeqCst),
                None => false,
            }
    }

    /// Start the process and perform the handshake if that has not happened yet.
    ///
    /// Applies the restart policy: a plugin that crashed too often, or that is
    /// cooling down after repeated timeouts, is not started again and this returns
    /// an error describing why. The caller turns that into no results from this
    /// plugin rather than treating it as fatal.
    pub fn ensure_ready(&self) -> Result<(), PluginError> {
        let mut state = lock(&self.state);
        self.reap_if_dead(&mut state);
        self.wait_out_backoff(&mut state);
        self.ensure_ready_locked(&mut state)
    }

    /// One search call. Returns the plugin items in the plugin own order.
    pub fn search(&self, query: &QueryJson, limit: usize) -> Result<Vec<ItemJson>, PluginError> {
        let params = SearchParams {
            query: query.clone(),
            limit,
        };
        let params = serde_json::to_value(&params).map_err(|error| PluginError::Malformed {
            plugin_id: self.spec.id.clone(),
            detail: format!("could not encode search params: {error}"),
        })?;
        let value = self.call(methods::SEARCH, params, self.timeouts.search)?;
        let result: SearchResult =
            serde_json::from_value(value).map_err(|error| PluginError::Malformed {
                plugin_id: self.spec.id.clone(),
                detail: format!("search result was not a SearchResult: {error}"),
            })?;
        Ok(result.items)
    }

    /// One defaults call, for an empty query.
    pub fn defaults(&self, limit: usize) -> Result<Vec<ItemJson>, PluginError> {
        let params = json!({ "limit": limit });
        let value = self.call(methods::DEFAULTS, params, self.timeouts.search)?;
        let result: SearchResult =
            serde_json::from_value(value).map_err(|error| PluginError::Malformed {
                plugin_id: self.spec.id.clone(),
                detail: format!("defaults result was not a SearchResult: {error}"),
            })?;
        Ok(result.items)
    }

    /// One execute call for an item the user picked.
    pub fn execute(&self, item: &ItemJson) -> Result<ExecuteResult, PluginError> {
        let params = serde_json::to_value(item).map_err(|error| PluginError::Malformed {
            plugin_id: self.spec.id.clone(),
            detail: format!("could not encode item: {error}"),
        })?;
        let value = self.call(methods::EXECUTE, params, self.timeouts.execute)?;
        serde_json::from_value(value).map_err(|error| PluginError::Malformed {
            plugin_id: self.spec.id.clone(),
            detail: format!("execute result was not an ExecuteResult: {error}"),
        })
    }

    /// Run one request under the state lock, starting the plugin if needed.
    fn call(&self, method: &str, params: Value, timeout: Duration) -> Result<Value, PluginError> {
        let mut state = lock(&self.state);
        self.reap_if_dead(&mut state);
        self.wait_out_backoff(&mut state);
        self.ensure_ready_locked(&mut state)?;

        let id = state.next_id;
        state.next_id = state.next_id.saturating_add(1);

        let (sender, receiver) = mpsc::channel();
        let message = WireMessage::request(id, method, params);
        if let Err(error) = self.enqueue_and_write(&state, id, sender, &message) {
            self.remove_pending(&state, id);
            state.health.last_error = Some(error.to_string());
            return Err(error);
        }

        match receiver.recv_timeout(timeout) {
            Ok(Ok(value)) => {
                self.note_success(&mut state);
                Ok(value)
            }
            Ok(Err(error)) => {
                if error.code == codes::PROTOCOL_VERSION_MISMATCH {
                    state.health.disabled = true;
                    state.health.last_error = Some(error.to_string());
                    return Err(PluginError::IncompatibleProtocol {
                        plugin_id: self.spec.id.clone(),
                        plugin: error.message,
                        host: PROTOCOL_VERSION.to_string(),
                    });
                }
                if error.code == codes::UNSUPPORTED_CAPABILITY
                    || error.code == codes::METHOD_NOT_FOUND
                {
                    // Not a failure of the plugin, just a method it does not have.
                    self.note_success(&mut state);
                    return Err(PluginError::UnsupportedMethod {
                        plugin_id: self.spec.id.clone(),
                        method: method.to_string(),
                    });
                }
                self.note_success(&mut state);
                Err(PluginError::Rejected {
                    plugin_id: self.spec.id.clone(),
                    method: method.to_string(),
                    error: Box::new(error),
                })
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                self.remove_pending(&state, id);
                self.note_timeout(&mut state);
                Err(PluginError::Timeout {
                    plugin_id: self.spec.id.clone(),
                    method: method.to_string(),
                    timeout_ms: timeout.as_millis().min(u128::from(u64::MAX)) as u64,
                })
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                drop(receiver);
                self.reap_if_dead(&mut state);
                Err(PluginError::Crashed {
                    plugin_id: self.spec.id.clone(),
                    detail: format!("channel closed while waiting for {method}"),
                })
            }
        }
    }

    /// Register the waiter for a request id and write the request.
    ///
    /// Splitting this out keeps the borrow of the state guard short, so the
    /// caller can update the health bookkeeping afterwards.
    fn enqueue_and_write(
        &self,
        state: &State,
        id: u64,
        sender: PendingSender,
        message: &WireMessage,
    ) -> Result<(), PluginError> {
        let running = match &state.running {
            Some(running) => running,
            None => {
                return Err(PluginError::NotRunning {
                    plugin_id: self.spec.id.clone(),
                })
            }
        };
        if !running.alive.load(Ordering::SeqCst) {
            return Err(PluginError::NotRunning {
                plugin_id: self.spec.id.clone(),
            });
        }
        {
            let mut pending = lock(&running.pending);
            pending.insert(id, sender);
        }
        write_message(running, message).map_err(|source| PluginError::Io {
            plugin_id: self.spec.id.clone(),
            source,
        })
    }

    /// Forget a waiter, used when a call timed out or could not even be sent.
    fn remove_pending(&self, state: &State, id: u64) {
        if let Some(running) = &state.running {
            let mut pending = lock(&running.pending);
            pending.remove(&id);
        }
    }

    /// Send the shutdown notification and wait for the process to exit.
    ///
    /// Falls back to a hard kill after the shutdown grace period. Never fails:
    /// shutting down a dead plugin is a no-op.
    pub fn shutdown(&self) {
        let mut state = lock(&self.state);
        let mut running = match state.running.take() {
            Some(running) => running,
            None => return,
        };
        if running.alive.load(Ordering::SeqCst) {
            let message =
                WireMessage::notification(methods::SHUTDOWN, json!({ "reason": "host exit" }));
            let _ = write_message(&running, &message);
            wait_for_exit(&mut running, self.timeouts.shutdown_grace, &self.spec.id);
        }
        cleanup(&mut running);
        running.alive.store(false, Ordering::SeqCst);
        state.handshake = None;
        state.health.running = false;
    }

    /// Start the process and complete the handshake, assuming the lock is held.
    fn start_locked(&self, state: &mut State) -> Result<(), PluginError> {
        if !self.spec.entry.is_file() {
            return Err(PluginError::EntryNotFound {
                path: self.spec.entry.clone(),
            });
        }

        let mut command = Command::new(&self.spec.entry);
        command
            .current_dir(&self.spec.working_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        hide_console_window(&mut command);

        let mut child = command.spawn().map_err(|source| PluginError::Spawn {
            plugin_id: self.spec.id.clone(),
            source,
        })?;

        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let (stdin, stdout) = match (stdin, stdout) {
            (Some(stdin), Some(stdout)) => (stdin, stdout),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(PluginError::Spawn {
                    plugin_id: self.spec.id.clone(),
                    source: std::io::Error::other("could not take the plugin stdin/stdout pipes"),
                });
            }
        };

        let pending: Arc<Mutex<HashMap<u64, PendingSender>>> = Arc::new(Mutex::new(HashMap::new()));
        let alive = Arc::new(AtomicBool::new(true));
        let reader = spawn_reader(
            self.spec.id.clone(),
            stdout,
            Arc::clone(&pending),
            Arc::clone(&alive),
            Arc::clone(&self.revision),
        );
        let stderr_thread =
            stderr.map(|stderr| spawn_stderr_forwarder(self.spec.id.clone(), stderr));

        let mut running = Running {
            child,
            stdin: Mutex::new(stdin),
            pending,
            alive,
            reader: Some(reader),
            stderr: stderr_thread,
        };

        // The handshake is always the first message and always id 1.
        let params = InitializeParams {
            protocol_version: PROTOCOL_VERSION.to_string(),
            host_version: HOST_VERSION.to_string(),
            host_name: HOST_NAME.to_string(),
            plugin_id: self.spec.id.clone(),
            settings: self.spec.settings.clone(),
        };
        let params = match serde_json::to_value(&params) {
            Ok(params) => params,
            Err(error) => {
                terminate(&mut running);
                return Err(PluginError::Malformed {
                    plugin_id: self.spec.id.clone(),
                    detail: format!("could not encode initialize params: {error}"),
                });
            }
        };

        let (sender, receiver) = mpsc::channel();
        {
            let mut table = lock(&running.pending);
            table.insert(1, sender);
        }
        let message = WireMessage::request(1, methods::INITIALIZE, params);
        if let Err(error) = write_message(&running, &message) {
            terminate(&mut running);
            return Err(PluginError::Io {
                plugin_id: self.spec.id.clone(),
                source: error,
            });
        }

        let response = match receiver.recv_timeout(self.timeouts.handshake) {
            Ok(Ok(value)) => value,
            Ok(Err(error)) => {
                terminate(&mut running);
                if error.code == codes::PROTOCOL_VERSION_MISMATCH {
                    state.health.disabled = true;
                    state.health.last_error = Some(error.to_string());
                }
                return Err(PluginError::HandshakeRejected {
                    plugin_id: self.spec.id.clone(),
                    error: Box::new(error),
                });
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                terminate(&mut running);
                return Err(PluginError::HandshakeTimeout {
                    plugin_id: self.spec.id.clone(),
                    timeout_ms: self
                        .timeouts
                        .handshake
                        .as_millis()
                        .min(u128::from(u64::MAX)) as u64,
                });
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                terminate(&mut running);
                return Err(PluginError::Crashed {
                    plugin_id: self.spec.id.clone(),
                    detail: "process exited during the handshake".to_string(),
                });
            }
        };

        let handshake: InitializeResult = match serde_json::from_value(response) {
            Ok(handshake) => handshake,
            Err(error) => {
                terminate(&mut running);
                return Err(PluginError::MalformedHandshake {
                    plugin_id: self.spec.id.clone(),
                    error: error.to_string(),
                });
            }
        };

        if !version_compatible(PROTOCOL_VERSION, &handshake.protocol_version) {
            terminate(&mut running);
            state.health.disabled = true;
            state.health.last_error = Some("incompatible protocol version".to_string());
            return Err(PluginError::IncompatibleProtocol {
                plugin_id: self.spec.id.clone(),
                plugin: handshake.protocol_version,
                host: PROTOCOL_VERSION.to_string(),
            });
        }

        tracing::info!(
            plugin = %self.spec.id,
            name = %handshake.name,
            version = %handshake.version,
            "plugin ready"
        );

        state.next_id = 2;
        state.handshake = Some(handshake);
        state.health.running = true;
        state.health.last_error = None;
        state.healthy_since = Some(Instant::now());
        state.running = Some(running);
        Ok(())
    }

    /// Ensure a ready process while the caller holds the lock.
    fn ensure_ready_locked(&self, state: &mut State) -> Result<(), PluginError> {
        if state.health.disabled {
            return Err(PluginError::Disabled {
                plugin_id: self.spec.id.clone(),
                restarts: state.health.restarts,
            });
        }
        if let Some(until) = state.cooldown_until {
            if until > Instant::now() {
                let remaining = until.saturating_duration_since(Instant::now());
                return Err(PluginError::CoolingDown {
                    plugin_id: self.spec.id.clone(),
                    remaining_ms: remaining.as_millis().min(u128::from(u64::MAX)) as u64,
                });
            }
            state.cooldown_until = None;
        }
        if state.running.is_some() && state.handshake.is_some() {
            return Ok(());
        }
        match self.start_locked(state) {
            Ok(()) => Ok(()),
            Err(error) => {
                // A failed start never produced a Running handle, so it must be
                // counted here or the plugin would be retried forever.
                self.count_failure(state, &error);
                Err(error)
            }
        }
    }

    /// Record a failure, schedule a backoff and disable the plugin once the
    /// restart budget is spent.
    fn count_failure(&self, state: &mut State, error: &PluginError) {
        state.health.running = false;
        state.health.last_error = Some(error.to_string());
        if !error.is_retryable() {
            // Starting again cannot help: the executable or the protocol is
            // wrong, so stop trying for the rest of the session.
            state.health.disabled = true;
            tracing::error!(
                plugin = %self.spec.id,
                %error,
                "plugin cannot be used and will not be retried"
            );
            return;
        }
        state.health.restarts = state.health.restarts.saturating_add(1);
        if state.health.restarts > self.policy.max_restarts {
            state.health.disabled = true;
            tracing::error!(
                plugin = %self.spec.id,
                restarts = state.health.restarts,
                "plugin disabled for this session"
            );
            return;
        }
        let backoff = self
            .policy
            .backoff_for(state.health.restarts.saturating_sub(1));
        state.backoff_until = Some(Instant::now() + backoff);
        tracing::warn!(
            plugin = %self.spec.id,
            restarts = state.health.restarts,
            backoff_ms = backoff.as_millis() as u64,
            "plugin will be restarted"
        );
    }

    /// Sleep out an active backoff before the next start attempt.
    fn wait_out_backoff(&self, state: &mut State) {
        if let Some(until) = state.backoff_until {
            if until > Instant::now() {
                std::thread::sleep(until.saturating_duration_since(Instant::now()));
            }
            state.backoff_until = None;
        }
    }

    /// Drop a dead child, schedule a backoff and count the restart.
    fn reap_if_dead(&self, state: &mut State) {
        let dead = match &state.running {
            Some(running) => !running.alive.load(Ordering::SeqCst),
            None => false,
        };
        if !dead {
            return;
        }
        if let Some(mut running) = state.running.take() {
            if let Ok(Some(status)) = running.child.try_wait() {
                tracing::warn!(plugin = %self.spec.id, ?status, "plugin exited");
            }
            // terminate, not cleanup: the child may still be alive even though
            // its stdout reached EOF, and a plain join would then block forever.
            terminate(&mut running);
        }
        state.handshake = None;
        let error = PluginError::Crashed {
            plugin_id: self.spec.id.clone(),
            detail: "the process was no longer running".to_string(),
        };
        self.count_failure(state, &error);
    }

    /// Reset bookkeeping after a successful call, including the restart budget
    /// once the plugin has stayed healthy long enough.
    fn note_success(&self, state: &mut State) {
        state.health.consecutive_timeouts = 0;
        state.health.last_error = None;
        match state.healthy_since {
            Some(since) if since.elapsed() >= self.policy.healthy_reset => {
                if state.health.restarts > 0 {
                    tracing::info!(
                        plugin = %self.spec.id,
                        "plugin healthy again, restart budget reset"
                    );
                }
                state.health.restarts = 0;
            }
            Some(_) => {}
            None => state.healthy_since = Some(Instant::now()),
        }
    }

    /// Count a timeout and enter a cooldown after too many in a row.
    fn note_timeout(&self, state: &mut State) {
        state.health.consecutive_timeouts = state.health.consecutive_timeouts.saturating_add(1);
        if state.health.consecutive_timeouts >= self.policy.timeouts_before_cooldown {
            state.health.consecutive_timeouts = 0;
            state.cooldown_until = Some(Instant::now() + self.policy.cooldown);
            tracing::warn!(
                plugin = %self.spec.id,
                cooldown_ms = self.policy.cooldown.as_millis() as u64,
                "plugin cooling down after repeated timeouts"
            );
        }
    }
}

impl Drop for PluginProcess {
    /// Never leave an orphan child behind.
    fn drop(&mut self) {
        let taken = {
            let mut state = lock(&self.state);
            state.running.take()
        };
        if let Some(mut running) = taken {
            terminate(&mut running);
        }
    }
}

/// Poll the child until it exits or the grace period ends, then kill it.
fn wait_for_exit(running: &mut Running, grace: Duration, plugin_id: &str) {
    let deadline = Instant::now() + grace;
    loop {
        match running.child.try_wait() {
            Ok(Some(status)) => {
                tracing::debug!(plugin = %plugin_id, ?status, "plugin exited cleanly");
                return;
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    tracing::warn!(plugin = %plugin_id, "plugin ignored shutdown, killing it");
                    let _ = running.child.kill();
                    let _ = running.child.wait();
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => {
                tracing::warn!(plugin = %plugin_id, %error, "could not poll the plugin");
                let _ = running.child.kill();
                return;
            }
        }
    }
}

/// Mark a process dead, kill it, join its threads and fail its pending calls.
fn terminate(running: &mut Running) {
    running.alive.store(false, Ordering::SeqCst);
    let _ = running.child.kill();
    let _ = running.child.wait();
    cleanup(running);
}

/// Join the helper threads and drop every pending request waiter.
fn cleanup(running: &mut Running) {
    running.alive.store(false, Ordering::SeqCst);
    if let Some(handle) = running.reader.take() {
        let _ = handle.join();
    }
    if let Some(handle) = running.stderr.take() {
        let _ = handle.join();
    }
    let mut pending = lock(&running.pending);
    pending.clear();
}

/// Decide what a response line means for the waiter.
///
/// JSON-RPC says a response carries either a result or an error. A conforming
/// plugin always sends one of them; a broken one may send neither, which is
/// reported as a null result rather than as a hang.
fn response_payload(
    result: Option<Value>,
    error: Option<runtoy_plugin_sdk::ErrorObject>,
) -> Result<Value, runtoy_plugin_sdk::ErrorObject> {
    match (result, error) {
        (_, Some(error)) => Err(error),
        (Some(result), None) => Ok(result),
        (None, None) => Ok(Value::Null),
    }
}

/// Write one message to the plugin stdin.
fn write_message(running: &Running, message: &WireMessage) -> std::io::Result<()> {
    let line = serde_json::to_string(message)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    let mut stdin = lock(&running.stdin);
    stdin.write_all(line.as_bytes())?;
    stdin.write_all(b"\n")?;
    stdin.flush()
}

/// Parse the plugin stdout until it closes, dispatching responses by id.
fn spawn_reader(
    plugin_id: String,
    stdout: ChildStdout,
    pending: Arc<Mutex<HashMap<u64, PendingSender>>>,
    alive: Arc<AtomicBool>,
    revision: Arc<AtomicU64>,
) -> JoinHandle<()> {
    let thread_name = format!("runtoy-plugin-{plugin_id}");
    let fallback_id = plugin_id.clone();
    let spawned = std::thread::Builder::new()
        .name(thread_name)
        .spawn(move || read_stdout(plugin_id, stdout, pending, alive, revision));
    match spawned {
        Ok(handle) => handle,
        Err(error) => {
            tracing::error!(plugin = %fallback_id, %error, "could not spawn the reader thread");
            std::thread::spawn(|| {})
        }
    }
}

/// Body of the reader thread.
fn read_stdout(
    plugin_id: String,
    stdout: ChildStdout,
    pending: Arc<Mutex<HashMap<u64, PendingSender>>>,
    alive: Arc<AtomicBool>,
    revision: Arc<AtomicU64>,
) {
    let mut reader = JsonLineReader::new(BufReader::new(stdout));
    loop {
        let line = match reader.next_line() {
            Ok(Some(line)) => line,
            Ok(None) => break,
            Err(runtoy_plugin_sdk::SdkError::LineTooLong { .. }) => {
                tracing::warn!(plugin = %plugin_id, "dropping an overlong line");
                continue;
            }
            Err(error) => {
                tracing::warn!(plugin = %plugin_id, %error, "reading plugin stdout failed");
                break;
            }
        };
        if line.trim().is_empty() {
            continue;
        }
        let message: WireMessage = match serde_json::from_str(&line) {
            Ok(message) => message,
            Err(error) => {
                tracing::warn!(
                    plugin = %plugin_id,
                    %error,
                    "malformed json on plugin stdout, ignoring the line"
                );
                continue;
            }
        };

        if let Some(id) = message.id {
            let sender = {
                let mut table = lock(&pending);
                table.remove(&id)
            };
            if let Some(sender) = sender {
                let payload = response_payload(message.result, message.error);
                // The waiter may already have timed out; a failed send is fine.
                let _ = sender.send(payload);
            } else {
                tracing::debug!(
                    plugin = %plugin_id,
                    id,
                    "response for a request nobody waits for"
                );
            }
            continue;
        }

        if let Some(notification) = message.as_notification() {
            if notification.method == methods::ITEMS_CHANGED {
                revision.fetch_add(1, Ordering::SeqCst);
                tracing::debug!(plugin = %plugin_id, "plugin announced changed items");
            } else {
                tracing::debug!(
                    plugin = %plugin_id,
                    method = %notification.method,
                    "ignoring notification"
                );
            }
        }
    }
    alive.store(false, Ordering::SeqCst);
    // Dropping the senders wakes anyone still waiting with Disconnected.
    let mut table = lock(&pending);
    table.clear();
}

/// Forward the plugin stderr into the host log, one line at a time.
fn spawn_stderr_forwarder(plugin_id: String, stderr: ChildStderr) -> JoinHandle<()> {
    let thread_name = format!("runtoy-plugin-stderr-{plugin_id}");
    let fallback_id = plugin_id.clone();
    let spawned = std::thread::Builder::new()
        .name(thread_name)
        .spawn(move || {
            use std::io::BufRead;
            let reader = BufReader::new(stderr);
            for line in reader.lines() {
                match line {
                    Ok(line) => tracing::info!(plugin = %plugin_id, "{}", line),
                    Err(_) => break,
                }
            }
        });
    match spawned {
        Ok(handle) => handle,
        Err(error) => {
            tracing::error!(plugin = %fallback_id, %error, "could not spawn the stderr thread");
            std::thread::spawn(|| {})
        }
    }
}

/// On Windows, keep console plugins from flashing a window.
#[cfg(windows)]
fn hide_console_window(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    let flags = windows::Win32::System::Threading::CREATE_NO_WINDOW;
    command.creation_flags(flags.0);
}

/// On other hosts the child inherits the terminal.
#[cfg(not(windows))]
fn hide_console_window(command: &mut Command) {
    let _ = command;
}

/// Lock a mutex, ignoring poisoning: a panicking neighbour must not cascade.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_timeouts_match_the_protocol() {
        let timeouts = Timeouts::default();
        assert_eq!(timeouts.handshake, Duration::from_millis(5000));
        assert_eq!(timeouts.search, Duration::from_millis(500));
        assert_eq!(timeouts.execute, Duration::from_millis(2000));
        assert_eq!(timeouts.shutdown_grace, Duration::from_millis(300));
    }

    #[test]
    fn backoff_doubles_and_is_clamped() {
        let policy = RestartPolicy::default();
        assert_eq!(policy.backoff_for(0), Duration::from_millis(200));
        assert_eq!(policy.backoff_for(1), Duration::from_millis(400));
        assert_eq!(policy.backoff_for(2), Duration::from_millis(800));
        assert_eq!(policy.backoff_for(3), Duration::from_millis(1600));
        // Clamped to the ceiling, never overflowing into nonsense.
        assert_eq!(policy.backoff_for(30), policy.max_backoff);
        assert_eq!(policy.backoff_for(u32::MAX), policy.max_backoff);
    }

    #[test]
    fn a_missing_entry_point_is_reported_without_spawning() {
        let spec = PluginSpec::new("ghost", "C:/nope/ghost.exe", "C:/nope");
        let process = PluginProcess::new(spec);
        match process.ensure_ready() {
            Err(PluginError::EntryNotFound { path }) => {
                assert_eq!(path, PathBuf::from("C:/nope/ghost.exe"));
            }
            other => panic!("expected EntryNotFound, got {:?}", other.is_err()),
        }
        assert!(!process.is_ready());
        assert!(process.handshake().is_none());
    }

    #[test]
    fn health_starts_clean() {
        let process = PluginProcess::new(PluginSpec::new("x", "x.exe", "."));
        let health = process.health();
        assert!(!health.running);
        assert_eq!(health.restarts, 0);
        assert!(!health.disabled);
        assert!(health.last_error.is_none());
    }

    #[test]
    fn a_result_response_carries_the_payload() {
        let payload = response_payload(Some(json!({"items": []})), None);
        assert!(matches!(payload, Ok(value) if value.get("items").is_some()));
    }

    #[test]
    fn an_error_response_wins_over_a_result() {
        let error = runtoy_plugin_sdk::ErrorObject::new(-32002, "not initialized");
        let payload = response_payload(Some(json!({})), Some(error));
        match payload {
            Err(error) => assert_eq!(error.code, -32002),
            Ok(_) => panic!("an error response must not be treated as success"),
        }
    }

    #[test]
    fn a_response_with_neither_result_nor_error_is_null_not_a_hang() {
        let payload = response_payload(None, None);
        assert!(matches!(payload, Ok(Value::Null)));
    }

    #[test]
    fn search_on_a_missing_executable_fails_instead_of_panicking() {
        let process = PluginProcess::new(PluginSpec::new("ghost", "C:/nope/ghost.exe", "C:/nope"));
        let query = QueryJson::default();
        assert!(process.search(&query, 5).is_err());
        assert!(process.defaults(5).is_err());
    }
}
