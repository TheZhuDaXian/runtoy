//! The wire format between the WebView and the palette core.
//!
//! Everything in this module is plain data and pure functions: no Tauri types, no
//! window handles. The front end speaks exactly two messages — one in, one out —
//! and both are covered by unit tests, so a mistake in the protocol shows up
//! without launching a window.
//!
//! The renderer never inspects palette internals: it posts a [`BridgeMessage`] and
//! receives a [`BridgeResponse`] carrying the full next frame plus the effects to
//! apply. That is what keeps the front end disposable.

use serde::{Deserialize, Serialize};

use crate::event::AppEvent;
use crate::view::{PaletteEffect, Snapshot};

/// A message the WebView posts into Rust.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BridgeMessage {
    /// The query box text changed.
    QueryChanged {
        /// The full text, not a delta.
        text: String,
    },
    /// Up or Down was pressed; negative is up.
    MoveSelection {
        /// Rows to move.
        delta: i32,
    },
    /// A row was clicked.
    SelectIndex {
        /// Row index.
        index: usize,
    },
    /// Enter was pressed on the current selection.
    Execute,
    /// A row was clicked with "run" semantics.
    ExecuteIndex {
        /// Row index.
        index: usize,
    },
    /// Escape, or the window lost focus.
    Hide,
    /// The WebView finished loading and wants the first frame.
    Ready,
}

impl BridgeMessage {
    /// Translate into the palette's event vocabulary.
    ///
    /// Returns `None` for messages that request a frame without changing anything,
    /// such as [`BridgeMessage::Ready`], which the caller answers directly.
    pub fn to_event(&self) -> Option<AppEvent> {
        match self {
            BridgeMessage::QueryChanged { text } => Some(AppEvent::QueryChanged(text.clone())),
            BridgeMessage::MoveSelection { delta } => {
                // i32 -> isize is lossless on every Windows target Runtoy ships
                // (64-bit, and isize is 64-bit there); the fallback keeps this
                // correct even on a hypothetical 32-bit build without a cast.
                let delta = isize::try_from(*delta).unwrap_or_else(|_| {
                    if *delta < 0 {
                        isize::MIN
                    } else {
                        isize::MAX
                    }
                });
                Some(AppEvent::MoveSelection(delta))
            }
            BridgeMessage::SelectIndex { index } => Some(AppEvent::SelectIndex(*index)),
            BridgeMessage::Execute => Some(AppEvent::Execute),
            BridgeMessage::ExecuteIndex { index } => Some(AppEvent::ExecuteIndex(*index)),
            BridgeMessage::Hide => Some(AppEvent::Hide),
            BridgeMessage::Ready => None,
        }
    }
}

/// An effect, flattened for the front end.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EffectView {
    /// Redraw with the snapshot in the same response.
    Render,
    /// Show and focus the window.
    ShowWindow,
    /// Hide the window.
    HideWindow,
    /// Show a transient status line.
    Notify {
        /// The message to show.
        message: String,
    },
    /// Show an error; the palette stays open.
    Report {
        /// The error text.
        message: String,
    },
}

impl From<&PaletteEffect> for EffectView {
    fn from(effect: &PaletteEffect) -> Self {
        match effect {
            PaletteEffect::Render => EffectView::Render,
            PaletteEffect::ShowWindow => EffectView::ShowWindow,
            PaletteEffect::HideWindow => EffectView::HideWindow,
            PaletteEffect::Notify(message) => EffectView::Notify {
                message: message.clone(),
            },
            PaletteEffect::Report(message) => EffectView::Report {
                message: message.clone(),
            },
        }
    }
}

/// The frame handed back to the WebView.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BridgeResponse {
    /// The complete next frame.
    pub snapshot: Snapshot,
    /// Effects the renderer must apply in order.
    pub effects: Vec<EffectView>,
}

impl BridgeResponse {
    /// Pair a snapshot with its effects.
    pub fn new(snapshot: Snapshot, effects: &[PaletteEffect]) -> Self {
        Self {
            snapshot,
            effects: effects.iter().map(EffectView::from).collect(),
        }
    }

