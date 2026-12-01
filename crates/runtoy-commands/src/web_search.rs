//! Config-driven web search commands.
//!
//! A query that starts with a known keyword is turned into a `web:` URL that the
//! shell layer opens with `Action::OpenUrl`. Percent-encoding is implemented here
//! rather than pulled in as a dependency, because the only requirement is
//! UTF-8 correctness and a hand-written encoder is easier to audit than a crate.

use runtoy_types::{Action, Icon, Item, Provider, Query};

/// One search engine the palette offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebSearchEngine {
    /// Stable identifier used in configuration.
    pub id: String,
    /// Name shown in the result list.
    pub name: String,
    /// URL template containing `{query}`.
    pub url_template: String,
    /// Keyword that activates this engine without a space, e.g. `g`.
    pub keyword: String,
}

impl WebSearchEngine {
    /// Build the final URL for `query`.
    ///
    /// Returns `None` when the template has no `{query}` placeholder, which is
    /// a configuration mistake rather than a runtime failure.
    pub fn build_url(&self, query: &str) -> Option<String> {
        if !self.url_template.contains("{query}") {
            return None;
        }
        Some(self.url_template.replace("{query}", &percent_encode(query)))
    }
}

/// Percent-encode `input` as UTF-8 for use in a URL query component.
///
/// Unreserved characters (`A-Z a-z 0-9 - _ . ~`) are kept verbatim; a space
/// becomes `%20`. Everything else, including every non-ASCII byte, is escaped.
pub fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        let b = *byte;
        let keep = b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~');
        if keep {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(hex_digit(b >> 4));
            out.push(hex_digit(b & 0x0F));
        }
    }
    out
}

fn hex_digit(v: u8) -> char {
    match v {
        0..=9 => (b'0' + v) as char,
        10..=15 => (b'A' + (v - 10)) as char,
        _ => '0',
    }
}

/// The engines Runtoy ships with.
pub fn default_engines() -> Vec<WebSearchEngine> {
    vec![
        WebSearchEngine {
            id: "bing".to_string(),
            name: "Search with Bing".to_string(),
            url_template: "https://www.bing.com/search?q={query}".to_string(),
            keyword: "b".to_string(),
        },
        WebSearchEngine {
            id: "google".to_string(),
            name: "Search with Google".to_string(),
            url_template: "https://www.google.com/search?q={query}".to_string(),
            keyword: "g".to_string(),
        },
        WebSearchEngine {
            id: "github".to_string(),
            name: "Search GitHub".to_string(),
            url_template: "https://github.com/search?q={query}".to_string(),
            keyword: "gh".to_string(),
        },
        WebSearchEngine {
            id: "stackoverflow".to_string(),
            name: "Search Stack Overflow".to_string(),
            url_template: "https://stackoverflow.com/search?q={query}".to_string(),
            keyword: "so".to_string(),
        },
        WebSearchEngine {
            id: "baidu".to_string(),
            name: "百度搜索".to_string(),
            url_template: "https://www.baidu.com/s?wd={query}".to_string(),
            keyword: "bd".to_string(),
        },
    ]
}

/// Provider that turns `keyword rest` into a search result.
pub struct WebSearchProvider {
    engines: Vec<WebSearchEngine>,
}

impl WebSearchProvider {
    /// Build a provider from an explicit engine list.
    pub fn new(engines: Vec<WebSearchEngine>) -> Self {
        Self { engines }
    }

    /// Build a provider with the built-in engines.
    pub fn with_defaults() -> Self {
        Self::new(default_engines())
    }

    /// The engines this provider knows about.
    pub fn engines(&self) -> &[WebSearchEngine] {
        &self.engines
    }

    /// Split `input` into (engine, query) when it starts with a keyword.
    fn split_keyword<'a>(&'a self, input: &str) -> Option<(&'a WebSearchEngine, String)> {
        let trimmed = input.trim();
        let (head, rest) = match trimmed.split_once(char::is_whitespace) {
            Some((h, r)) => (h, r.trim()),
            None => return None,
        };
        if rest.is_empty() {
            return None;
        }
        let engine = self
            .engines
            .iter()
            .find(|e| e.keyword.eq_ignore_ascii_case(head))?;
        Some((engine, rest.to_string()))
    }
}

impl Provider for WebSearchProvider {
    fn id(&self) -> &str {
        "websearch"
    }

    fn name(&self) -> &str {
        "Web Search"
    }

