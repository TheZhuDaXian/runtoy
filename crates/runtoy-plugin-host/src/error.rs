//! Everything that can go wrong between the host and one plugin.
//!
//! Every failure is **per plugin**: the manager logs it, marks that plugin
//! unhealthy and carries on. Nothing here is allowed to take down the host, so
//! none of these errors panic.

use std::path::PathBuf;

use runtoy_plugin_sdk::ErrorObject;

/// A failure caused by one plugin, one variant per row of the protocol
/// document's failure matrix.
#[derive(Debug, thiserror::Error)]
pub enum PluginError {
    /// The entry executable named by the manifest is not on disk.
    #[error("plugin entry point does not exist: {}", path.display())]
    EntryNotFound {
        /// The path that was looked up.
        path: PathBuf,
    },

    /// The directory contains neither plugin.toml nor a usable executable.
    #[error("no plugin entry point found in {}", dir.display())]
    NoEntryPoint {
        /// The plugin directory that was scanned.
        dir: PathBuf,
    },

    /// plugin.toml exists but could not be parsed.
    #[error("invalid plugin manifest {}: {message}", path.display())]
    Manifest {
        /// The manifest that failed to parse.
        path: PathBuf,
        /// The parser's complaint.
        message: String,
    },

    /// The operating system refused to start the process.
    #[error("failed to start plugin {plugin_id}: {source}")]
    Spawn {
        /// Plugin id used in logs.
        plugin_id: String,
        /// Why the spawn failed (permissions, wrong architecture, not a PE).
        #[source]
        source: std::io::Error,
    },

    /// The plugin never answered the handshake.
    #[error("plugin {plugin_id} did not complete the handshake within {timeout_ms} ms")]
    HandshakeTimeout {
        /// Plugin id used in logs.
        plugin_id: String,
        /// The budget that was exceeded.
        timeout_ms: u64,
    },

    /// The plugin answered the handshake, but with a result the host cannot use.
    #[error("plugin {plugin_id} sent an unusable handshake: {error}")]
    MalformedHandshake {
        /// Plugin id used in logs.
        plugin_id: String,
        /// The error object or decode failure.
        error: String,
    },

    /// The plugin answered the handshake with an error object.
    #[error("plugin {plugin_id} rejected the handshake: {error}")]
    HandshakeRejected {
        /// Plugin id used in logs.
        plugin_id: String,
        /// The error object the plugin sent back. Boxed to keep the error enum
        /// small: every function in this crate returns Result<_, PluginError>.
        error: Box<ErrorObject>,
    },

    /// The plugin answered the handshake with an incompatible major version.
    #[error("plugin {plugin_id} speaks protocol {plugin}, host speaks {host}")]
    IncompatibleProtocol {
        /// Plugin id used in logs.
        plugin_id: String,
        /// The version the plugin reported.
        plugin: String,
        /// The version the host requested.
        host: String,
    },

    /// The plugin process went away while a call was in flight.
    #[error("plugin {plugin_id} is gone: {detail}")]
    Crashed {
        /// Plugin id used in logs.
        plugin_id: String,
        /// What the host noticed (EOF, broken pipe, exit code).
        detail: String,
    },

    /// A call did not answer in time. The process is **not** killed.
    #[error("plugin {plugin_id} did not answer {method} within {timeout_ms} ms")]
    Timeout {
        /// Plugin id used in logs.
        plugin_id: String,
        /// Method that timed out.
        method: String,
        /// The budget that was exceeded.
        timeout_ms: u64,
    },

    /// A line on the wire was not a message this protocol understands.
    #[error("plugin {plugin_id} sent malformed data: {detail}")]
    Malformed {
        /// Plugin id used in logs.
        plugin_id: String,
        /// What was wrong with the line.
        detail: String,
    },

    /// The plugin was restarted too often and is disabled for this session.
    #[error("plugin {plugin_id} is disabled after {restarts} restarts")]
    Disabled {
        /// Plugin id used in logs.
        plugin_id: String,
        /// How many restarts were spent.
        restarts: u32,
    },

    /// The plugin already exited; there is no channel to talk over.
    #[error("plugin {plugin_id} is not running")]
    NotRunning {
        /// Plugin id used in logs.
        plugin_id: String,
    },

