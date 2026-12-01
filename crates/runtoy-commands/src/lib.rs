//! Runtoy built-in commands.
//!
//! Four independent capabilities, each usable on its own:
//!
//! * [`calculator`] - a hand-written expression evaluator, no `eval` crate.
//! * [`time_date`] - clock, Unix timestamps, ISO 8601.
//! * [`web_search`] - keyword-prefixed searches against configurable engines.
//! * [`system`] - lock, task manager, and the dangerous ones kept behind
//!   `Action::Internal` so the shell can confirm first.
//!
//! # Wiring
//!
//! [`builtin_providers`] returns one boxed `Provider` per capability. The app
//! shell registers all of them and lets the scoring layer sort the union, so a
//! single query such as `now` can surface both the time result and a matching
//! system command.
//!
//! The calculator deliberately does **not** implement `Provider`: it depends on
//! [`calculator::looks_like_expression`], which is a guard the shell applies
//! *before* asking any provider, so that typing `chrome` is never mistaken for
//! an expression.

#![deny(clippy::undocumented_unsafe_blocks)]

pub mod calculator;
pub mod system;
pub mod time_date;
pub mod web_search;

use runtoy_types::{Action, Icon, Item, Provider, Query};

pub use calculator::{CalcError, format_result};
pub use system::{SystemCommand, SystemProvider};
pub use time_date::TimeProvider;
pub use web_search::{WebSearchEngine, WebSearchProvider, percent_encode};

/// The activation character that forces calculator mode.
///
/// This is an **alias token**, not a `Query::prefix`: `Query::parse` only
/// strips `>`, `?` and `@`. The `=` is matched by `runtoy-config`'s default
/// alias table (`Alias::new("=", true, "calculator")`) and therefore arrives
/// here already stripped, in `Query::text`.
pub const CALCULATOR_ALIAS: char = '=';

/// Provider that answers arithmetic.
///
/// Kept separate from the other built-ins because the shell consults
/// [`calculator::looks_like_expression`] as a gate before running it.
pub struct CalculatorProvider;

impl CalculatorProvider {
    /// Build the provider.
    pub fn new() -> Self {
        Self
    }

    fn result_item(&self, expression: &str) -> Option<Item> {
        match calculator::evaluate(expression) {
            Ok(value) => {
                let text = calculator::format_result(value);
                Some(Item {
                    id: format!("calc:{}", expression.trim()),
                    title: text.clone(),
                    subtitle: format!("{} = {}", expression.trim(), text),
                    icon: Icon::Glyph("\u{E8EF}".to_string()),
                    source: self.id().to_string(),
                    score: 1000,
                    action: Action::CopyText(text),
                })
            }
            Err(_) => None,
        }
    }
}

impl Default for CalculatorProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl Provider for CalculatorProvider {
    fn id(&self) -> &str {
        "calculator"
    }

    fn name(&self) -> &str {
        "Calculator"
    }


    fn search(&self, query: &Query, limit: usize) -> Vec<Item> {
        if limit == 0 {
            return Vec::new();
        }
        // Only answer when the input really is arithmetic. A bare word must
        // fall through to the other providers.
        if !calculator::looks_like_expression(&query.text) {
            return Vec::new();
        }
        self.result_item(&query.text).into_iter().collect()
    }

    fn defaults(&self, _limit: usize) -> Vec<Item> {
        Vec::new()
    }
}

/// Build every built-in provider, ready to be registered with the shell.
///
/// Order matters only for tie-breaks in the shell's stable sort; the score
/// field is what decides the visible order.
pub fn builtin_providers() -> Vec<Box<dyn Provider>> {
    vec![
        Box::new(CalculatorProvider::new()),
        Box::new(TimeProvider::new()),
        Box::new(WebSearchProvider::with_defaults()),
        Box::new(SystemProvider::new()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_builtin_providers_have_distinct_ids() {
        let providers = builtin_providers();
        let mut ids: Vec<&str> = providers.iter().map(|p| p.id()).collect();
        let before = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), before, "provider ids must be unique");
    }

    #[test]
    fn calculator_does_not_claim_a_query_prefix() {
        // `=` is handled by the config alias table, not by Query::prefix.
        // Claiming it here would be dead code, because Query::parse never
        // produces Some('=').
        let p = CalculatorProvider::new();
        assert!(p.prefixes().is_empty());
    }

    #[test]
    fn calculator_answers_arithmetic() {
        let p = CalculatorProvider::new();
        let items = p.search(&Query::parse("2+2"), 8);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "4");
        assert!(matches!(items[0].action, Action::CopyText(ref s) if s == "4"));
    }

    #[test]
    fn calculator_ignores_plain_words() {
        let p = CalculatorProvider::new();
        assert!(p.search(&Query::parse("chrome"), 8).is_empty());
        assert!(p.search(&Query::parse("visual studio code"), 8).is_empty());
    }

    #[test]
    fn calculator_returns_nothing_for_invalid_arithmetic() {
        let p = CalculatorProvider::new();
        // Looks like an expression, but does not evaluate.
        assert!(p.search(&Query::parse("1/0"), 8).is_empty());
    }

    #[test]
    fn calculator_defaults_are_empty() {
        let p = CalculatorProvider::new();
        assert!(p.defaults(8).is_empty());
    }

    #[test]
    fn every_provider_reports_a_name() {
        for p in builtin_providers() {
            assert!(!p.name().is_empty(), "provider {} has no name", p.id());
        }
    }
}
