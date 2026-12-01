//! Runtoy configuration: schema, defaults, TOML persistence, hot reload.
//!
//! The model is [RuntoyConfig]. Two things it deliberately keeps apart:
//!
//! * [PanelMode] is the shape of the palette window (full palette or a compact
//!   search box);
//! * [DockPosition] is an independent edge toolbar, a different window.
//!
//! Activation text is modelled by [Alias] rather than a bare char map, because
//! a direct alias (">") fires immediately while an indirect one ("file ") waits
//! for a space.
//!
//! What this crate does NOT do: it does not know about providers, does not parse
//! hotkeys (that is runtoy-hotkey), and never touches the UI.

#![deny(clippy::undocumented_unsafe_blocks)]

pub mod alias;
pub mod model;
pub mod store;

pub use alias::{Alias, AliasMatch, AliasTable};
pub use model::{
    default_prefixes, percent_encode, AppearanceConfig, BackdropTheme, BuiltinToggles, DockConfig,
    DockPosition, PanelConfig, PanelMode, RuntoyConfig, ValidationError, WebSearchEngine,
};
pub use store::{read_config, write_config, ConfigError, ConfigPaths, ConfigStore};
