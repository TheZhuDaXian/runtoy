//! Reading, writing, and hot-reloading config.toml.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use notify::{Event, EventKind, RecursiveMode, Watcher};
use tokio::sync::watch;
use tracing::{debug, error, info, warn};

use crate::model::RuntoyConfig;

/// How long to wait after a filesystem event before re-reading.
///
/// Editors write config files in several steps (truncate, write, rename), so
/// reacting to the first event usually reads a half-written file. Debouncing is
/// what makes hot reload reliable rather than flaky.
const DEBOUNCE: Duration = Duration::from_millis(250);

/// Why a config operation failed.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// The config directory could not be created.
    #[error("could not create the config directory {path}: {source}")]
    CreateDir {
        /// The directory we tried to create.
        path: PathBuf,
        /// The underlying IO error.
        #[source]
        source: std::io::Error,
    },

    /// config.toml could not be read or written.
    #[error("could not access {path}: {source}")]
    Io {
        /// The file involved.
        path: PathBuf,
        /// The underlying IO error.
        #[source]
        source: std::io::Error,
    },

    /// The file exists but is not valid TOML for this schema.
    ///
    /// The TOML error is boxed: on its own it is over 128 bytes, which makes
    /// every Result<_, ConfigError> in this module large enough for clippy's
    /// result_large_err to reject. One allocation on the error path is a good
    /// trade for a small Result on every other path.
    #[error("could not parse {path}: {source}")]
    Parse {
        /// The file involved.
        path: PathBuf,
        /// The TOML error.
        #[source]
        source: Box<toml::de::Error>,
    },

    /// The values parsed but failed validation.
    #[error("invalid configuration: {0}")]
    Invalid(#[from] crate::model::ValidationError),

    /// Serialising the in-memory config failed (a bug, not a user error).
    #[error("could not serialise the configuration: {0}")]
    Serialize(#[source] Box<toml::ser::Error>),

    /// The file watcher could not be created or failed.
    #[error("config file watcher failed: {0}")]
    Watch(String),

    /// No usable config directory was found.
    #[error("could not determine the APPDATA directory and no fallback exists")]
    NoConfigDir,
}

impl ConfigError {
    /// Stable machine-readable code for logs and user-facing errors.
    pub fn code(&self) -> &'static str {
        match self {
            Self::CreateDir { .. } => "config.create_dir",
            Self::Io { .. } => "config.io",
            Self::Parse { .. } => "config.parse",
            Self::Invalid(_) => "config.invalid",
            Self::Serialize(_) => "config.serialize",
            Self::Watch(_) => "config.watch",
            Self::NoConfigDir => "config.no_dir",
        }
    }
}

/// Where Runtoy keeps its config file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigPaths {
    directory: PathBuf,
}

impl ConfigPaths {
    /// Build from an explicit directory (used by tests and by the config UI).
    pub fn from_dir(directory: impl Into<PathBuf>) -> Self {
        Self {
            directory: directory.into(),
        }
    }

    /// The real per-user location: %APPDATA%\Runtoy.
    ///
    /// Falls back to %LOCALAPPDATA%\Runtoy and then to a directory beside the
    /// executable, so a stripped-down environment still has somewhere to write
    /// rather than failing at startup.
    pub fn discover() -> Result<Self, ConfigError> {
        if let Some(appdata) = non_empty_env("APPDATA") {
            return Ok(Self::from_dir(PathBuf::from(appdata).join("Runtoy")));
        }
        if let Some(local) = non_empty_env("LOCALAPPDATA") {
            warn!("APPDATA is unset; falling back to LOCALAPPDATA for the config directory");
            return Ok(Self::from_dir(PathBuf::from(local).join("Runtoy")));
        }
        // Last resort: next to the executable. Better than refusing to start.
        if let Ok(exe) = std::env::current_exe() {
            if let Some(parent) = exe.parent() {
                warn!("no APPDATA; falling back to a directory beside the executable");
                return Ok(Self::from_dir(parent.join("Runtoy")));
            }
        }
        Err(ConfigError::NoConfigDir)
    }

    /// The config directory.
    pub fn directory(&self) -> &Path {
        &self.directory
    }

    /// The config file path.
    pub fn config_file(&self) -> PathBuf {
        self.directory.join("config.toml")
    }
}

fn non_empty_env(name: &str) -> Option<String> {
    match std::env::var(name) {
        Ok(value) if !value.trim().is_empty() => Some(value),
        Ok(_) => None,
        Err(_e) => None,
    }
}

