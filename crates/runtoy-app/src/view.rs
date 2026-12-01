//! The boundary the renderer sits behind.
//!
//! [`Snapshot`] is the complete description of one frame: the palette never
//! exposes its internal state to the renderer, and the renderer never reaches
//! back in. [`PaletteView`] is the trait a concrete front end implements.
//!
//! TODO(ui): the Tauri front end renders CSS from [`Snapshot`] serialised to JSON
//! (see the `window` module). If the IME spike forces a switch to a native
//! renderer, only the implementation of [`PaletteView`] changes; the snapshot
//! shape and everything upstream of it stay as they are.

use runtoy_types::{Action, Icon, Item};

use crate::registry::{Group, SearchOutcome};

/// An icon, flattened into something any renderer can draw.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum IconView {
    /// A font glyph, e.g. a Segoe Fluent Icons code point.
    Glyph(String),
    /// A file on disk.
    File(String),
    /// A remote image.
    Url(String),
    /// Nothing: draw a neutral placeholder.
    None,
}

impl From<&Icon> for IconView {
    fn from(icon: &Icon) -> Self {
        match icon {
            Icon::Glyph(glyph) => IconView::Glyph(glyph.clone()),
            Icon::File(path) => IconView::File(path.display().to_string()),
            Icon::Url(url) => IconView::Url(url.clone()),
            Icon::None => IconView::None,
        }
    }
}

/// One row of the result list.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ItemView {
    /// Stable item id.
    pub id: String,
    /// Primary line.
    pub title: String,
    /// Secondary line.
    pub subtitle: String,
    /// Provider that produced the row.
    pub source: String,
    /// Ranking score, exposed for debugging and for a "why did this match" panel.
    pub score: i32,
    /// What to draw on the left.
    pub icon: IconView,
    /// Whether this row is the current selection.
    pub selected: bool,
    /// A short description of what Enter will do, e.g. "Run" or "Copy".
    pub action_label: String,
}

impl ItemView {
    /// Flatten an item, marking it selected when it is.
    pub fn from_item(item: &Item, selected: bool) -> Self {
        Self {
            id: item.id.clone(),
            title: item.title.clone(),
            subtitle: item.subtitle.clone(),
            source: item.source.clone(),
            score: item.score,
            icon: IconView::from(&item.icon),
            selected,
            action_label: action_label(&item.action),
        }
    }
}

/// Everything needed to draw one frame.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Snapshot {
    /// Exactly what the user typed.
    pub query: String,
    /// The text actually searched for, with any alias removed.
    pub search_text: String,
    /// The alias in effect, e.g. ">" — the UI shows it as a chip.
    pub group: Option<String>,
    /// Rows to draw, best first.
    pub items: Vec<ItemView>,
    /// Index of the selected row.
    pub selected: Option<usize>,
    /// Whether a search is still running.
    pub loading: bool,
    /// A transient status line, e.g. "Copied 12 characters".
    pub notice: Option<String>,
    /// True when results were cut down to the configured limit.
    pub truncated: bool,
}

impl Snapshot {
    /// An empty frame.
    pub fn empty() -> Self {
        Self {
            query: String::new(),
            search_text: String::new(),
            group: None,
            items: Vec::new(),
            selected: None,
            loading: false,
            notice: None,
            truncated: false,
        }
    }

    /// True when there is nothing to show and the UI should draw the hint.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// What the palette asks its front end to do after handling an event.
///
/// Effects are returned rather than performed, so the palette stays free of
/// window handles and the Tauri layer decides how to carry each one out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteEffect {
    /// Redraw with the current snapshot.
    Render,
    /// Show and focus the palette window.
    ShowWindow,
    /// Hide the palette window without destroying it.
    HideWindow,
    /// Show a transient status message.
    Notify(String),
    /// Show an error message; the palette stays open.
    Report(String),
}

/// What a renderer must implement.
///
/// Deliberately one method: the palette pushes a snapshot, the renderer draws it.
pub trait PaletteView {
    /// Draw a frame. Called after every event that returned [`PaletteEffect::Render`].
    fn render(&self, snapshot: &Snapshot);
}

