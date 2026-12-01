//! Time and date commands.
//!
//! Everything here copies text to the clipboard, so the module is safe to
//! trigger from a search result without any confirmation.

use chrono::{DateTime, Local, TimeZone, Utc};
use runtoy_types::{Action, Icon, Item, Provider, Query};

/// One time-related answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimeResult {
    /// Short label, e.g. "Local time".
    pub title: String,
    /// The value that gets copied.
    pub value: String,
}

fn glyph() -> Icon {
    Icon::Glyph("\u{E823}".to_string())
}

/// Interpret `input` as a time/date request.
///
/// Recognised shapes:
/// * `now`, `time`, `date`, `clock`
/// * `unix`, `ts`, `timestamp` -- current Unix time
/// * a bare integer -- a Unix timestamp to convert back
pub fn interpret(input: &str) -> Vec<TimeResult> {
    let trimmed = input.trim().to_lowercase();
    if trimmed.is_empty() {
        return Vec::new();
    }

    let now_utc: DateTime<Utc> = Utc::now();
    let now_local: DateTime<Local> = now_utc.with_timezone(&Local);

    if matches!(trimmed.as_str(), "now" | "time" | "clock") {
        return vec![
            TimeResult {
                title: "Local time".to_string(),
                value: now_local.format("%Y-%m-%d %H:%M:%S %:z").to_string(),
            },
            TimeResult {
                title: "UTC time".to_string(),
                value: now_utc.format("%Y-%m-%d %H:%M:%S UTC").to_string(),
            },
            TimeResult {
                title: "Unix timestamp".to_string(),
                value: now_utc.timestamp().to_string(),
            },
        ];
    }

    if matches!(trimmed.as_str(), "date" | "today") {
        return vec![
            TimeResult {
                title: "Today".to_string(),
                value: now_local.format("%Y-%m-%d").to_string(),
            },
            TimeResult {
                title: "Day of week".to_string(),
                value: now_local.format("%A").to_string(),
            },
            TimeResult {
                title: "ISO 8601".to_string(),
                value: now_local.format("%Y-%m-%dT%H:%M:%S%:z").to_string(),
            },
        ];
    }

    if matches!(trimmed.as_str(), "unix" | "ts" | "timestamp") {
        return vec![
            TimeResult {
                title: "Unix seconds".to_string(),
                value: now_utc.timestamp().to_string(),
            },
            TimeResult {
                title: "Unix milliseconds".to_string(),
                value: now_utc.timestamp_millis().to_string(),
            },
        ];
    }

    if let Ok(raw) = trimmed.parse::<i64>() {
        // Heuristic: 13+ digits is milliseconds, otherwise seconds.
        let (secs, millis_based) = if trimmed.trim_start_matches('-').len() >= 13 {
            (raw / 1000, true)
        } else {
            (raw, false)
        };
        if let Some(dt) = Utc.timestamp_opt(secs, 0).single() {
            let local = dt.with_timezone(&Local);
            return vec![
                TimeResult {
                    title: if millis_based {
                        "From Unix milliseconds".to_string()
                    } else {
                        "From Unix seconds".to_string()
                    },
                    value: local.format("%Y-%m-%d %H:%M:%S %:z").to_string(),
                },
                TimeResult {
                    title: "UTC".to_string(),
                    value: dt.format("%Y-%m-%d %H:%M:%S UTC").to_string(),
                },
            ];
        }
    }

    Vec::new()
}

/// Provider exposing the time commands.
pub struct TimeProvider;

impl TimeProvider {
    /// Build the provider.
    pub fn new() -> Self {
        Self
    }

    fn results_to_items(&self, results: Vec<TimeResult>) -> Vec<Item> {
        results
            .into_iter()
            .map(|r| Item {
                id: format!("time:{}", r.title),
                title: r.title,
                subtitle: r.value.clone(),
                icon: glyph(),
                source: self.id().to_string(),
                score: 800,
                action: Action::CopyText(r.value),
            })
            .collect()
    }
}

impl Default for TimeProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl Provider for TimeProvider {
    fn id(&self) -> &str {
        "time"
    }

    fn name(&self) -> &str {
        "Time & Date"
    }

    fn search(&self, query: &Query, limit: usize) -> Vec<Item> {
        let mut items = self.results_to_items(interpret(&query.text));
        items.truncate(limit);
        items
    }

    fn defaults(&self, limit: usize) -> Vec<Item> {
        let mut items = self.results_to_items(interpret("now"));
        items.truncate(limit);
        items
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn now_returns_three_results() {
        assert_eq!(interpret("now").len(), 3);
    }

    #[test]
    fn time_and_clock_are_aliases_of_now() {
        assert_eq!(interpret("time").len(), 3);
        assert_eq!(interpret("clock").len(), 3);
    }

    #[test]
    fn unix_returns_seconds_and_millis() {
        let r = interpret("unix");
        assert_eq!(r.len(), 2);
        assert!(r[0].title.contains("seconds"));
        assert!(r[1].title.contains("milliseconds"));
    }

    #[test]
    fn a_unix_timestamp_converts_back() {
        // 1700000000 = 2023-11-14T22:13:20Z
        let r = interpret("1700000000");
        assert_eq!(r.len(), 2);
        assert!(r[1].value.contains("2023-11-14"), "{}", r[1].value);
    }

    #[test]
    fn a_millisecond_timestamp_is_detected() {
        let r = interpret("1700000000000");
        assert_eq!(r.len(), 2);
        assert!(r[0].title.contains("milliseconds"));
    }

    #[test]
    fn nonsense_returns_nothing() {
        assert!(interpret("zzzz").is_empty());
        assert!(interpret("").is_empty());
    }

    #[test]
    fn provider_search_returns_copy_actions() {
        let p = TimeProvider::new();
        let items = p.search(&Query::parse("now"), 8);
        assert_eq!(items.len(), 3);
        for i in &items {
            assert!(matches!(i.action, Action::CopyText(_)));
        }
    }

    #[test]
    fn provider_defaults_are_non_empty() {
        let p = TimeProvider::new();
        assert!(!p.defaults(8).is_empty());
    }
}
