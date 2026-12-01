//! The bridge from a sidecar plugin to runtoy_types::Provider.
//!
//! One PluginProvider per plugin, so the palette can rank, filter and report on
//! plugins exactly like it does for the built-in providers. The conversion
//! between the wire types (runtoy_plugin_sdk) and the host contract
//! (runtoy_types) lives here and nowhere else; the mapping is field for field
//! with docs/02-plugin-protocol.md section 12.
//!
//! The Provider trait is synchronous and may be called from the UI thread, so
//! every call is bounded by the plugin timeouts and every failure degrades to
//! "no items" rather than an error the UI would have to render.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use runtoy_plugin_sdk::{ActionJson, ExecuteResult, IconJson, ItemJson, QueryJson};
use runtoy_types::score;
use runtoy_types::{Action, Icon, Item, Provider, Query};

use crate::process::PluginProcess;

/// Conversion between the wire representation and the host contract.
pub mod convert {
    use super::*;

    /// Convert a host query into its wire form.
    pub fn query_to_wire(query: &Query) -> QueryJson {
        QueryJson {
            raw: query.raw.clone(),
            prefix: query.prefix,
            text: query.text.clone(),
            tokens: query.tokens.clone(),
        }
    }

    /// Convert a wire item into a host item.
    ///
    /// The source is rewritten to plugin:<id> so the palette can tell plugin
    /// results apart even when the plugin filled the field in itself.
    pub fn item_to_host(item: &ItemJson, plugin_id: &str) -> Item {
        Item {
            id: item.id.clone(),
            title: item.title.clone(),
            subtitle: item.subtitle.clone(),
            icon: icon_to_host(&item.icon),
            source: format!("plugin:{plugin_id}"),
            score: item.score,
            action: action_to_host(&item.action),
        }
    }

    /// Convert a host item back into its wire form, used for execute.
    pub fn item_from_host(item: &Item) -> ItemJson {
        ItemJson {
            id: item.id.clone(),
            title: item.title.clone(),
            subtitle: item.subtitle.clone(),
            icon: icon_from_host(&item.icon),
            source: item.source.clone(),
            score: item.score,
            action: action_from_host(&item.action),
        }
    }

    /// Wire icon to host icon.
    pub fn icon_to_host(icon: &IconJson) -> Icon {
        match icon {
            IconJson::Glyph(glyph) => Icon::Glyph(glyph.clone()),
            IconJson::File(path) => Icon::File(PathBuf::from(path)),
            IconJson::Url(url) => Icon::Url(url.clone()),
            IconJson::None => Icon::None,
        }
    }

    /// Host icon to wire icon.
    pub fn icon_from_host(icon: &Icon) -> IconJson {
        match icon {
            Icon::Glyph(glyph) => IconJson::Glyph(glyph.clone()),
            Icon::File(path) => IconJson::File(path.to_string_lossy().into_owned()),
            Icon::Url(url) => IconJson::Url(url.clone()),
            Icon::None => IconJson::None,
        }
    }

    /// Wire action to host action.
    pub fn action_to_host(action: &ActionJson) -> Action {
        match action {
            ActionJson::Open(path) => Action::Open(PathBuf::from(path)),
            ActionJson::OpenUrl(url) => Action::OpenUrl(url.clone()),
            ActionJson::CopyText(text) => Action::CopyText(text.clone()),
            ActionJson::Spawn(spawn) => Action::Spawn {
                program: PathBuf::from(&spawn.program),
                args: spawn.args.clone(),
            },
            ActionJson::Internal(internal) => Action::Internal(internal.clone()),
            ActionJson::None => Action::None,
        }
    }

    /// Host action to wire action.
    pub fn action_from_host(action: &Action) -> ActionJson {
        match action {
            Action::Open(path) => ActionJson::Open(path.to_string_lossy().into_owned()),
            Action::OpenUrl(url) => ActionJson::OpenUrl(url.clone()),
            Action::CopyText(text) => ActionJson::CopyText(text.clone()),
            Action::Spawn { program, args } => ActionJson::Spawn(runtoy_plugin_sdk::SpawnJson {
                program: program.to_string_lossy().into_owned(),
                args: args.clone(),
            }),
            Action::Internal(internal) => ActionJson::Internal(internal.clone()),
            Action::None => ActionJson::None,
        }
    }
}

/// One plugin exposed as a palette provider.
pub struct PluginProvider {
    id: String,
    name: String,
    description: String,
    prefixes: Vec<char>,
    /// Shared with every clone of this provider so the manager can keep its own
    /// handle for health reporting and shutdown while the palette owns another.
    process: Arc<PluginProcess>,
    /// Cleared once the plugin told us it cannot answer defaults calls, so we
    /// stop paying a round trip for an answer we know is "no".
    supports_defaults: Arc<AtomicBool>,
}

