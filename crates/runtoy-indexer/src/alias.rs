//! User-defined aliases: `"code"` should find `"Visual Studio Code"`.
//!
//! # Placeholder notice
//!
//! `runtoy-config` owns the real alias configuration (and its TOML schema). This
//! type is a **local stand-in** so the indexer can be built and tested before
//! that crate exists. It is intentionally shaped to match the configuration
//! model so the wiring is a straight conversion:
//!
//! ```text
//! AliasMap::insert(name, replacement)        // IsDirect = false
//! AliasMap::insert_direct(name, replacement) // IsDirect = true
//! ```
//!
//! Once `runtoy-config` lands, its `alias` table is converted into this type (or
//! this type is replaced outright) by the app shell; nothing else in the indexer
//! changes.
//!
//! # Direct vs. spaced aliases
//!
//! PowerToys' Command Palette distinguishes two behaviours, and this type models
//! both because they feel completely different when typing:
//!
//! * **Spaced** (`IsDirect = false`, e.g. the built-in `file` alias): the alias
//!   only triggers once the user types a separator after it. Typing `file`
//!   alone keeps searching literally; `file report` expands.
//! * **Direct** (`IsDirect = true`, e.g. `>`): the alias triggers the moment the
//!   token is complete, with no trailing space required.

use std::collections::HashMap;

/// One alias rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AliasEntry {
    /// The key the user types, without any separator. Stored lowercased.
    pub name: String,
    /// What it stands for, e.g. `"Visual Studio Code"`.
    pub replacement: String,
    /// `true`: trigger as soon as the token is complete (`IsDirect = true`).
    /// `false`: require a following separator (`IsDirect = false`).
    pub direct: bool,
}

/// A query rewritten by an alias match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AliasExpansion {
    /// The alias that matched, e.g. `"code"`.
    pub name: String,
    /// Its replacement, e.g. `"Visual Studio Code"`.
    pub replacement: String,
    /// The text typed after the alias, trimmed; may be empty for a direct alias.
    pub rest: String,
    /// Lowercased tokens to score: the replacement's tokens followed by the
    /// tokens of `rest`. Every one of them must match for an entry to qualify.
    pub tokens: Vec<String>,
}

/// Alias name to replacement, with the direct/spaced flag preserved.
///
/// Lookup is by lowercased name, so `"Code"` and `"code"` are the same alias.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AliasMap {
    entries: HashMap<String, AliasEntry>,
}

impl AliasMap {
    /// An empty map; nothing is expanded.
    pub fn new() -> AliasMap {
        AliasMap {
            entries: HashMap::new(),
        }
    }

    /// Register a spaced alias: it only triggers once something follows it.
    ///
    /// Passing an alias of `"code"` and `"Visual Studio Code"` makes `code vs`
    /// search for `Visual Studio Code vs`, while a bare `code` still searches
    /// normally.
    pub fn insert(&mut self, name: impl Into<String>, replacement: impl Into<String>) {
        self.insert_with_direct(name, replacement, false);
    }

    /// Register a direct alias: it triggers as soon as the token is complete.
    pub fn insert_direct(&mut self, name: impl Into<String>, replacement: impl Into<String>) {
        self.insert_with_direct(name, replacement, true);
    }

    /// Register an alias with an explicit `direct` flag.
    pub fn insert_with_direct(
        &mut self,
        name: impl Into<String>,
        replacement: impl Into<String>,
        direct: bool,
    ) {
        let name = name.into().trim().to_lowercase();
        let replacement = replacement.into().trim().to_string();
        // An alias that expands to nothing would erase the user's query.
        if name.is_empty() || replacement.is_empty() {
            return;
        }
        self.entries.insert(
            name.clone(),
            AliasEntry {
                name,
                replacement,
                direct,
            },
        );
    }

    /// Build a map from `(alias, replacement)` pairs, all spaced aliases.
    pub fn from_pairs<I, K, V>(pairs: I) -> AliasMap
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<String>,
        V: Into<String>,
    {
        let mut map = AliasMap::new();
        for (name, replacement) in pairs {
            map.insert(name, replacement);
        }
        map
    }

    /// Look up an alias by name, case-insensitively.
    pub fn get(&self, name: &str) -> Option<&AliasEntry> {
        self.entries.get(&name.trim().to_lowercase())
    }

