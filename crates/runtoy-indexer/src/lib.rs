//! Runtoy application launcher index.
//!
//! # What this crate does
//!
//! It builds an in-memory catalogue of the applications a user can launch and
//! exposes it as a [`runtoy_types::Provider`]:
//!
//! * scans the machine-wide and per-user Start Menu `Programs` folders for
//!   `.lnk` shortcuts (parsed through `IShellLinkW` + `IPersistFile`) and
//!   `.url` internet shortcuts (parsed as INI),
//! * enumerates packaged (UWP / MSIX) applications through the WinRT
//!   `PackageManager` and launches them with `IApplicationActivationManager`,
//! * keeps the result in an atomically swappable snapshot that a background
//!   thread rebuilds on a TTL, and
//! * answers queries from memory only, scoring with
//!   [`runtoy_types::score::field`].
//!
//! # What this crate does not do
//!
//! It owns no window, no UI and no configuration file. It never executes an
//! [`runtoy_types::Action`] except the packaged-app activation it alone knows
//! how to perform; the application shell does the rest. It does not index files
//! (that is phase two and goes through Windows Search, not the USN journal).
//!
//! # Failure philosophy
//!
//! Nothing in this crate panics on external input. A missing directory, an
//! unreadable shortcut, a corrupt `.url` file, a failing COM call, an absent
//! package manager or a locked-down account each reduce the number of indexed
//! applications and emit a `tracing` warning; none of them abort the refresh or
//! leave the shell without a usable index.
//!
//! # Typing latency
//!
//! [`AppProvider::search`] runs on every keystroke. It only reads the snapshot
//! behind one atomic load, never touches the disk, and never allocates except
//! for the returned [`runtoy_types::Item`]s.
//!
//! # Getting started
//!
//! ```no_run
//! use runtoy_indexer::{AppProvider, IndexConfig};
//! use runtoy_types::Provider;
//!
//! // Starts a background refresher; the first snapshot lands within a few ms.
//! let provider = AppProvider::new(IndexConfig::default());
//! let items = provider.search(&runtoy_types::Query::parse("calc"), 10);
//! assert!(items.len() <= 10);
//! ```
//!
//! # Wiring contract for the application shell
//!
//! 1. Construct **one** [`AppProvider`] for the process lifetime with
//!    [`AppProvider::new`]. It owns the index and the refresher thread; do not
//!    create one per query.
//! 2. Register it with the palette's provider registry. It claims no activation
//!    prefix, so it participates in every unprefixed query.
//! 3. On a configuration change, call [`AppProvider::set_aliases`] (cheap, no
//!    refresh). Only directory or TTL changes need a new provider.
//! 4. Call [`AppProvider::refresh`] from a "refresh now" command; it blocks for
//!    the duration of one scan, so keep it off the UI thread.
//! 5. [`AppProvider::execute`] handles the packaged-app launch itself and
//!    returns `Ok(())` for every other [`runtoy_types::Action`], meaning "the
//!    shell should perform this one".
//! 6. Dropping the provider stops and joins the refresher thread, so it must be
//!    dropped before the process exits, not merely leaked.

#![deny(missing_docs)]
#![deny(unsafe_op_in_unsafe_fn)]

//
// Each module carries its own `//!` documentation; the one-line comments here
// exist so the module list reads as an overview in rustdoc.
/// User-defined aliases and their expansion rules.
pub mod alias;
/// Packaged (UWP / MSIX) app enumeration and activation.
///
/// The WinRT implementation is compiled only with the `uwp` feature (on by
/// default); without it the module keeps its API and degrades to an empty
/// enumeration, so callers never need a `cfg`.
pub mod appx;
/// `AppEntry`, `AppKind` and the entry model.
pub mod entry;
/// `IndexError` and the failure taxonomy.
pub mod error;
/// The atomic snapshot and its background refresher.
pub mod index;
/// The optional `PinyinIndexer` extension point.
pub mod pinyin;
/// The `runtoy_types::Provider` implementation.
pub mod provider;
/// Scoring weights and the pure ranking rule.
pub mod scoring;
/// `.lnk` parsing through `IShellLinkW`.
pub mod shell_link;
/// Start Menu directory scanning.
pub mod start_menu;
/// `.url` internet shortcut parsing.
pub mod url_shortcut;

mod com;
mod conv;

pub use alias::{AliasEntry, AliasExpansion, AliasMap};
pub use appx::PackagedApp;
pub use entry::{AppEntry, AppKind, Icon};
pub use error::IndexError;
pub use index::{AppIndex, IndexConfig, IndexWorker, RefreshStats, DEFAULT_TTL};
pub use pinyin::{PinyinIndexer, SharedPinyinIndexer};
pub use provider::{AppProvider, DEFAULT_LIMIT, PROVIDER_ID};
pub use start_menu::ScanLimits;
pub use url_shortcut::UrlShortcut;