/// Reads and writes config.toml and keeps a hot-reloaded copy in memory.
///
/// The current config is published over a tokio watch channel, so the UI can
/// await changes instead of polling, and every subscriber sees the same value.
pub struct ConfigStore {
    paths: ConfigPaths,
    sender: watch::Sender<RuntoyConfig>,
    watcher: Option<notify::RecommendedWatcher>,
    watch_thread: Option<JoinHandle<()>>,
}

impl ConfigStore {
    /// Load the config, creating a default file on first run.
    ///
    /// A file that exists but is broken is NOT fatal: the error is returned
    /// alongside a working default so the application can start, warn the user,
    /// and keep the bad file for inspection.
    pub fn load(paths: ConfigPaths) -> (Self, Option<ConfigError>) {
        let (config, warning) = match Self::read_or_create(&paths) {
            Ok(config) => (config, None),
            Err(e) => {
                error!(code = e.code(), %e, "config could not be loaded; using defaults");
                (RuntoyConfig::default(), Some(e))
            }
        };
        let (sender, _receiver) = watch::channel(config);
        (
            Self {
                paths,
                sender,
                watcher: None,
                watch_thread: None,
            },
            warning,
        )
    }

    /// Read the file, writing defaults first when it does not exist.
    fn read_or_create(paths: &ConfigPaths) -> Result<RuntoyConfig, ConfigError> {
        let file = paths.config_file();
        if !file.exists() {
            info!(path = %file.display(), "no config file yet; writing defaults");
            let defaults = RuntoyConfig::default();
            write_config(paths, &defaults)?;
            return Ok(defaults);
        }
        read_config(paths)
    }

    /// The config directory and file.
    pub fn paths(&self) -> &ConfigPaths {
        &self.paths
    }

    /// A receiver that sees the current config immediately and every future
    /// update.
    pub fn subscribe(&self) -> watch::Receiver<RuntoyConfig> {
        self.sender.subscribe()
    }

    /// A copy of the current config.
    pub fn current(&self) -> RuntoyConfig {
        self.sender.borrow().clone()
    }

    /// Overwrite the file with a new config and publish it.
    ///
    /// # Errors
    ///
    /// Returns a validation or IO error; the in-memory config is only replaced
    /// once the file has been written successfully.
    pub fn save(&self, config: &RuntoyConfig) -> Result<(), ConfigError> {
        config.validate()?;
        write_config(&self.paths, config)?;
        // send() only updates the watched value when at least one Receiver is
        // alive, and returns Err otherwise. load() drops its receiver straight
        // away, so send() would silently never update and current() would keep
        // returning the value from startup. send_replace always writes.
        self.sender.send_replace(config.clone());
        Ok(())
    }

    /// Re-read the file and publish it if it changed and is valid.
    ///
    /// On a parse or validation error the previous config is kept, which is the
    /// behaviour that makes hot reload safe: a typo never blanks the UI.
    pub fn reload(&self) -> Result<bool, ConfigError> {
        match read_config(&self.paths) {
            Ok(config) => {
                let changed = *self.sender.borrow() != config;
                if changed {
                    info!("configuration reloaded from disk");
                    // See save(): send() is a no-op without live receivers.
                    self.sender.send_replace(config);
                }
                Ok(changed)
            }
            Err(e) => {
                warn!(
                    code = e.code(),
                    %e,
                    "config reload failed; keeping the previous configuration"
                );
                Err(e)
            }
        }
    }

