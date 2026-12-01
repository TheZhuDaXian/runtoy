//! # runtoy-plugin-sdk
//!
//! Write a Runtoy palette plugin as a **separate executable** that talks
//! JSON-RPC 2.0 with the Runtoy host over stdin/stdout, one JSON object per line
//! (JSON Lines, UTF-8).
//!
//! This crate owns three things:
//!
//! 1. [protocol] — the wire types of docs/02-plugin-protocol.md, version 1.0.
//! 2. [io] — JSON Lines framing ([io::JsonLineReader] and [io::JsonLineWriter]).
//! 3. [run] — a blocking server loop: you implement [PluginHandler] and call
//!    [run]; handshaking, dispatch, error mapping and shutdown are already done.
//!
//! It deliberately does **not** depend on runtoy-types: a plugin is a separate
//! process and must not link the host's internal contract crate. [ItemJson] and
//! friends are the wire mirror of the host types, field for field.
//!
//! Built-in providers (start menu search, calculator, ...) are compiled into the
//! host and do **not** use this crate. Only third-party extensions are sidecars.
//!
//! ## Rules that will bite you
//!
//! * **stdout is the protocol channel.** Never write logs or progress there.
//! * If you enable tracing, install the subscriber with an explicit stderr
//!   writer — the default writer is stdout and will corrupt the protocol:
//!   install it with the writer set to std::io::stderr.
//!
//! ## Complete plugin
//!
//! ```no_run
//! use runtoy_plugin_sdk::{
//!     run, ActionJson, ExecuteOutcome, IconJson, ItemJson, PluginHandler, QueryJson,
//! };
//!
//! struct Hello;
//!
//! impl PluginHandler for Hello {
//!     fn id(&self) -> &str {
//!         "hello"
//!     }
//!     fn name(&self) -> &str {
//!         "Hello Plugin"
//!     }
//!     fn version(&self) -> &str {
//!         "0.1.0"
//!     }
//!     fn prefixes(&self) -> Vec<String> {
//!         vec!["h".to_string()]
//!     }
//!
//!     fn search(&self, query: &QueryJson, limit: usize) -> Vec<ItemJson> {
//!         (0..limit)
//!             .map(|i| {
//!                 ItemJson::new(
//!                     format!("hello:{i}"),
//!                     format!("你好，{}", query.text),
//!                     ActionJson::CopyText(query.text.clone()),
//!                 )
//!                 .with_subtitle("来自 hello 插件")
//!                 .with_icon(IconJson::Glyph("\u{e8bd}".to_string()))
//!                 .with_score(500)
//!             })
//!             .collect()
//!     }
//!
//!     fn execute(&self, item: &ItemJson) -> ExecuteOutcome {
//!         eprintln!("executed {}", item.id);
//!         ExecuteOutcome::Ok
//!     }
//! }
//!
//! fn main() -> std::process::ExitCode {
//!     run(Hello)
//! }
//! ```
//!
//! The host side lives in runtoy-plugin-host; the normative description of the
//! protocol lives in docs/02-plugin-protocol.md.

#![forbid(unsafe_code)]

mod error;
pub mod io;
pub mod protocol;
mod server;

pub use error::SdkError;
pub use protocol::{
    codes, methods, version_compatible, ActionJson, Capabilities, DefaultsParams, ErrorObject,
    ExecuteResult, IconJson, InitializeParams, InitializeResult, ItemJson, QueryJson,
    RpcNotification, RpcRequest, SearchParams, SearchResult, SpawnJson, WireMessage,
    JSONRPC_VERSION, PROTOCOL_VERSION,
};
pub use server::{
    default_initialize_check, run, run_with, ExecuteOutcome, PluginHandler,
};