/// The verb shown next to a row, so the user knows what Enter will do.
pub fn action_label(action: &Action) -> String {
    match action {
        Action::Open(_) => "Open".to_string(),
        Action::OpenUrl(_) => "Open in browser".to_string(),
        Action::CopyText(_) => "Copy".to_string(),
        Action::Spawn { .. } => "Run".to_string(),
        Action::Internal(_) => "Run command".to_string(),
        Action::None => String::new(),
    }
}

/// The buckets results can come from, exposed so the UI can group rows.
pub fn group_label(group: Group) -> &'static str {
    match group {
        Group::Prefix => "Filtered",
        Group::Fallback => "Results",
    }
}

/// A compact diagnostic line for the palette footer, e.g. "3 providers, 12 ms".
pub fn describe_outcome(outcome: &SearchOutcome) -> String {
    let failed = outcome.failed_providers().len();
    let base = format!(
        "{} providers, {} ms",
        outcome.providers.len(),
        outcome.elapsed_ms
    );
    if failed == 0 {
        base
    } else {
        format!("{base}, {failed} failed")
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use runtoy_types::Icon;

    fn item(id: &str, action: Action) -> Item {
        Item {
            id: id.to_string(),
            title: format!("Title {id}"),
            subtitle: format!("Sub {id}"),
            icon: Icon::None,
            source: "test".to_string(),
            score: 10,
            action,
        }
    }

    #[test]
    fn every_action_has_a_label_the_user_can_read() {
        assert_eq!(action_label(&Action::Open("x".into())), "Open");
        assert_eq!(
            action_label(&Action::OpenUrl("https://x".to_string())),
            "Open in browser"
        );
        assert_eq!(action_label(&Action::CopyText("x".to_string())), "Copy");
        assert_eq!(
            action_label(&Action::Spawn {
                program: "x".into(),
                args: Vec::new()
            }),
            "Run"
        );
        assert_eq!(
            action_label(&Action::Internal("k".to_string())),
            "Run command"
        );
        assert_eq!(action_label(&Action::None), "");
    }

    #[test]
    fn icons_flatten_without_losing_their_kind() {
        assert_eq!(IconView::from(&Icon::None), IconView::None);
        assert_eq!(
            IconView::from(&Icon::Glyph("\u{E774}".to_string())),
            IconView::Glyph("\u{E774}".to_string())
        );
        assert!(matches!(
            IconView::from(&Icon::Url("https://x/y.png".to_string())),
            IconView::Url(_)
        ));
        assert!(matches!(
            IconView::from(&Icon::File("C:\\a.ico".into())),
            IconView::File(_)
        ));
    }

    #[test]
    fn only_the_selected_row_is_marked() {
        let a = ItemView::from_item(&item("a", Action::None), true);
        let b = ItemView::from_item(&item("b", Action::None), false);
        assert!(a.selected);
        assert!(!b.selected);
        assert_eq!(a.id, "a");
        assert_eq!(b.title, "Title b");
    }

    #[test]
    fn an_empty_snapshot_draws_nothing() {
        let snapshot = Snapshot::empty();
        assert!(snapshot.is_empty());
        assert_eq!(snapshot.selected, None);
        assert_eq!(snapshot.group, None);
        assert!(!snapshot.loading);
        assert!(!snapshot.truncated);
    }

    #[test]
    fn the_status_line_counts_providers_and_failures() {
        use crate::registry::{Group, ProviderReport, SearchOutcome};

        let mut outcome = SearchOutcome {
            providers: vec![ProviderReport {
                provider_id: "apps".to_string(),
                provider_name: "Apps".to_string(),
                group: Group::Fallback,
                item_count: 0,
                elapsed_ms: 3,
                error: None,
            }],
            elapsed_ms: 12,
            ..SearchOutcome::default()
        };
        assert_eq!(describe_outcome(&outcome), "1 providers, 12 ms");

        outcome.providers.push(ProviderReport {
            provider_id: "broken".to_string(),
            provider_name: "Broken".to_string(),
            group: Group::Fallback,
            item_count: 0,
            elapsed_ms: 0,
            error: Some("boom".to_string()),
        });
        assert_eq!(describe_outcome(&outcome), "2 providers, 12 ms, 1 failed");
    }

    #[test]
    fn groups_have_distinct_labels() {
        assert_eq!(group_label(Group::Prefix), "Filtered");
        assert_eq!(group_label(Group::Fallback), "Results");
        assert_ne!(group_label(Group::Prefix), group_label(Group::Fallback));
    }
}
