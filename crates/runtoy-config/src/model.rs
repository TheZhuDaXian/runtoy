//! The Runtoy configuration model, its defaults, and its TOML mapping.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::alias::{Alias, AliasTable};

/// The whole of config.toml.
///
/// Every field carries its own serde default rather than the struct carrying
/// #[serde(default)], because a struct-level default fills missing fields from
/// the FIELD type (String::new(), 0, empty Vec), which would turn a hand-written
/// partial config into an empty hotkey and a zero result limit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuntoyConfig {
    /// The global hotkey, written the way a user would write it.
    #[serde(default = "d_hotkey")]
    pub hotkey: String,
    /// "system", "light" or "dark".
    #[serde(default = "d_theme")]
    pub theme: String,
    /// Which palette surface to show when the hotkey fires.
    #[serde(default)]
    pub panel: PanelConfig,
    /// The independent dock toolbar, if the user wants one.
    #[serde(default)]
    pub dock: DockConfig,
    /// Colours and motion beyond the theme name.
    #[serde(default)]
    pub appearance: AppearanceConfig,
    /// How many results the UI shows at once.
    #[serde(default = "d_max_results")]
    pub max_results: usize,
    /// Activation aliases such as ">" or "file ".
    #[serde(default = "d_aliases")]
    pub aliases: AliasTable,
    /// Single-character activation prefixes mapped to a provider id.
    ///
    /// Keyed by String, not char: TOML requires every table key to be a string,
    /// so a HashMap<char, _> fails to serialise with KeyNotString. The public
    /// lookup takes a char and stringifies it, so callers are unaffected.
    #[serde(default = "d_prefixes")]
    pub prefixes: HashMap<String, String>,
    /// Which built-in command groups are enabled.
    #[serde(default)]
    pub builtin: BuiltinToggles,
    /// Web search engines offered by the websearch command.
    #[serde(default = "d_engines")]
    pub web_search_engines: Vec<WebSearchEngine>,
    /// Per-plugin enable flags, keyed by plugin id.
    #[serde(default)]
    pub extensions: HashMap<String, bool>,
    /// Start Runtoy when the user logs in.
    #[serde(default)]
    pub autostart: bool,
}

fn d_hotkey() -> String {
    // Alt+Space, chosen by the project owner. Win+Alt+Space is PowerToys' binding;
    // opting for a plain Alt chord avoids colliding with it when both run.
    "Alt+Space".to_string()
}
fn d_theme() -> String {
    "system".to_string()
}
fn d_panel_alpha() -> f64 {
    // Matches --panel-alpha in ui/style.css so the first paint has no jump.
    0.92
}
fn d_max_results() -> usize {
    8
}
fn d_aliases() -> AliasTable {
    AliasTable::defaults()
}
fn d_prefixes() -> HashMap<String, String> {
    default_prefixes()
}
fn d_engines() -> Vec<WebSearchEngine> {
    WebSearchEngine::defaults()
}

/// The prefixes Runtoy knows out of the box.
///
/// These are the literal characters runtoy_types::Query already recognises.
/// Anything longer, or anything needing the direct/indirect distinction,
/// belongs in the alias table instead.
pub fn default_prefixes() -> HashMap<String, String> {
    let mut prefixes = HashMap::new();
    prefixes.insert(">".to_string(), "shell".to_string());
    prefixes.insert("?".to_string(), "websearch".to_string());
    prefixes.insert("@".to_string(), "apps".to_string());
    prefixes
}

impl Default for RuntoyConfig {
    fn default() -> Self {
        Self {
            hotkey: d_hotkey(),
            theme: d_theme(),
            panel: PanelConfig::default(),
            dock: DockConfig::default(),
            appearance: AppearanceConfig::default(),
            max_results: d_max_results(),
            aliases: d_aliases(),
            prefixes: d_prefixes(),
            builtin: BuiltinToggles::default(),
            web_search_engines: d_engines(),
            extensions: HashMap::new(),
            autostart: false,
        }
    }
}

/// Which surface the hotkey opens.
///
/// This is NOT dock position. A palette is either the full list of results or a
/// single-line compact box; the dock is a separate window entirely.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelMode {
    /// Full palette: query box plus a result list.
    #[default]
    FullPalette,
    /// Compact search box only, expanding as the user types.
    CompactSearchBox,
}

/// Where the dock toolbar sits on screen.
///
/// The dock is an appbar-like strip pinned to a screen edge; it is a different
/// window from the palette and has nothing to do with panel shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DockPosition {
    /// No dock at all.
    #[default]
    Hidden,
    /// Vertical strip on the left edge.
    Left,
    /// Horizontal strip along the top edge.
    Top,
    /// Horizontal strip along the bottom edge.
    Bottom,
    /// Vertical strip on the right edge.
    Right,
}

