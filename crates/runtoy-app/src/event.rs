//! The only vocabulary a UI layer needs to talk to the palette.
//!
//! The rule this crate is built around: **the UI sends events and renders
//! snapshots; it contains no search or execution logic.** A renderer's whole job
//! is to translate a key press into an [`AppEvent`] and a [`crate::view::Snapshot`]
//! into pixels. Swapping Tauri for anything else therefore touches no behaviour.

/// Something the user did, in toolkit-neutral form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppEvent {
    /// The query box text changed. Carries the full text, not a delta.
    QueryChanged(String),
    /// The user pressed Up/Down: negative is up, positive is down.
    MoveSelection(isize),
    /// The user clicked a row.
    SelectIndex(usize),
    /// Enter on the current selection.
    Execute,
    /// Enter on a specific row, e.g. a click acting as a run.
    ExecuteIndex(usize),
    /// The palette was summoned.
    Show,
    /// The palette was dismissed, e.g. Escape or focus loss.
    Hide,
    /// Rebuild the result list for the current query, e.g. after providers
    /// refreshed their index.
    Refresh,
}

impl AppEvent {
    /// True when the event changes what the user sees.
    pub fn is_navigation(&self) -> bool {
        matches!(
            self,
            AppEvent::MoveSelection(_) | AppEvent::SelectIndex(_)
        )
    }

    /// A short name for logs and tests.
    pub fn kind(&self) -> &'static str {
        match self {
            AppEvent::QueryChanged(_) => "QueryChanged",
            AppEvent::MoveSelection(_) => "MoveSelection",
            AppEvent::SelectIndex(_) => "SelectIndex",
            AppEvent::Execute => "Execute",
            AppEvent::ExecuteIndex(_) => "ExecuteIndex",
            AppEvent::Show => "Show",
            AppEvent::Hide => "Hide",
            AppEvent::Refresh => "Refresh",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_events_are_classified() {
        assert!(AppEvent::MoveSelection(1).is_navigation());
        assert!(AppEvent::SelectIndex(0).is_navigation());
        assert!(!AppEvent::Execute.is_navigation());
        assert!(!AppEvent::QueryChanged("x".to_string()).is_navigation());
    }

    #[test]
    fn every_event_has_a_kind_name() {
        let events = [
            AppEvent::QueryChanged("q".to_string()),
            AppEvent::MoveSelection(-1),
            AppEvent::SelectIndex(2),
            AppEvent::Execute,
            AppEvent::ExecuteIndex(1),
            AppEvent::Show,
            AppEvent::Hide,
            AppEvent::Refresh,
        ];
        for event in events {
            assert!(!event.kind().is_empty());
        }
    }
}