    /// Start watching the file and reloading on change.
    ///
    /// Idempotent: calling it twice keeps the existing watcher.
    ///
    /// # Errors
    ///
    /// Returns a watch error when the platform watcher cannot be created. That
    /// is not fatal; the app keeps running with a manual reload only.
    pub fn watch(&mut self) -> Result<(), ConfigError> {
        if self.watcher.is_some() {
            return Ok(());
        }
        let (tx, rx) = mpsc::channel::<()>();
        let mut watcher = notify::recommended_watcher(move |result: notify::Result<Event>| {
            match result {
                Ok(event) if is_relevant(&event) => {
                    // Any send error means the store is gone; dropping the
                    // event is correct then.
                    let _ = tx.send(());
                }
                Ok(_) => {}
                Err(e) => warn!(?e, "config watcher reported an error"),
            }
        })
        .map_err(|e| ConfigError::Watch(e.to_string()))?;

        let directory = self.paths.directory().to_path_buf();
        std::fs::create_dir_all(&directory).map_err(|source| ConfigError::CreateDir {
            path: directory.clone(),
            source,
        })?;
        watcher
            .watch(&directory, RecursiveMode::NonRecursive)
            .map_err(|e| ConfigError::Watch(e.to_string()))?;

        // The callback runs on the notify thread; re-reading the file there
        // would block it, so hand the work to a dedicated thread that also
        // performs the debounce.
        let paths = self.paths.clone();
        let sender = self.sender.clone();
        let handle = thread::Builder::new()
            .name("runtoy-config-watch".to_string())
            .spawn(move || loop {
                match rx.recv() {
                    Ok(()) => {
                        // Collect the burst of events an editor produces.
                        loop {
                            match rx.recv_timeout(DEBOUNCE) {
                                Ok(()) => continue,
                                Err(RecvTimeoutError::Timeout) => break,
                                Err(RecvTimeoutError::Disconnected) => return,
                            }
                        }
                        match read_config(&paths) {
                            Ok(config) => {
                                if *sender.borrow() != config {
                                    info!("configuration reloaded after an external change");
                                    // send() would be a no-op if no Receiver is
                                    // alive, leaving subscribers on the old value.
                                    sender.send_replace(config);
                                }
                            }
                            Err(e) => warn!(
                                code = e.code(),
                                %e,
                                "config change ignored; keeping the previous configuration"
                            ),
                        }
                    }
                    Err(_e) => return,
                }
            })
            .map_err(|e| ConfigError::Watch(e.to_string()))?;

        self.watcher = Some(watcher);
        self.watch_thread = Some(handle);
        Ok(())
    }
}

impl Drop for ConfigStore {
    fn drop(&mut self) {
        // Dropping the watcher closes its channel, which ends the thread loop.
        self.watcher.take();
        if let Some(handle) = self.watch_thread.take() {
            let _ = handle.join();
        }
    }
}

/// Only react to writes, renames and removals of anything in the directory.
fn is_relevant(event: &Event) -> bool {
    matches!(
        event.kind,
        EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_)
    )
}

/// Read and validate a config file.
pub fn read_config(paths: &ConfigPaths) -> Result<RuntoyConfig, ConfigError> {
    let file = paths.config_file();
    let text = std::fs::read_to_string(&file).map_err(|source| ConfigError::Io {
        path: file.clone(),
        source,
    })?;
    let config: RuntoyConfig = toml::from_str(&text).map_err(|source| ConfigError::Parse {
        path: file.clone(),
        source: Box::new(source),
    })?;
    config.validate()?;
    Ok(config)
}