/// Palette shape and placement preferences.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PanelConfig {
    /// Full palette or compact box.
    #[serde(default)]
    pub mode: PanelMode,
    /// Where to place the panel vertically, in permille of the free space.
    #[serde(default = "d_vertical_anchor")]
    pub vertical_anchor_permille: i32,
    /// Open the palette on the monitor with the mouse pointer rather than the
    /// primary monitor.
    #[serde(default = "d_true")]
    pub follow_cursor_monitor: bool,
    /// Hide the palette as soon as it loses focus.
    #[serde(default = "d_true")]
    pub hide_on_focus_loss: bool,
}

fn d_vertical_anchor() -> i32 {
    250
}
fn d_true() -> bool {
    true
}

impl Default for PanelConfig {
    fn default() -> Self {
        Self {
            mode: PanelMode::default(),
            vertical_anchor_permille: d_vertical_anchor(),
            follow_cursor_monitor: d_true(),
            hide_on_focus_loss: d_true(),
        }
    }
}

/// The dock toolbar, a separate window pinned to a screen edge.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DockConfig {
    /// Which edge, or Hidden for no dock.
    #[serde(default)]
    pub position: DockPosition,
    /// Whether the dock reserves screen space like a taskbar (AppBar) or floats
    /// over other windows.
    #[serde(default = "d_true")]
    pub reserve_screen_space: bool,
    /// Thickness of the strip in device-independent pixels.
    #[serde(default = "d_thickness")]
    pub thickness: u32,
    /// Item ids pinned to the dock, in display order.
    #[serde(default)]
    pub pinned: Vec<String>,
}

fn d_thickness() -> u32 {
    48
}

impl Default for DockConfig {
    fn default() -> Self {
        Self {
            position: DockPosition::default(),
            reserve_screen_space: d_true(),
            thickness: d_thickness(),
            pinned: Vec::new(),
        }
    }
}

/// Colours and motion beyond the theme name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppearanceConfig {
    /// DWM backdrop material for the palette window.
    #[serde(default)]
    pub backdrop: BackdropTheme,
    /// Round the window corners.
    #[serde(default = "d_true")]
    pub rounded_corners: bool,
    /// Animate open and close.
    #[serde(default = "d_true")]
    pub animations: bool,
    /// Panel opacity, 0.0 to 1.0.
    ///
    /// Applied by the front end as a CSS custom property rather than by the
    /// window: the panel is drawn by the WebView, so its background alpha is a
    /// style concern, while `backdrop` is what asks DWM for real blur.
    #[serde(default = "d_panel_alpha")]
    pub panel_alpha: f64,
}

impl Default for AppearanceConfig {
    fn default() -> Self {
        Self {
            backdrop: BackdropTheme::default(),
            rounded_corners: d_true(),
            animations: d_true(),
            panel_alpha: d_panel_alpha(),
        }
    }
}

/// Backdrop material names, mirrored by runtoy-window's BackdropMaterial.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackdropTheme {
    /// Opaque.
    None,
    /// Windows 11 translucent material.
    #[default]
    Acrylic,
    /// Wallpaper-tinted material.
    Mica,
    /// Alternate mica.
    MicaAlt,
}

/// On/off switches for the built-in command groups.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuiltinToggles {
    /// "2*(3+4)" style arithmetic results.
    #[serde(default = "d_true")]
    pub calculator: bool,
    /// "now", "unix", timestamp conversion.
    #[serde(default = "d_true")]
    pub time: bool,
    /// Configured web search engines.
    #[serde(default = "d_true")]
    pub websearch: bool,
    /// Lock, sleep, restart, open settings pages.
    #[serde(default = "d_true")]
    pub system: bool,
}

impl Default for BuiltinToggles {
    fn default() -> Self {
        Self {
            calculator: d_true(),
            time: d_true(),
            websearch: d_true(),
            system: d_true(),
        }
    }
}

/// One configurable web search engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebSearchEngine {
    /// Stable id, also used to pick a default engine.
    pub id: String,
    /// Display name.
    pub name: String,
    /// URL template containing {query} exactly once.
    pub url: String,
    /// Optional keyword that selects this engine, e.g. "gh".
    #[serde(default)]
    pub keyword: Option<String>,
    /// Whether this engine is offered at all.
    #[serde(default = "d_true")]
    pub enabled: bool,
}

