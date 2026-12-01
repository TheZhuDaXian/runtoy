//! Loading every plugin in the plugins directory and handing them to the app.
//!
//! PluginManager is the only entry point the application shell needs: it scans
//! the directory, starts each plugin once to read its handshake, and returns the
//! survivors as runtoy_types::Provider trait objects.
//!
//! Fault isolation is the whole point of this module. Every failure mode of
//! protocol section 15 (missing entry, spawn failure, handshake timeout, search
//! timeout, malformed JSON, mid-flight crash) is turned into a log line plus a
//! missing provider. No failure removes another plugin and no failure unwinds
//! into the application.

use std::path::{Path, PathBuf};

use runtoy_types::Provider;

use crate::error::PluginError;
use crate::manifest::{self, DiscoveredPlugin, PluginManifest};
use crate::process::{PluginProcess, PluginSpec, RestartPolicy, Timeouts};
use crate::provider::PluginProvider;

/// What happened to one plugin during loading, for the settings UI and the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadReport {
    /// Plugin id as resolved from plugin.toml or the directory name.
    pub id: String,
    /// Directory the plugin was loaded from.
    pub dir: PathBuf,
    /// Executable that was spawned.
    pub entry: PathBuf,
    /// True when the handshake succeeded and a provider was produced.
    pub loaded: bool,
    /// Human readable reason when it was not.
    pub error: Option<String>,
}

/// Config for a whole plugin-manager run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagerConfig {
    /// Directory that contains one subdirectory per plugin.
    pub plugins_dir: PathBuf,
    /// Per-call time budgets.
    pub timeouts: Timeouts,
    /// Restart policy applied to every plugin.
    pub policy: RestartPolicy,
    /// Start every plugin during load instead of on first use.
    pub eager: bool,
}

impl ManagerConfig {
    /// Config for a plugins directory with the protocol defaults.
    pub fn new(plugins_dir: impl Into<PathBuf>) -> Self {
        Self {
            plugins_dir: plugins_dir.into(),
            timeouts: Timeouts::default(),
            policy: RestartPolicy::default(),
            eager: true,
        }
    }
}

impl Default for ManagerConfig {
    fn default() -> Self {
        Self::new(default_plugins_dir())
    }
}

/// The per-user plugin directory: %APPDATA%\Runtoy\plugins on Windows.
pub fn default_plugins_dir() -> PathBuf {
    match std::env::var_os("APPDATA") {
        Some(appdata) => PathBuf::from(appdata).join("Runtoy").join("plugins"),
        None => PathBuf::from("plugins"),
    }
}

/// Loads plugins and owns their processes.
#[derive(Debug, Default)]
pub struct PluginManager {
    config: ManagerConfig,
    loaded: Vec<PluginProvider>,
    reports: Vec<LoadReport>,
}

impl PluginManager {
    /// Create a manager for a plugins directory.
    pub fn new(config: ManagerConfig) -> Self {
        Self {
            config,
            loaded: Vec::new(),
            reports: Vec::new(),
        }
    }

    /// Create a manager for the per-user plugin directory.
    pub fn with_default_dir() -> Self {
        Self::new(ManagerConfig::default())
    }

    /// The config this manager runs with.
    pub fn config(&self) -> &ManagerConfig {
        &self.config
    }

    /// What happened to every plugin directory that was scanned.
    pub fn reports(&self) -> &[LoadReport] {
        &self.reports
    }

    /// The plugins that loaded successfully.
    pub fn providers(&self) -> &[PluginProvider] {
        &self.loaded
    }

    /// Scan the plugins directory and start every plugin in it.
    ///
    /// Plugins that fail to start are logged and skipped; this never returns an
    /// error and never panics. Call it again to rescan (hot reload): the
    /// previously loaded processes are shut down first.
    pub fn load_all(&mut self) -> Vec<Box<dyn Provider>> {
        self.shutdown_all();
        self.reports.clear();
        let discovered = manifest::discover(&self.config.plugins_dir);
        tracing::info!(
            dir = %self.config.plugins_dir.display(),
            count = discovered.len(),
            "scanning plugins"
        );
        for plugin in discovered {
            if let Some(provider) = self.load_one(&plugin) {
                self.loaded.push(provider);
            }
        }
        self.boxed_providers()
    }

    /// Load a single already-discovered plugin.
    ///
    /// Returns None when the plugin is unusable; the reason is in [PluginManager::reports].
    ///
    /// With ManagerConfig::eager disabled the process is not started here, so the
    /// display name and activation prefixes stay at whatever plugin.toml said and
    /// are not refreshed from the handshake later. Enable eager loading when the
    /// palette must show accurate prefixes before the first query.
    pub fn load_one(&mut self, plugin: &DiscoveredPlugin) -> Option<PluginProvider> {
        let mut spec = PluginSpec::new(
            plugin.manifest.effective_id(&plugin.dir),
            plugin.entry.clone(),
            plugin.dir.clone(),
        );
        spec.settings = plugin.manifest.settings.clone();

        let process = PluginProcess::new(spec)
            .with_timeouts(self.config.timeouts)
            .with_policy(self.config.policy.clone());

        if self.config.eager {
            if let Err(error) = process.ensure_ready() {
                tracing::warn!(
                    plugin = %plugin.manifest.effective_id(&plugin.dir),
                    %error,
                    "plugin failed to start, skipping"
                );
                self.reports.push(LoadReport {
                    id: plugin.manifest.effective_id(&plugin.dir),
                    dir: plugin.dir.clone(),
                    entry: plugin.entry.clone(),
                    loaded: false,
                    error: Some(error.to_string()),
                });
                return None;
            }
        }

        let mut merged: PluginManifest = plugin.manifest.clone();
        if let Some(handshake) = process.handshake() {
            merged.apply_handshake(&handshake);
        }
        let id = merged.effective_id(&plugin.dir);
        let name = merged.effective_name(&plugin.dir);
        let prefixes = merged.prefix_chars();

        tracing::info!(
            plugin = %id,
            name = %name,
            prefixes = ?prefixes,
            "plugin loaded"
        );
        self.reports.push(LoadReport {
            id: id.clone(),
            dir: plugin.dir.clone(),
            entry: plugin.entry.clone(),
            loaded: true,
            error: None,
        });
        Some(PluginProvider::new(id, name, prefixes, process))
    }