impl Clone for PluginProvider {
    /// Cloning a provider shares the same plugin process; it never starts a
    /// second child.
    fn clone(&self) -> Self {
        Self {
            id: self.id.clone(),
            name: self.name.clone(),
            description: self.description.clone(),
            prefixes: self.prefixes.clone(),
            process: Arc::clone(&self.process),
            supports_defaults: Arc::clone(&self.supports_defaults),
        }
    }
}

impl PluginProvider {
    /// Wrap a started plugin process.
    ///
    /// The process must already have answered the handshake; the name, id and
    /// prefixes come from that handshake, with the manifest as a fallback.
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        prefixes: Vec<char>,
        process: PluginProcess,
    ) -> Self {
        let supports_defaults = process
            .handshake()
            .map(|handshake| handshake.capabilities.defaults)
            .unwrap_or(false);
        let description = process
            .handshake()
            .and_then(|handshake| handshake.description)
            .unwrap_or_default();
        Self {
            id: id.into(),
            name: name.into(),
            description,
            prefixes,
            process: Arc::new(process),
            supports_defaults: Arc::new(AtomicBool::new(supports_defaults)),
        }
    }

    /// Health snapshot of the underlying process, for the settings UI.
    pub fn health(&self) -> crate::process::Health {
        self.process.health()
    }

    /// The process, for callers that need the raw channel.
    pub fn process(&self) -> &PluginProcess {
        &self.process
    }

    /// The manifest description, if the plugin supplied one.
    pub fn description(&self) -> &str {
        &self.description
    }

    /// True while this plugin still answers defaults calls.
    pub fn supports_defaults(&self) -> bool {
        self.supports_defaults.load(Ordering::SeqCst)
    }

    /// Run the plugin search and map the results into host items.
    ///
    /// A failing plugin yields an empty list; the reason is logged once per
    /// call at warn level so a broken plugin is visible without breaking the
    /// palette.
    fn run_search(&self, query: &Query, limit: usize) -> Vec<Item> {
        let wire = convert::query_to_wire(query);
        match self.process.search(&wire, limit) {
            Ok(items) => items
                .iter()
                .take(limit)
                .map(|item| convert::item_to_host(item, &self.id))
                .collect(),
            Err(error) => {
                tracing::warn!(plugin = %self.id, %error, "plugin search failed");
                Vec::new()
            }
        }
    }
}

impl Provider for PluginProvider {
    fn id(&self) -> &str {
        &self.id
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn prefixes(&self) -> &[char] {
        &self.prefixes
    }

    fn search(&self, query: &Query, limit: usize) -> Vec<Item> {
        if limit == 0 {
            return Vec::new();
        }
        if query.is_empty() {
            // An empty query is answered from defaults, never from search.
            return self.defaults(limit);
        }
        self.run_search(query, limit)
    }

    fn defaults(&self, limit: usize) -> Vec<Item> {
        if limit == 0 || !self.supports_defaults() {
            return Vec::new();
        }
        match self.process.defaults(limit) {
            Ok(items) => items
                .iter()
                .take(limit)
                .map(|item| convert::item_to_host(item, &self.id))
                .collect(),
            Err(error) => {
                if matches!(error, crate::error::PluginError::UnsupportedMethod { .. }) {
                    self.mark_defaults_unsupported();
                }
                tracing::debug!(plugin = %self.id, %error, "plugin defaults failed");
                Vec::new()
            }
        }
    }

    fn execute(&self, item: &Item) -> Result<(), String> {
        let wire = convert::item_from_host(item);
        match self.process.execute(&wire) {
            Ok(ExecuteResult { ok: true, .. }) => Ok(()),
            Ok(ExecuteResult { ok: false, message }) => {
                Err(message.unwrap_or_else(|| format!("插件 {} 报告执行失败", self.name)))
            }
            Err(error) => {
                tracing::warn!(plugin = %self.id, %error, "plugin execute failed");
                Err(error.to_string())
            }
        }
    }
}

impl PluginProvider {
    /// Remember that this plugin does not serve defaults, so we stop asking.
    fn mark_defaults_unsupported(&self) {
        if self.supports_defaults.swap(false, Ordering::SeqCst) {
            tracing::info!(plugin = %self.id, "plugin does not implement defaults");
        }
    }
}

impl std::fmt::Debug for PluginProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginProvider")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("prefixes", &self.prefixes)
            .field("supports_defaults", &self.supports_defaults())
            .finish()
    }
}