    fn search(&self, query: &Query, limit: usize) -> Vec<Item> {
        if limit == 0 {
            return Vec::new();
        }
        let mut items = Vec::new();

        if let Some((engine, rest)) = self.split_keyword(&query.text) {
            if let Some(url) = engine.build_url(&rest) {
                items.push(Item {
                    id: format!("websearch:{}:{}", engine.id, rest),
                    title: format!("{}: {}", engine.name, rest),
                    subtitle: url.clone(),
                    icon: Icon::Glyph("\u{E774}".to_string()),
                    source: self.id().to_string(),
                    score: 900,
                    action: Action::OpenUrl(url),
                });
            }
            return items;
        }

        // No keyword: offer each engine as a discoverable command.
        for engine in &self.engines {
            if items.len() >= limit {
                break;
            }
            let s = runtoy_types::score::field(&engine.name, &query.tokens);
            let by_keyword = runtoy_types::score::field(&engine.keyword, &query.tokens);
            let score = s.max(by_keyword);
            if score > 0 {
                items.push(Item {
                    id: format!("websearch:engine:{}", engine.id),
                    title: engine.name.clone(),
                    subtitle: format!("type \"{} <query>\" to search", engine.keyword),
                    icon: Icon::Glyph("\u{E774}".to_string()),
                    source: self.id().to_string(),
                    score,
                    action: Action::CopyText(engine.keyword.clone()),
                });
            }
        }
        items
    }

    fn defaults(&self, limit: usize) -> Vec<Item> {
        self.engines
            .iter()
            .take(limit)
            .map(|engine| Item {
                id: format!("websearch:engine:{}", engine.id),
                title: engine.name.clone(),
                subtitle: format!("keyword: {}", engine.keyword),
                icon: Icon::Glyph("\u{E774}".to_string()),
                source: self.id().to_string(),
                score: 1,
                action: Action::CopyText(engine.keyword.clone()),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_encode_keeps_unreserved() {
        assert_eq!(percent_encode("abcXYZ019-_.~"), "abcXYZ019-_.~");
    }

    #[test]
    fn percent_encode_encodes_space_as_percent20() {
        assert_eq!(percent_encode("hello world"), "hello%20world");
    }

    #[test]
    fn percent_encode_encodes_chinese_as_utf8_bytes() {
        // 中 = U+4E2D = E4 B8 AD
        assert_eq!(percent_encode("中"), "%E4%B8%AD");
    }

    #[test]
    fn percent_encode_mixed_chinese_query() {
        assert_eq!(
            percent_encode("天气 预报"),
            "%E5%A4%A9%E6%B0%94%20%E9%A2%84%E6%8A%A5"
        );
    }

    #[test]
    fn build_url_substitutes_query() {
        let e = WebSearchEngine {
            id: "t".into(),
            name: "T".into(),
            url_template: "https://x/?q={query}".into(),
            keyword: "t".into(),
        };
        assert_eq!(e.build_url("a b").as_deref(), Some("https://x/?q=a%20b"));
    }

    #[test]
    fn build_url_without_placeholder_returns_none() {
        let e = WebSearchEngine {
            id: "t".into(),
            name: "T".into(),
            url_template: "https://x/".into(),
            keyword: "t".into(),
        };
        assert_eq!(e.build_url("a"), None);
    }

    #[test]
    fn baidu_search_of_chinese_produces_encoded_url() {
        let p = WebSearchProvider::with_defaults();
        let q = Query::parse("bd 天气");
        let items = p.search(&q, 8);
        assert_eq!(items.len(), 1);
        match &items[0].action {
            Action::OpenUrl(u) => {
                assert!(u.contains("baidu.com"), "{u}");
                assert!(u.contains("%E5%A4%A9%E6%B0%94"), "{u}");
            }
            other => panic!("expected OpenUrl, got {other:?}"),
        }
    }

    #[test]
    fn keyword_without_query_is_not_a_search() {
        let p = WebSearchProvider::with_defaults();
        let q = Query::parse("bd");
        let items = p.search(&q, 8);
        assert!(items
            .iter()
            .all(|i| !matches!(i.action, Action::OpenUrl(_))));
    }

    #[test]
    fn defaults_list_every_engine() {
        let p = WebSearchProvider::with_defaults();
        assert_eq!(p.defaults(8).len(), default_engines().len());
    }

    #[test]
    fn unknown_keyword_falls_back_to_engine_matching() {
        let p = WebSearchProvider::with_defaults();
        let q = Query::parse("zzz");
        let items = p.search(&q, 8);
        assert!(items.is_empty());
    }
}