impl WebSearchEngine {
    /// The engines Runtoy ships with.
    pub fn defaults() -> Vec<Self> {
        vec![
            Self {
                id: "bing".to_string(),
                name: "Bing".to_string(),
                url: "https://www.bing.com/search?q={query}".to_string(),
                keyword: None,
                enabled: true,
            },
            Self {
                id: "google".to_string(),
                name: "Google".to_string(),
                url: "https://www.google.com/search?q={query}".to_string(),
                keyword: Some("g".to_string()),
                enabled: true,
            },
            Self {
                id: "github".to_string(),
                name: "GitHub".to_string(),
                url: "https://github.com/search?q={query}".to_string(),
                keyword: Some("gh".to_string()),
                enabled: true,
            },
        ]
    }

    /// Substitute a query into the URL template, percent-encoding as needed.
    ///
    /// Returns None when the template has no {query} placeholder, which is a
    /// configuration mistake rather than a runtime condition.
    pub fn build_url(&self, query: &str) -> Option<String> {
        if !self.url.contains("{query}") {
            return None;
        }
        Some(self.url.replace("{query}", &percent_encode(query)))
    }
}

/// Percent-encode everything that is not an unreserved URL character.
///
/// Hand rolled so this crate does not need the url crate (which would pull in
/// idna and unicode tables) just to build a search URL.
pub fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char)
            }
            _ => {
                out.push('%');
                out.push_str(&format!("{:02X}", byte));
            }
        }
    }
    out
}

/// A problem found while validating a config value.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ValidationError {
    /// The hotkey string is unusable.
    #[error("hotkey {0:?} is not valid")]
    Hotkey(String),

    /// max_results was zero or absurdly large.
    #[error("max_results must be between 1 and 100, got {0}")]
    MaxResults(usize),

    /// A search engine template is missing its {query} placeholder.
    #[error("web search engine {0:?} has no query placeholder in its url")]
    EngineTemplate(String),

    /// Two engines share an id.
    #[error("duplicate web search engine id {0:?}")]
    DuplicateEngine(String),

    /// An alias has empty text, which would match everything.
    #[error("alias with empty text is not allowed")]
    EmptyAlias,
}

impl RuntoyConfig {
    /// Check the values that could break the running app.
    ///
    /// Called after every load; a config that fails validation is rejected in
    /// favour of the previous good one rather than partially applied.
    ///
    /// The hotkey is only checked for emptiness here. Parsing it lives in
    /// runtoy-hotkey, which this crate deliberately does not depend on.
    pub fn validate(&self) -> Result<(), ValidationError> {
        if self.hotkey.trim().is_empty() {
            return Err(ValidationError::Hotkey(self.hotkey.clone()));
        }
        if self.max_results == 0 || self.max_results > 100 {
            return Err(ValidationError::MaxResults(self.max_results));
        }
        let mut seen = std::collections::HashSet::new();
        for engine in &self.web_search_engines {
            if !engine.url.contains("{query}") {
                return Err(ValidationError::EngineTemplate(engine.id.clone()));
            }
            if !seen.insert(engine.id.as_str()) {
                return Err(ValidationError::DuplicateEngine(engine.id.clone()));
            }
        }
        if self
            .aliases
            .entries()
            .iter()
            .any(|a| a.text.trim().is_empty())
        {
            return Err(ValidationError::EmptyAlias);
        }
        Ok(())
    }

    /// Look up an alias target for this input, returning the leftover query.
    pub fn resolve_alias<'a>(&'a self, input: &'a str) -> Option<crate::alias::AliasMatch<'a>> {
        self.aliases.match_input(input)
    }

    /// Look up the provider a single-character prefix routes to.
    pub fn provider_for_prefix(&self, prefix: char) -> Option<&str> {
        let key = prefix.to_string();
        self.prefixes.get(&key).map(|s| s.as_str())
    }

    /// True when a plugin id is enabled. Unknown plugins default to enabled so
    /// a freshly installed plugin works before the user opts in.
    pub fn extension_enabled(&self, id: &str) -> bool {
        self.extensions.get(id).copied().unwrap_or(true)
    }

    /// Set a plugin enable flag.
    pub fn set_extension(&mut self, id: impl Into<String>, enabled: bool) {
        self.extensions.insert(id.into(), enabled);
    }