    /// The plugin answered that it does not implement this method.
    ///
    /// This is a normal answer, not a fault: optional methods such as defaults
    /// may be missing.
    #[error("plugin {plugin_id} does not implement {method}")]
    UnsupportedMethod {
        /// Plugin id used in logs.
        plugin_id: String,
        /// The method the plugin does not implement.
        method: String,
    },

    /// The plugin is paused after repeated timeouts.
    #[error("plugin {plugin_id} is cooling down for another {remaining_ms} ms")]
    CoolingDown {
        /// Plugin id used in logs.
        plugin_id: String,
        /// Milliseconds left before it is used again.
        remaining_ms: u64,
    },

    /// The plugin answered the call with an error object.
    #[error("plugin {plugin_id} rejected {method}: {error}")]
    Rejected {
        /// Plugin id used in logs.
        plugin_id: String,
        /// Method that was rejected.
        method: String,
        /// The error object the plugin sent back. Boxed for the same reason as
        /// in HandshakeRejected.
        error: Box<ErrorObject>,
    },

    /// Reading or writing the plugin's pipes failed.
    #[error("i/o error talking to plugin {plugin_id}: {source}")]
    Io {
        /// Plugin id used in logs.
        plugin_id: String,
        /// The underlying pipe error.
        #[source]
        source: std::io::Error,
    },
}

impl PluginError {
    /// The plugin this error belongs to, when it belongs to one.
    ///
    /// Used by the manager so a failure is reported against the right plugin
    /// instead of aborting the whole load.
    pub fn plugin_id(&self) -> Option<&str> {
        match self {
            Self::EntryNotFound { .. } | Self::NoEntryPoint { .. } | Self::Manifest { .. } => None,
            Self::Spawn { plugin_id, .. }
            | Self::HandshakeTimeout { plugin_id, .. }
            | Self::MalformedHandshake { plugin_id, .. }
            | Self::HandshakeRejected { plugin_id, .. }
            | Self::IncompatibleProtocol { plugin_id, .. }
            | Self::Crashed { plugin_id, .. }
            | Self::Timeout { plugin_id, .. }
            | Self::Malformed { plugin_id, .. }
            | Self::Disabled { plugin_id, .. }
            | Self::NotRunning { plugin_id }
            | Self::UnsupportedMethod { plugin_id, .. }
            | Self::CoolingDown { plugin_id, .. }
            | Self::Rejected { plugin_id, .. }
            | Self::Io { plugin_id, .. } => Some(plugin_id),
        }
    }

    /// True when retrying later could plausibly succeed.
    ///
    /// The manager uses this to decide between dropping the entry and backing
    /// off before a restart.
    pub fn is_retryable(&self) -> bool {
        matches!(
            self,
            Self::Spawn { .. }
                | Self::HandshakeTimeout { .. }
                | Self::MalformedHandshake { .. }
                | Self::Crashed { .. }
                | Self::Io { .. }
                | Self::NotRunning { .. }
                | Self::CoolingDown { .. }
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_scoped_variants_report_their_id() {
        let crashed = PluginError::Crashed {
            plugin_id: "hello".to_string(),
            detail: "eof".to_string(),
        };
        assert_eq!(crashed.plugin_id(), Some("hello"));
        assert!(crashed.is_retryable());
    }

    #[test]
    fn manifest_problems_are_not_plugin_scoped() {
        let error = PluginError::Manifest {
            path: PathBuf::from("plugins/x/plugin.toml"),
            message: "missing field entry".to_string(),
        };
        assert_eq!(error.plugin_id(), None);
        assert!(!error.is_retryable());
    }

    #[test]
    fn unsupported_method_is_not_a_fault() {
        let error = PluginError::UnsupportedMethod {
            plugin_id: "hello".to_string(),
            method: "defaults".to_string(),
        };
        assert!(!error.is_retryable());
        assert_eq!(error.plugin_id(), Some("hello"));
    }

    #[test]
    fn a_timeout_is_not_retryable_so_the_process_is_kept() {
        let error = PluginError::Timeout {
            plugin_id: "hello".to_string(),
            method: "search".to_string(),
            timeout_ms: 500,
        };
        assert!(!error.is_retryable());
        assert_eq!(error.plugin_id(), Some("hello"));
    }
}
