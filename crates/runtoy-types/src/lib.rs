//! Runtoy core contracts.
//!
//! This crate is the ONLY shared vocabulary between Runtoy subsystems. It is
//! deliberately dependency-free (std only) so that every other crate can depend
//! on it without pulling in a UI toolkit, an async runtime, or the Windows SDK.
//!
//! Owner: lead (architecture contract). Changes require a team-wide note.

use std::path::PathBuf;

/// Every search result the palette can show, whatever produced it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// Stable within its provider, e.g. "start-menu:notepad".
    pub id: String,
    /// Primary line in the result list.
    pub title: String,
    /// Secondary line, may be empty.
    pub subtitle: String,
    /// What is drawn to the left of the title.
    pub icon: Icon,
    /// Which provider produced it ("apps", "commands", "plugin:github", ...).
    pub source: String,
    /// Higher sorts first. Providers must produce a comparable-ish score.
    pub score: i32,
    /// What happens on Enter.
    pub action: Action,
}

/// How to draw the icon. An enum so providers never touch the UI crate.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Icon {
    /// A Segoe Fluent Icons / Segoe MDL2 Assets glyph, e.g. a single PUA char.
    Glyph(String),
    /// A file on disk (exe, .lnk, png, ico).
    File(PathBuf),
    /// Remote image.
    Url(String),
    /// Nothing; the UI draws a neutral placeholder.
    #[default]
    None,
}

/// What executing an item does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Shell-execute a path (exe, .lnk, document, folder).
    Open(PathBuf),
    /// Open a URL in the default browser.
    OpenUrl(String),
    /// Copy literal text to the clipboard.
    CopyText(String),
    /// Run a program with arguments, without a shell.
    Spawn { program: PathBuf, args: Vec<String> },
    /// Ask the app itself to act, e.g. "open settings page network".
    Internal(String),
    /// Do nothing (informational result).
    None,
}

/// A parsed user query.
///
/// "> calc 1+1" splits into prefix '>' and text "calc 1+1".
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Query {
    /// Exactly what the user typed.
    pub raw: String,
    /// Leading activation character such as '>' or '?', if present.
    pub prefix: Option<char>,
    /// The query with the activation prefix stripped and trimmed.
    pub text: String,
    /// Lowercased whitespace-split tokens of `text`.
    pub tokens: Vec<String>,
}

impl Query {
    /// Parse a raw input string into a Query.
    pub fn parse(raw: &str) -> Query {
        let raw = raw.to_string();
        let trimmed = raw.trim();
        let (prefix, text) = match trimmed.chars().next() {
            Some(c) if c == '>' || c == '?' || c == '@' => {
                (Some(c), trimmed[c.len_utf8()..].trim_start().to_string())
            }
            _ => (None, trimmed.to_string()),
        };
        let tokens = text
            .split_whitespace()
            .map(|t| t.to_lowercase())
            .collect::<Vec<String>>();
        Query {
            raw,
            prefix,
            text,
            tokens,
        }
    }

    /// True when the user typed nothing meaningful.
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }
}

/// Something that can produce items for a query.
///
/// Implementations must be cheap to call from the UI thread: keep an in-memory
/// snapshot and refresh it on a background thread rather than hitting disk here.
pub trait Provider: Send + Sync {
    /// Stable provider id, e.g. "apps" or "plugin:github".
    fn id(&self) -> &str;

    /// Human name shown in the UI when a provider is slow or errors.
    fn name(&self) -> &str;

    /// Activation prefixes this provider claims (e.g. '@' for apps).
    fn prefixes(&self) -> &[char] {
        &[]
    }

    /// Return at most `limit` items, best first.
    fn search(&self, query: &Query, limit: usize) -> Vec<Item>;

    /// Items shown when the query is empty.
    fn defaults(&self, _limit: usize) -> Vec<Item> {
        Vec::new()
    }