    /// Replace the alias list, keeping the table sorted by length.
    pub fn set_aliases(&mut self, aliases: Vec<Alias>) {
        self.aliases = AliasTable::new(aliases);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_the_documented_ones() {
        let c = RuntoyConfig::default();
        assert_eq!(c.hotkey, "Alt+Space");
        assert_eq!(c.max_results, 8);
        assert_eq!(c.theme, "system");
        assert_eq!(c.panel.mode, PanelMode::FullPalette);
        assert_eq!(c.dock.position, DockPosition::Hidden);
        assert!(c.builtin.calculator && c.builtin.time && c.builtin.websearch && c.builtin.system);
        assert_eq!(c.web_search_engines.len(), 3);
        assert!(c.extensions.is_empty());
        assert!(!c.autostart);
    }

    #[test]
    fn defaults_round_trip_through_toml() {
        let original = RuntoyConfig::default();
        let text = toml::to_string_pretty(&original).expect("default config must serialise");
        let parsed: RuntoyConfig = toml::from_str(&text).expect("serialised config must parse");
        assert_eq!(original, parsed);
    }

    #[test]
    fn a_partial_config_file_keeps_real_defaults() {
        // Only one field set. This is the regression that struct-level
        // #[serde(default)] would get wrong: the hotkey would come back empty
        // and max_results would be 0, which then fails validation.
        let parsed: RuntoyConfig =
            toml::from_str("max_results = 12").expect("partial config parses");
        assert_eq!(parsed.max_results, 12);
        assert_eq!(parsed.hotkey, "Alt+Space");
        assert_eq!(parsed.theme, "system");
        assert_eq!(parsed.panel, PanelConfig::default());
        assert_eq!(parsed.dock, DockConfig::default());
        assert_eq!(parsed.aliases, AliasTable::defaults());
        assert_eq!(parsed.web_search_engines.len(), 3);
        assert!(
            parsed.validate().is_ok(),
            "a partial file must still validate"
        );
    }

    #[test]
    fn an_empty_config_file_is_all_defaults() {
        let parsed: RuntoyConfig = toml::from_str("").expect("empty config parses");
        assert_eq!(parsed, RuntoyConfig::default());
    }

    #[test]
    fn invalid_toml_does_not_panic() {
        for bad in ["this is not toml {{{", "max_results = ", "[unclosed"] {
            let result = toml::from_str::<RuntoyConfig>(bad);
            assert!(result.is_err(), "expected failure for {bad:?}");
        }
    }

    #[test]
    fn validation_rejects_bad_values() {
        let mut c = RuntoyConfig::default();
        assert!(c.validate().is_ok());

        c.max_results = 0;
        assert_eq!(c.validate(), Err(ValidationError::MaxResults(0)));
        c.max_results = 500;
        assert_eq!(c.validate(), Err(ValidationError::MaxResults(500)));
        c.max_results = 8;

        c.hotkey = "   ".to_string();
        assert!(matches!(c.validate(), Err(ValidationError::Hotkey(_))));
        c.hotkey = "Win+Alt+Space".to_string();

        c.web_search_engines.push(WebSearchEngine {
            id: "bing".to_string(),
            name: "dup".to_string(),
            url: "https://example.com?q={query}".to_string(),
            keyword: None,
            enabled: true,
        });
        assert!(matches!(
            c.validate(),
            Err(ValidationError::DuplicateEngine(_))
        ));
    }

    #[test]
    fn engine_urls_are_percent_encoded() {
        let engine = WebSearchEngine::defaults().remove(0);
        let url = engine
            .build_url("rust lang & tips")
            .expect("template has a query slot");
        assert_eq!(
            url,
            "https://www.bing.com/search?q=rust%20lang%20%26%20tips"
        );
        assert!(!url.contains(' '));
    }

    #[test]
    fn percent_encoding_keeps_unreserved_characters() {
        assert_eq!(percent_encode("aZ09-_.~"), "aZ09-_.~");
        assert_eq!(percent_encode("中文"), "%E4%B8%AD%E6%96%87");
        assert_eq!(percent_encode("+"), "%2B");
    }

    #[test]
    fn engine_without_placeholder_yields_none() {
        let engine = WebSearchEngine {
            id: "bad".to_string(),
            name: "Bad".to_string(),
            url: "https://example.com/search".to_string(),
            keyword: None,
            enabled: true,
        };
        assert_eq!(engine.build_url("x"), None);
    }

    #[test]
    fn extensions_default_to_enabled() {
        let mut c = RuntoyConfig::default();
        assert!(c.extension_enabled("anything"));
        c.set_extension("hello", false);
        assert!(!c.extension_enabled("hello"));
        assert!(c.extension_enabled("other"));
    }

    #[test]
    fn prefix_and_alias_lookups_work_together() {
        let c = RuntoyConfig::default();
        assert_eq!(c.provider_for_prefix('@'), Some("apps"));
        let m = c.resolve_alias("> calc 1+1").expect("alias fires");
        assert_eq!(m.alias.target, "shell");
        assert_eq!(m.rest, "calc 1+1");
    }

    #[test]
    fn panel_and_dock_are_independent() {
        let c = RuntoyConfig::default();
        assert_eq!(c.dock.position, DockPosition::Hidden);
        assert_eq!(c.panel.mode, PanelMode::FullPalette);
        let text = toml::to_string(&c).expect("serialises");
        assert!(text.contains("[panel]"), "panel must be its own table");
        assert!(text.contains("[dock]"), "dock must be its own table");
    }
}
