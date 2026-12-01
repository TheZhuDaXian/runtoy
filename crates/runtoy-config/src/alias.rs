//! Activation aliases.
//!
//! PowerToys Command Palette distinguishes two behaviours, and Runtoy keeps the
//! distinction because it changes what the user has to type:
//!
//! * a direct alias fires the moment its text is complete: ">" switches to the
//!   shell provider immediately;
//! * an indirect alias needs a following space: "file " only activates once the
//!   user has typed the space.
//!
//! The default table mirrors PowerToys. Note that a single "?" is NOT an alias
//! in Command Palette; the web-search alias is "??". Single-character prefixes
//! are a separate, simpler mechanism kept in RuntoyConfig::prefixes.

use serde::{Deserialize, Serialize};

/// One activation alias.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Alias {
    /// The literal prefix the user types, e.g. ">" or "file".
    pub text: String,
    /// When true the provider activates as soon as the text matches exactly;
    /// when false a trailing space is required.
    pub is_direct: bool,
    /// Which provider or internal command this alias routes to.
    pub target: String,
}

impl Alias {
    /// Build an alias.
    pub fn new(text: impl Into<String>, is_direct: bool, target: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            is_direct,
            target: target.into(),
        }
    }

    /// If the input activates this alias, return the remaining query text.
    ///
    /// A direct alias fires as soon as its text is complete, so ">" matches
    /// ">", ">calc 1+1" and "> calc 1+1" alike. An indirect alias only fires
    /// once whitespace follows, which is what makes "file report.txt" activate
    /// while a bare "file" (still being typed) does not.
    pub fn strip<'a>(&self, input: &'a str) -> Option<&'a str> {
        let rest = input.strip_prefix(self.text.as_str())?;
        // A direct alias fires as soon as the text matches; an indirect one also
        // needs whitespace after it so that "file" alone is still being typed
        // while "file report.txt" activates.
        let fires = self.is_direct
            || rest.chars().next().is_some_and(|c| c.is_whitespace());
        if fires {
            Some(rest.trim_start())
        } else {
            None
        }
    }
}

/// The alias table, ordered so the longest alias wins.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AliasTable {
    entries: Vec<Alias>,
}

/// What matched an input string: which alias, and the query left over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AliasMatch<'a> {
    /// The alias that fired.
    pub alias: &'a Alias,
    /// The text after the alias, already trimmed.
    pub rest: &'a str,
}

impl AliasTable {
    /// Build a table and sort it longest-first so "??" wins over "?".
    pub fn new(mut entries: Vec<Alias>) -> Self {
        entries.sort_by(|a, b| b.text.len().cmp(&a.text.len()));
        Self { entries }
    }

    /// The PowerToys-compatible default alias set.
    ///
    /// The texts come from Command Palette; the targets are Runtoy provider ids
    /// and any of them can be overridden in config.toml.
    pub fn defaults() -> Self {
        Self::new(vec![
            Alias::new(">", true, "shell"),
            Alias::new("=", true, "calculator"),
            Alias::new("$", true, "system"),
            Alias::new(":", true, "websearch"),
            Alias::new("<", true, "apps"),
            Alias::new("??", true, "websearch"),
            Alias::new(")", true, "apps"),
            Alias::new("file", false, "files"),
        ])
    }

    /// All entries, longest alias first.
    pub fn entries(&self) -> &[Alias] {
        &self.entries
    }

    /// Find the first alias that activates for this input.
    pub fn match_input<'a>(&'a self, input: &'a str) -> Option<AliasMatch<'a>> {
        for alias in &self.entries {
            if let Some(rest) = alias.strip(input) {
                return Some(AliasMatch { alias, rest });
            }
        }
        None
    }

    /// True when the table has no entries.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_alias_fires_immediately() {
        let t = AliasTable::defaults();
        let m = t
            .match_input(">calc 1+1")
            .expect("direct alias should fire");
        assert_eq!(m.alias.target, "shell");
        assert_eq!(m.rest, "calc 1+1");
    }

    #[test]
    fn direct_alias_matches_alone() {
        let t = AliasTable::defaults();
        assert_eq!(t.match_input(">").map(|m| m.rest), Some(""));
    }

    #[test]
    fn direct_alias_fires_with_or_without_a_space() {
        let t = AliasTable::defaults();
        // Both spellings must work: Command Palette users type both.
        assert_eq!(t.match_input(">x").map(|m| m.rest), Some("x"));
        assert_eq!(t.match_input("> x").map(|m| m.rest), Some("x"));
        assert_eq!(t.match_input(">  calc").map(|m| m.rest), Some("calc"));
    }

    #[test]
    fn indirect_alias_requires_a_space() {
        let t = AliasTable::defaults();
        assert!(
            t.match_input("file").is_none(),
            "no space yet, must not fire"
        );
        assert!(t.match_input("filex").is_none(), "still typing the word");
        let m = t
            .match_input("file report.txt")
            .expect("should fire after space");
        assert_eq!(m.alias.target, "files");
        assert_eq!(m.rest, "report.txt");
    }

    #[test]
    fn a_single_question_mark_is_not_an_alias() {
        // PowerToys uses "??" for web search. "?rust" must not match any alias
        // (it is a plain search), while "?? rust" must.
        let t = AliasTable::defaults();
        assert!(t.match_input("?rust").is_none());
        let m = t
            .match_input("?? rust")
            .expect("double question mark fires");
        assert_eq!(m.alias.text, "??");
        assert_eq!(m.rest, "rust");
        assert_eq!(t.match_input("??rust").map(|m| m.rest), Some("rust"));
    }

    #[test]
    fn longest_alias_wins() {
        let t = AliasTable::new(vec![
            Alias::new("?", true, "short"),
            Alias::new("??", true, "long"),
        ]);
        let m = t.match_input("?? x").expect("matches");
        assert_eq!(m.alias.target, "long");
    }

    #[test]
    fn no_match_returns_none() {
        let t = AliasTable::defaults();
        assert!(t.match_input("notepad").is_none());
        assert!(t.match_input("").is_none());
    }

    #[test]
    fn default_alias_set_matches_powertoys() {
        // The table must outlive the &str borrows taken from its entries.
        let table = AliasTable::defaults();
        let texts: Vec<&str> = table.entries().iter().map(|a| a.text.as_str()).collect();
        for expected in [">", "=", "$", ":", "<", "??", ")", "file"] {
            assert!(texts.contains(&expected), "missing alias {expected}");
        }
        assert!(!texts.contains(&"?"), "a bare ? must not be an alias");
        // "file" must be the indirect one.
        let file = table
            .entries()
            .iter()
            .find(|a| a.text == "file")
            .cloned()
            .expect("file alias present");
        assert!(!file.is_direct, "file must need a trailing space");
    }
}