/// Score helper shared with the built-in providers.
///
/// Exposed so a plugin that returns an unscored list can still be ranked by the
/// palette using the same weights as everything else.
pub fn score_item(title: &str, subtitle: &str, tokens: &[String]) -> i32 {
    let title_score = score::field(title, tokens);
    if title_score > 0 {
        return title_score;
    }
    // Subtitles are discounted hard, mirroring how the palette ranks other
    // providers: a subtitle hit must never outrank a title hit.
    let subtitle_score = score::field(subtitle, tokens);
    if subtitle_score > 0 {
        return (subtitle_score - 4) / 2;
    }
    0
}

#[cfg(test)]
mod tests {
    use super::convert::*;
    use super::*;
    use runtoy_plugin_sdk::SpawnJson;

    #[test]
    fn item_conversion_round_trips_every_field() {
        let wire = ItemJson {
            id: "hello:0".to_string(),
            title: "你好".to_string(),
            subtitle: "副标题".to_string(),
            icon: IconJson::Glyph("\u{e8bd}".to_string()),
            source: "whatever".to_string(),
            score: 900,
            action: ActionJson::CopyText("hello".to_string()),
        };
        let host = item_to_host(&wire, "hello");
        assert_eq!(host.id, "hello:0");
        assert_eq!(host.title, "你好");
        assert_eq!(host.subtitle, "副标题");
        assert_eq!(host.icon, Icon::Glyph("\u{e8bd}".to_string()));
        assert_eq!(host.source, "plugin:hello");
        assert_eq!(host.score, 900);
        assert_eq!(host.action, Action::CopyText("hello".to_string()));

        let back = item_from_host(&host);
        assert_eq!(back.id, wire.id);
        assert_eq!(back.title, wire.title);
        assert_eq!(back.icon, wire.icon);
        assert_eq!(back.action, wire.action);
    }

    #[test]
    fn source_is_always_rewritten_to_the_plugin_id() {
        let wire = ItemJson::new("a", "b", ActionJson::None).with_source("spoofed");
        let host = item_to_host(&wire, "real");
        assert_eq!(host.source, "plugin:real");
    }

    #[test]
    fn every_icon_variant_survives_a_round_trip() {
        let cases = [
            Icon::Glyph("\u{e700}".to_string()),
            Icon::File(PathBuf::from("C:\\Windows\\notepad.exe")),
            Icon::Url("https://example.com/a.png".to_string()),
            Icon::None,
        ];
        for icon in cases {
            let wire = icon_from_host(&icon);
            assert_eq!(icon_to_host(&wire), icon);
        }
    }

    #[test]
    fn every_action_variant_survives_a_round_trip() {
        let cases = [
            Action::Open(PathBuf::from("C:\\a b\\c.lnk")),
            Action::OpenUrl("https://example.com".to_string()),
            Action::CopyText("多行\n文本".to_string()),
            Action::Spawn {
                program: PathBuf::from("cmd.exe"),
                args: vec!["/c".to_string(), "dir".to_string()],
            },
            Action::Internal("settings:network".to_string()),
            Action::None,
        ];
        for action in cases {
            let wire = action_from_host(&action);
            assert_eq!(action_to_host(&wire), action);
        }
    }

    #[test]
    fn spawn_keeps_program_and_args_separate() {
        let wire = ActionJson::Spawn(SpawnJson {
            program: "cmd.exe".to_string(),
            args: vec!["/c".to_string()],
        });
        match action_to_host(&wire) {
            Action::Spawn { program, args } => {
                assert_eq!(program, PathBuf::from("cmd.exe"));
                assert_eq!(args, vec!["/c".to_string()]);
            }
            _ => panic!("expected a spawn action"),
        }
    }

    #[test]
    fn query_conversion_keeps_the_parsed_fields() {
        let query = Query::parse("> calc 1+1");
        let wire = query_to_wire(&query);
        assert_eq!(wire.raw, "> calc 1+1");
        assert_eq!(wire.prefix, Some('>'));
        assert_eq!(wire.text, "calc 1+1");
        assert_eq!(wire.tokens, vec!["calc".to_string(), "1+1".to_string()]);
    }

    #[test]
    fn title_hits_outrank_subtitle_hits() {
        let tokens = vec!["code".to_string()];
        let by_title = score_item("code", "", &tokens);
        let by_subtitle = score_item("something else", "code", &tokens);
        assert!(by_title > 0);
        assert!(by_subtitle >= 0);
        assert!(by_title > by_subtitle);
    }

    #[test]
    fn an_empty_token_list_scores_everything_equally() {
        assert_eq!(score_item("anything", "", &[]), 1);
    }
}
