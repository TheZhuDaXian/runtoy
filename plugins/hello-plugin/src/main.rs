//! Reference Runtoy plugin.
//!
//! This is a complete, working sidecar plugin and doubles as the smoke test for
//! the protocol: if it loads, the transport, the handshake, search and execute
//! all work end to end.
//!
//! What it demonstrates, in the order the host exercises it:
//!
//! 1. answering the handshake with an id, a display name and a prefix;
//! 2. reading a setting sent through plugin.toml in the handshake;
//! 3. returning properly shaped items for a query;
//! 4. returning defaults for an empty query;
//! 5. performing an execute and logging to **stderr** only.
//!
//! Build and install:
//!
//! ```text
//! cargo build --release
//! mkdir %APPDATA%\Runtoy\plugins\hello-plugin
//! copy target\release\hello-plugin.exe %APPDATA%\Runtoy\plugins\hello-plugin\
//! copy plugin.toml %APPDATA%\Runtoy\plugins\hello-plugin\
//! ```
//!
//! Never write to stdout from a plugin: it is the protocol channel. Logs go to
//! stderr, which the host forwards into its own log.

use runtoy_plugin_sdk::{
    default_initialize_check, ActionJson, ErrorObject, ExecuteOutcome, IconJson, InitializeParams,
    ItemJson, PluginHandler, QueryJson,
};

/// How many variants this example offers per query.
const VARIANTS: &[(&str, &str)] = &[
    ("复制", "\u{e8c8}"),
    ("搜索", "\u{e721}"),
    ("大写", "\u{e8d2}"),
];

/// The plugin state, filled in from the handshake.
struct HelloPlugin {
    /// Greeting prefix, configurable through plugin.toml.
    greeting: String,
    /// True once the handshake was accepted.
    ready: bool,
}

impl HelloPlugin {
    /// A plugin with the built-in greeting.
    fn new() -> Self {
        Self {
            greeting: "你好".to_string(),
            ready: false,
        }
    }

    /// Build one item for a variant of the query text.
    fn variant(&self, index: usize, text: &str) -> ItemJson {
        let (label, glyph) = match VARIANTS.get(index) {
            Some(pair) => *pair,
            None => ("结果", "\u{e8bd}"),
        };
        let title = if text.is_empty() {
            format!("{}（空查询）", label)
        } else {
            format!("{} {}", label, text)
        };
        let action = match index {
            1 => ActionJson::OpenUrl(format!(
                "https://www.bing.com/search?q={}",
                percent_encode(text)
            )),
            2 => ActionJson::CopyText(text.to_uppercase()),
            _ => ActionJson::CopyText(text.to_string()),
        };
        ItemJson::new(format!("hello:{index}"), title, action)
            .with_subtitle(format!("{} · hello 插件示例", self.greeting))
            .with_icon(IconJson::Glyph(glyph.to_string()))
            .with_source("hello")
            .with_score(600 - (index as i32) * 50)
    }
}

impl PluginHandler for HelloPlugin {
    fn id(&self) -> &str {
        "hello"
    }

    fn name(&self) -> &str {
        "Hello Plugin"
    }

    fn version(&self) -> &str {
        env!("CARGO_PKG_VERSION")
    }

    fn description(&self) -> Option<String> {
        Some("Runtoy 插件协议参考实现".to_string())
    }

    fn prefixes(&self) -> Vec<String> {
        vec!["h".to_string()]
    }

    fn supports_defaults(&self) -> bool {
        true
    }

    fn initialize(&mut self, params: &InitializeParams) -> Result<(), ErrorObject> {
        // Always keep the protocol check; only add behaviour after it passes.
        default_initialize_check(params)?;
        if let Some(greeting) = params
            .settings
            .get("greeting")
            .and_then(|value| value.as_str())
        {
            self.greeting = greeting.to_string();
        }
        self.ready = true;
        eprintln!(
            "[hello] handshake from {} {} (protocol {})",
            params.host_name, params.host_version, params.protocol_version
        );
        Ok(())
    }

    fn search(&self, query: &QueryJson, limit: usize) -> Vec<ItemJson> {
        // The host never calls search before the handshake, but a plugin that
        // answers early would hand out half-initialised results.
        if !self.ready || limit == 0 {
            return Vec::new();
        }
        eprintln!(
            "[hello] search text={:?} tokens={:?} limit={}",
            query.text, query.tokens, limit
        );
        VARIANTS
            .iter()
            .enumerate()
            .take(limit)
            .map(|(index, _)| self.variant(index, &query.text))
            .collect()
    }

    fn defaults(&self, limit: usize) -> Vec<ItemJson> {
        let tips = [
            "输入 h 加上任意文字试试",
            "按回车执行选中的条目",
            "这个插件只写 stderr，不碰 stdout",
        ];
        tips.iter()
            .enumerate()
            .take(limit)
            .map(|(index, tip)| {
                ItemJson::new(format!("hello:tip:{index}"), *tip, ActionJson::None)
                    .with_subtitle("Hello Plugin 提示")
                    .with_icon(IconJson::Glyph("\u{e945}".to_string()))
                    .with_score(100)
            })
            .collect()
    }

    fn execute(&self, item: &ItemJson) -> ExecuteOutcome {
        // The example does not touch the world: it writes one stderr line, which
        // the host forwards into its own log. A real plugin would do the work
        // here and return an action of none, or return Ok and let the host
        // perform the item action.
        eprintln!(
            "[hello] execute id={} title={} action={:?}",
            item.id, item.title, item.action
        );
        ExecuteOutcome::Ok
    }

    fn shutdown(&mut self) {
        eprintln!("[hello] shutdown requested, bye");
        self.ready = false;
    }
}

/// Percent-encode the characters a query string cannot carry verbatim.
fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(*byte));
            }
            b' ' => out.push('+'),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

fn main() -> std::process::ExitCode {
    runtoy_plugin_sdk::run(HelloPlugin::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_returns_at_most_the_limit() {
        let plugin = HelloPlugin::new();
        let query = QueryJson {
            raw: "abc".to_string(),
            prefix: None,
            text: "abc".to_string(),
            tokens: vec!["abc".to_string()],
        };
        assert_eq!(plugin.search(&query, 1).len(), 1);
        assert_eq!(plugin.search(&query, 99).len(), VARIANTS.len());
        assert!(plugin.search(&query, 0).is_empty());
    }

    #[test]
    fn items_carry_the_plugin_id_prefix_and_a_positive_score() {
        let plugin = HelloPlugin::new();
        let query = QueryJson::default();
        for item in plugin.search(&query, 3) {
            assert!(item.id.starts_with("hello:"), "id was {}", item.id);
            assert!(item.score > 0);
            assert!(item.title.contains("（空查询）") || !item.title.is_empty());
        }
    }

    #[test]
    fn percent_encoding_escapes_spaces_and_non_ascii() {
        assert_eq!(percent_encode("a b"), "a+b");
        assert_eq!(percent_encode("你好"), "%E4%BD%A0%E5%A5%BD");
        assert_eq!(percent_encode("abc-._~"), "abc-._~");
    }

    #[test]
    fn defaults_are_bounded_by_the_limit() {
        let plugin = HelloPlugin::new();
        assert_eq!(plugin.defaults(2).len(), 2);
        assert!(plugin.defaults(0).is_empty());
    }
}