    /// Called when the user presses Enter on one of this provider's items.
    ///
    /// Default implementation does nothing; the app layer performs the
    /// Action itself when this returns Ok(()).
    fn execute(&self, _item: &Item) -> Result<(), String> {
        Ok(())
    }
}

/// Scoring helpers shared by every provider so results stay comparable.
pub mod score {
    /// Score a field against already-lowercased query tokens.
    ///
    /// Rewards, in order: exact, prefix, word-boundary, plain substring,
    /// acronym, in-order subsequence. Returns 0 when any token misses.
    pub fn field(haystack: &str, tokens: &[String]) -> i32 {
        if tokens.is_empty() {
            return 1;
        }
        let hay = haystack.to_lowercase();
        let mut total = 0i32;
        for token in tokens {
            let s = one(&hay, token);
            if s == 0 {
                return 0;
            }
            total = total.saturating_add(s);
        }
        total
    }

    fn one(hay: &str, needle: &str) -> i32 {
        if hay == needle {
            return 1000;
        }
        if hay.starts_with(needle) {
            return 700 + length_bonus(hay, needle);
        }
        if let Some(pos) = hay.find(needle) {
            let boundary = pos == 0 || !hay.as_bytes()[pos - 1].is_ascii_alphanumeric();
            if boundary {
                return 500 + length_bonus(hay, needle);
            }
            return 300 + length_bonus(hay, needle);
        }
        if acronym_matches(hay, needle) {
            return 200;
        }
        if is_subsequence(hay, needle) {
            return 100;
        }
        0
    }

    fn length_bonus(hay: &str, needle: &str) -> i32 {
        let h = hay.chars().count().max(1) as i32;
        let n = needle.chars().count().max(1) as i32;
        (n * 200 / h).min(200)
    }

    /// "vsc" matches "visual studio code".
    fn acronym_matches(hay: &str, needle: &str) -> bool {
        let mut words = hay
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty());
        let mut wanted = needle.chars();
        let mut cur = match wanted.next() {
            Some(c) => c,
            None => return false,
        };
        for word in &mut words {
            if let Some(w) = word.chars().next() {
                if w == cur {
                    match wanted.next() {
                        Some(c) => cur = c,
                        None => return true,
                    }
                }
            }
        }
        false
    }

    fn is_subsequence(hay: &str, needle: &str) -> bool {
        let mut h = hay.chars();
        needle.chars().all(|n| h.any(|c| c == n))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn t(s: &str) -> Vec<String> {
            s.split_whitespace().map(|x| x.to_lowercase()).collect()
        }

        #[test]
        fn exact_beats_prefix_beats_substring() {
            let toks = t("code");
            let exact = field("code", &toks);
            let prefix = field("code blocks", &toks);
            let sub = field("visual studio code", &toks);
            assert!(exact > prefix);
            assert!(prefix > sub);
            assert!(sub > 0);
        }

        #[test]
        fn acronym_and_subsequence_still_match() {
            assert!(field("visual studio code", &t("vsc")) > 0);
            assert!(field("notepad", &t("npd")) > 0);
        }

        #[test]
        fn no_match_is_zero() {
            assert_eq!(field("notepad", &t("zzz")), 0);
        }

        #[test]
        fn every_token_must_match() {
            assert_eq!(field("visual studio", &t("visual zzz")), 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_splits_prefix_and_tokens() {
        let q = Query::parse("  > Calc 1+1 ");
        assert_eq!(q.prefix, Some('>'));
        assert_eq!(q.text, "Calc 1+1");
        assert_eq!(q.tokens, vec!["calc".to_string(), "1+1".to_string()]);
    }

    #[test]
    fn query_without_prefix_keeps_text() {
        let q = Query::parse("google rust");
        assert_eq!(q.prefix, None);
        assert_eq!(q.text, "google rust");
        assert!(!q.is_empty());
    }

    #[test]
    fn empty_query_is_empty() {
        assert!(Query::parse("   ").is_empty());
    }
}