    /// Iterate over the registered rules in unspecified order.
    pub fn iter(&self) -> impl Iterator<Item = &AliasEntry> {
        self.entries.values()
    }

    /// Number of registered aliases.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when no alias is registered.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Rewrite `text` when its leading token names an alias.
    ///
    /// Returns `None` when nothing matches, and also when a **spaced** alias
    /// matches but nothing follows it — that is the whole point of the flag.
    /// This is pure: no IO, no allocation beyond the returned strings, so it is
    /// safe to call on every keystroke.
    pub fn expand(&self, text: &str) -> Option<AliasExpansion> {
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        let (head, rest) = match text.split_once(char::is_whitespace) {
            Some((head, rest)) => (head, rest.trim()),
            None => (text, ""),
        };
        let entry = self.entries.get(&head.to_lowercase())?;
        // A spaced alias needs a following separator before it fires; until
        // then the user's literal text must keep being searched.
        if !entry.direct && rest.is_empty() {
            return None;
        }
        let mut tokens: Vec<String> = entry
            .replacement
            .split_whitespace()
            .map(|t| t.to_lowercase())
            .collect();
        tokens.extend(rest.split_whitespace().map(|t| t.to_lowercase()));
        Some(AliasExpansion {
            name: entry.name.clone(),
            replacement: entry.replacement.clone(),
            rest: rest.to_string(),
            tokens,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> AliasMap {
        let mut m = AliasMap::new();
        m.insert("code", "Visual Studio Code");
        m.insert_direct(">", "builtin");
        m
    }

    #[test]
    fn spaced_alias_does_not_fire_without_separator() {
        assert_eq!(sample().expand("code"), None);
    }

    #[test]
    fn spaced_alias_fires_with_trailing_text() {
        let e = sample().expand("code myfile").expect("alias should fire");
        assert_eq!(e.name, "code");
        assert_eq!(e.replacement, "Visual Studio Code");
        assert_eq!(e.rest, "myfile");
        assert_eq!(
            e.tokens,
            vec![
                "visual".to_string(),
                "studio".to_string(),
                "code".to_string(),
                "myfile".to_string()
            ]
        );
    }

    #[test]
    fn direct_alias_fires_immediately() {
        let e = sample().expand(">").expect("direct alias should fire");
        assert_eq!(e.name, ">");
        assert!(e.rest.is_empty());
        assert_eq!(e.tokens, vec!["builtin".to_string()]);
    }

    #[test]
    fn lookup_is_case_insensitive() {
        assert!(sample().expand("CODE x").is_some());
        assert_eq!(sample().get("CoDe").map(|e| e.name.as_str()), Some("code"));
    }

    #[test]
    fn unknown_alias_returns_none() {
        assert_eq!(sample().expand("nope x"), None);
        assert_eq!(sample().expand(""), None);
        assert_eq!(sample().expand("   "), None);
    }

    #[test]
    fn leading_and_trailing_whitespace_is_trimmed() {
        let e = sample()
            .expand("   code    my file   ")
            .expect("should fire");
        assert_eq!(e.rest, "my file");
        assert_eq!(e.tokens.last().map(String::as_str), Some("file"));
    }

    #[test]
    fn empty_aliases_are_rejected() {
        let mut m = AliasMap::new();
        m.insert("", "X");
        m.insert("x", "  ");
        assert!(m.is_empty());
    }

    #[test]
    fn later_insertion_overwrites() {
        let mut m = AliasMap::new();
        m.insert("code", "A");
        m.insert_direct("code", "B");
        let e = m.expand("code").expect("direct replacement should fire");
        assert_eq!(e.replacement, "B");
        assert!(m.get("code").map(|x| x.direct).unwrap_or(false));
    }

    #[test]
    fn from_pairs_registers_spaced_aliases() {
        let m = AliasMap::from_pairs([("py", "Python"), ("rs", "Rust")]);
        assert_eq!(m.len(), 2);
        assert_eq!(m.expand("py"), None);
        assert!(m.expand("py main").is_some());
    }

    #[test]
    fn iter_exposes_every_entry() {
        let names: Vec<char> = sample()
            .iter()
            .map(|e| e.name.chars().next().unwrap_or('?'))
            .collect();
        assert_eq!(names.len(), 2);
    }
}