    /// The loaded plugins as trait objects for the provider registry.
    pub fn boxed_providers(&self) -> Vec<Box<dyn Provider>> {
        self.loaded
            .iter()
            .map(|provider| Box::new(provider.clone()) as Box<dyn Provider>)
            .collect()
    }

    /// Stop every plugin politely, with a hard kill as the fallback.
    pub fn shutdown_all(&mut self) {
        for provider in &self.loaded {
            provider.process().shutdown();
        }
        self.loaded.clear();
    }

    /// Number of plugins that loaded.
    pub fn len(&self) -> usize {
        self.loaded.len()
    }

    /// True when no plugin loaded.
    pub fn is_empty(&self) -> bool {
        self.loaded.is_empty()
    }
}

impl Drop for PluginManager {
    fn drop(&mut self) {
        self.shutdown_all();
    }
}

/// Discover plugins without starting them, for a settings page that only wants
/// to list what is installed.
pub fn list_installed(dir: &Path) -> Vec<DiscoveredPlugin> {
    manifest::discover(dir)
}

/// Turn a discovery or start error into the message shown to the user.
pub fn describe_failure(error: &PluginError) -> String {
    match error {
        PluginError::EntryNotFound { path } => {
            format!("插件入口不存在：{}", path.display())
        }
        PluginError::NoEntryPoint { dir } => {
            format!("目录里找不到可执行文件：{}", dir.display())
        }
        PluginError::Manifest { path, message } => {
            format!("plugin.toml 解析失败（{}）：{message}", path.display())
        }
        PluginError::Spawn { .. } => "插件进程启动失败".to_string(),
        PluginError::HandshakeTimeout { .. } => "插件握手超时".to_string(),
        PluginError::MalformedHandshake { .. } => "插件握手返回了无法解析的数据".to_string(),
        PluginError::HandshakeRejected { .. } => "插件拒绝了握手".to_string(),
        PluginError::IncompatibleProtocol { plugin, host, .. } => {
            format!("协议版本不兼容：插件 {plugin}，主程序 {host}")
        }
        PluginError::Crashed { .. } => "插件进程崩溃".to_string(),
        PluginError::Timeout { .. } => "插件响应超时".to_string(),
        PluginError::Malformed { .. } => "插件返回了无法解析的数据".to_string(),
        PluginError::Disabled { .. } => "插件已被停用".to_string(),
        PluginError::NotRunning { .. } => "插件没有在运行".to_string(),
        PluginError::UnsupportedMethod { method, .. } => {
            format!("插件不支持方法 {method}")
        }
        PluginError::CoolingDown { remaining_ms, .. } => {
            format!("插件冷却中，还需 {remaining_ms} ms")
        }
        PluginError::Rejected { .. } => "插件返回了错误".to_string(),
        PluginError::Io { .. } => "与插件的管道读写失败".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_plugins_directory_loads_nothing_and_does_not_fail() {
        let mut manager = PluginManager::new(ManagerConfig::new("definitely/not/here"));
        let providers = manager.load_all();
        assert!(providers.is_empty());
        assert!(manager.is_empty());
        assert_eq!(manager.len(), 0);
    }

    #[test]
    fn every_failure_mode_has_a_human_message() {
        let cases = [
            PluginError::EntryNotFound {
                path: PathBuf::from("a.exe"),
            },
            PluginError::NoEntryPoint {
                dir: PathBuf::from("a"),
            },
            PluginError::Manifest {
                path: PathBuf::from("a/plugin.toml"),
                message: "bad".to_string(),
            },
            PluginError::Spawn {
                plugin_id: "a".to_string(),
                source: std::io::Error::other("no"),
            },
            PluginError::HandshakeTimeout {
                plugin_id: "a".to_string(),
                timeout_ms: 5000,
            },
            PluginError::MalformedHandshake {
                plugin_id: "a".to_string(),
                error: "bad".to_string(),
            },
            PluginError::Crashed {
                plugin_id: "a".to_string(),
                detail: "eof".to_string(),
            },
            PluginError::Timeout {
                plugin_id: "a".to_string(),
                method: "search".to_string(),
                timeout_ms: 500,
            },
            PluginError::Malformed {
                plugin_id: "a".to_string(),
                detail: "bad json".to_string(),
            },
            PluginError::Disabled {
                plugin_id: "a".to_string(),
                restarts: 4,
            },
            PluginError::CoolingDown {
                plugin_id: "a".to_string(),
                remaining_ms: 1000,
            },
        ];
        for error in cases {
            let message = describe_failure(&error);
            assert!(!message.is_empty(), "no message for {error:?}");
        }
    }

    #[test]
    fn default_plugins_dir_ends_with_plugins() {
        let dir = default_plugins_dir();
        assert_eq!(dir.file_name().and_then(|n| n.to_str()), Some("plugins"));
    }

    #[test]
    fn listing_installed_in_a_missing_directory_is_empty() {
        assert!(list_installed(Path::new("definitely/not/here")).is_empty());
    }
}