    /// Serialise for the WebView.
    pub fn to_json(&self) -> String {
        match serde_json::to_string(self) {
            Ok(json) => json,
            // A serialisation failure of plain data would mean a bug in this
            // crate, not a runtime condition; an empty frame is the safe answer
            // and the error is logged rather than swallowed.
            Err(error) => {
                tracing::error!(%error, "failed to serialise the palette frame");
                "{\"snapshot\":{\"query\":\"\",\"search_text\":\"\",\"group\":null,\"items\":[],\"selected\":null,\"loading\":false,\"notice\":null,\"truncated\":false},\"effects\":[]}".to_string()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::{IconView, ItemView};

    fn message(json: &str) -> BridgeMessage {
        serde_json::from_str(json).expect("test payload must parse")
    }

    #[test]
    fn query_changes_carry_the_full_text() {
        let parsed = message(r#"{"type":"query_changed","text":"记事本 note"}"#);
        assert_eq!(
            parsed,
            BridgeMessage::QueryChanged {
                text: "记事本 note".to_string()
            }
        );
        assert_eq!(
            parsed.to_event(),
            Some(AppEvent::QueryChanged("记事本 note".to_string()))
        );
    }

    #[test]
    fn selection_messages_map_to_their_events() {
        assert_eq!(
            message(r#"{"type":"move_selection","delta":-1}"#).to_event(),
            Some(AppEvent::MoveSelection(-1))
        );
        assert_eq!(
            message(r#"{"type":"select_index","index":3}"#).to_event(),
            Some(AppEvent::SelectIndex(3))
        );
        assert_eq!(
            message(r#"{"type":"execute"}"#).to_event(),
            Some(AppEvent::Execute)
        );
        assert_eq!(
            message(r#"{"type":"execute_index","index":2}"#).to_event(),
            Some(AppEvent::ExecuteIndex(2))
        );
        assert_eq!(
            message(r#"{"type":"hide"}"#).to_event(),
            Some(AppEvent::Hide)
        );
    }

    #[test]
    fn ready_requests_a_frame_without_changing_state() {
        assert_eq!(message(r#"{"type":"ready"}"#).to_event(), None);
    }

    #[test]
    fn an_unknown_message_type_is_rejected_rather_than_ignored() {
        let result = serde_json::from_str::<BridgeMessage>(r#"{"type":"nonsense"}"#);
        assert!(
            result.is_err(),
            "an unknown message must not silently do nothing"
        );
    }

    #[test]
    fn effects_flatten_into_tagged_values() {
        let view = EffectView::from(&PaletteEffect::Notify("Copied".to_string()));
        let json = serde_json::to_string(&view).expect("serialises");
        assert_eq!(json, r#"{"type":"notify","message":"Copied"}"#);

        let hide = serde_json::to_string(&EffectView::from(&PaletteEffect::HideWindow))
            .expect("serialises");
        assert_eq!(hide, r#"{"type":"hide_window"}"#);
    }

    #[test]
    fn a_response_round_trips_through_json() {
        let snapshot = Snapshot {
            query: "chr".to_string(),
            search_text: "chr".to_string(),
            group: None,
            items: vec![ItemView {
                id: "apps:chrome".to_string(),
                title: "Google Chrome".to_string(),
                subtitle: "浏览器".to_string(),
                source: "apps".to_string(),
                score: 700,
                icon: IconView::Glyph("\u{E774}".to_string()),
                selected: true,
                action_label: "Open".to_string(),
            }],
            selected: Some(0),
            loading: false,
            notice: None,
            truncated: false,
        };
        let response = BridgeResponse::new(snapshot.clone(), &[PaletteEffect::Render]);
        let json = response.to_json();

        let reparsed: serde_json::Value = serde_json::from_str(&json).expect("valid json");
        assert_eq!(reparsed["snapshot"]["query"], "chr");
        assert_eq!(reparsed["snapshot"]["items"][0]["title"], "Google Chrome");
        assert_eq!(reparsed["snapshot"]["items"][0]["selected"], true);
        assert_eq!(reparsed["effects"][0]["type"], "render");
    }

    #[test]
    fn unicode_survives_the_bridge() {
        let snapshot = Snapshot {
            query: "微信".to_string(),
            search_text: "微信".to_string(),
            group: Some(">".to_string()),
            items: Vec::new(),
            selected: None,
            loading: false,
            notice: Some("已复制 12 个字符".to_string()),
            truncated: false,
        };
        let json = BridgeResponse::new(snapshot, &[]).to_json();
        assert!(json.contains("微信"));
        assert!(json.contains("已复制"));
    }
}