/// Serialise and write a config file, creating the directory as needed.
pub fn write_config(paths: &ConfigPaths, config: &RuntoyConfig) -> Result<(), ConfigError> {
    let directory = paths.directory();
    std::fs::create_dir_all(directory).map_err(|source| ConfigError::CreateDir {
        path: directory.to_path_buf(),
        source,
    })?;
    let text = toml::to_string_pretty(config)
        .map_err(|source| ConfigError::Serialize(Box::new(source)))?;
    let file = paths.config_file();
    std::fs::write(&file, text).map_err(|source| ConfigError::Io {
        path: file.clone(),
        source,
    })?;
    debug!(path = %file.display(), "config written");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::atomic::{AtomicU32, Ordering};

    /// A unique scratch directory under the system temp dir.
    fn scratch() -> PathBuf {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("runtoy-config-test-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    #[test]
    fn config_paths_join_the_file_name() {
        let paths = ConfigPaths::from_dir(r"C:\Users\x\AppData\Roaming\Runtoy");
        assert!(paths.config_file().ends_with("config.toml"));
        assert_eq!(
            paths.directory().file_name().and_then(|s| s.to_str()),
            Some("Runtoy")
        );
    }

    #[test]
    fn first_run_writes_a_default_file() {
        let dir = scratch();
        let paths = ConfigPaths::from_dir(&dir);
        assert!(!paths.config_file().exists());
        let (store, warning) = ConfigStore::load(paths.clone());
        assert!(warning.is_none(), "first run must not warn");
        assert!(
            paths.config_file().exists(),
            "default config must be written"
        );
        assert_eq!(store.current(), RuntoyConfig::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn invalid_toml_yields_defaults_plus_a_warning() {
        let dir = scratch();
        let paths = ConfigPaths::from_dir(&dir);
        std::fs::write(paths.config_file(), "this is not toml {{{").expect("write bad file");
        let (store, warning) = ConfigStore::load(paths.clone());
        assert!(warning.is_some(), "a broken file must be reported");
        assert_eq!(
            store.current(),
            RuntoyConfig::default(),
            "must fall back to defaults"
        );
        // The broken file is left alone so the user can fix it.
        assert!(paths.config_file().exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_then_reload_round_trips() {
        let dir = scratch();
        let paths = ConfigPaths::from_dir(&dir);
        let (store, _w) = ConfigStore::load(paths.clone());
        let mut config = store.current();
        config.max_results = 42;
        config.hotkey = "Ctrl+Shift+Space".to_string();
        store.save(&config).expect("save");
        assert_eq!(store.current().max_results, 42);

        let reloaded = read_config(&paths).expect("read back");
        assert_eq!(reloaded.max_results, 42);
        assert_eq!(reloaded.hotkey, "Ctrl+Shift+Space");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn saving_an_invalid_config_is_refused() {
        let dir = scratch();
        let paths = ConfigPaths::from_dir(&dir);
        let (store, _w) = ConfigStore::load(paths);
        let mut config = store.current();
        config.max_results = 0;
        assert!(store.save(&config).is_err());
        assert_eq!(store.current().max_results, 8, "in-memory value unchanged");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reload_keeps_the_old_config_when_the_file_breaks() {
        let dir = scratch();
        let paths = ConfigPaths::from_dir(&dir);
        let (store, _w) = ConfigStore::load(paths.clone());
        std::fs::write(paths.config_file(), "not valid toml ][").expect("write");
        assert!(store.reload().is_err(), "reload must report the error");
        assert_eq!(
            store.current(),
            RuntoyConfig::default(),
            "old config survives"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reload_reports_whether_anything_changed() {
        let dir = scratch();
        let paths = ConfigPaths::from_dir(&dir);
        let (store, _w) = ConfigStore::load(paths.clone());
        assert!(!store.reload().expect("reload"), "nothing changed yet");
        let mut config = store.current();
        config.max_results = 20;
        write_config(&paths, &config).expect("write");
        assert!(store.reload().expect("reload"), "value changed");
        assert_eq!(store.current().max_results, 20);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn subscribers_see_the_updated_value() {
        let dir = scratch();
        let paths = ConfigPaths::from_dir(&dir);
        let (store, _w) = ConfigStore::load(paths);
        let mut rx = store.subscribe();
        let mut config = store.current();
        config.max_results = 33;
        store.save(&config).expect("save");
        rx.borrow_and_update();
        assert_eq!(rx.borrow().max_results, 33);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn watch_delivers_an_external_edit_to_subscribers() {
        let dir = scratch();
        let paths = ConfigPaths::from_dir(&dir);
        let (mut store, _w) = ConfigStore::load(paths.clone());
        let mut rx = store.subscribe();
        store.watch().expect("watcher starts");

        // Bump max_results the way an external editor would.
        let mut config = store.current();
        config.max_results = 17;
        write_config(&paths, &config).expect("external write");

        // The watcher debounces for 250ms; give it a generous window so this
        // stays reliable on a loaded CI machine.
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let mut seen = false;
        while std::time::Instant::now() < deadline {
            if rx.has_changed().unwrap_or(false) {
                rx.borrow_and_update();
                if rx.borrow().max_results == 17 {
                    seen = true;
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(
            seen,
            "hot reload should publish the externally written value"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn watch_keeps_the_old_config_when_the_edit_is_broken() {
        let dir = scratch();
        let paths = ConfigPaths::from_dir(&dir);
        let (mut store, _w) = ConfigStore::load(paths.clone());
        let before = store.current();
        store.watch().expect("watcher starts");

        std::fs::write(paths.config_file(), "broken toml ][").expect("write bad file");

        // Give the watcher time to notice and reject it.
        std::thread::sleep(Duration::from_millis(600));
        assert_eq!(
            store.current(),
            before,
            "a broken edit must not change the live configuration"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_appdata_still_yields_a_path() {
        // Whatever the machine looks like, discover() must either find a
        // directory or report NoConfigDir; it must never panic.
        match ConfigPaths::discover() {
            Ok(paths) => assert!(paths.config_file().ends_with("config.toml")),
            Err(e) => assert_eq!(e.code(), "config.no_dir"),
        }
    }
}
