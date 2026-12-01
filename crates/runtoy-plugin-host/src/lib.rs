//! # runtoy-plugin-host
//!
//! The third-party side of the Runtoy palette: plugins are **sidecar
//! executables** that speak JSON-RPC 2.0 over stdin/stdout, one JSON object per
//! line. This crate spawns them, keeps the channel healthy and exposes each one
//! as a runtoy_types::Provider.
//!
//! What lives here:
//!
//! * [manifest] — plugin.toml parsing and plugins-directory discovery.
//! * [process] — the child process, its request/response correlation table, the
//!   time budgets and the restart policy.
//! * [provider] — the field-for-field bridge between the wire types and
//!   runtoy_types, wrapped as a Provider.
//! * [manager] — scan, start, isolate failures, hand out the provider list.
//!
//! What does **not** live here: built-in providers (start menu search, the
//! calculator, web search). Those are compiled into the application and never go
//! through a sidecar; only third-party extensions do. The protocol itself is
//! specified in docs/02-plugin-protocol.md and mirrored in runtoy-plugin-sdk.
//!
//! Failure handling is the point of the crate. A plugin that is missing, cannot
//! start, never shakes hands, times out, returns garbage or dies mid-call costs
//! its own results and nothing else: every path produces a PluginError, which the
//! manager logs, and the palette carries on with the other providers.
//!
//! # Example
//!
//! ```no_run
//! use runtoy_plugin_host::{ManagerConfig, PluginManager};
//!
//! let mut manager = PluginManager::new(ManagerConfig::new("plugins"));
//! let providers = manager.load_all();
//! for provider in &providers {
//!     println!("{} -> {}", provider.id(), provider.name());
//! }
//! ```

#![forbid(unsafe_code)]

pub mod error;
pub mod manager;
pub mod manifest;
pub mod process;
pub mod provider;

pub use error::PluginError;
pub use manager::{
    default_plugins_dir, describe_failure, list_installed, LoadReport, ManagerConfig, PluginManager,
};
pub use manifest::{discover, discover_one, DiscoveredPlugin, PluginManifest};
pub use process::{
    Health, PluginProcess, PluginSpec, RestartPolicy, Timeouts, HOST_NAME, HOST_VERSION,
};
pub use provider::{convert, score_item, PluginProvider};
