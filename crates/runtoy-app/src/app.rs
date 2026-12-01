//! The controller that ties everything together.
//!
//! [`Palette`] owns the registry, the executor, the state machine and the current
//! configuration. A front end calls [`Palette::handle`] with an [`AppEvent`] and
//! receives [`PaletteEffect`]s describing what to do; it never talks to a provider
//! or an action directly.
//!
//! # Why effects instead of direct calls
//!
//! Showing a window, hiding it and telling the user something are all things only
//! the front end can do. Returning them as data keeps this module free of window
//! handles, which is what lets the whole file be unit-tested and lets the Tauri
//! layer be replaced if the IME spike demands it.
//!
//! # Time-to-first-result
//!
//! Searching is synchronous here because stage-one providers answer from memory.
//! The asynchronous path is already available and unchanged underneath: call
//! [`crate::registry::ProviderRegistry::plan`] once, run each
//! [`crate::registry::QueryPlan`] on a worker, and feed every
//! [`crate::registry::ProviderResponse`] into
//! [`crate::registry::ProviderRegistry::merge`] as it arrives, passing the result
//! to [`AppState::apply_results`] with the generation captured at query time.

use runtoy_config::RuntoyConfig;

use crate::action::ActionExecutor;
use crate::event::AppEvent;
use crate::registry::{ProviderRegistry, SearchOutcome};
use crate::state::AppState;
use crate::view::{describe_outcome, ItemView, PaletteEffect, Snapshot};

/// The assembled palette.
pub struct Palette {
    registry: ProviderRegistry,
    executor: ActionExecutor,
    state: AppState,
    config: RuntoyConfig,
    notice: Option<String>,
    last_search: SearchOutcome,
}

impl Palette {
    /// Build a palette from its parts.
    pub fn new(registry: ProviderRegistry, executor: ActionExecutor, config: RuntoyConfig) -> Self {
        Self {
            registry,
            executor,
            state: AppState::new(),
            config,
            notice: None,
            last_search: SearchOutcome::default(),
        }
    }

    /// The current state, for a renderer that prefers polling over snapshots.
    pub fn state(&self) -> &AppState {
        &self.state
    }

    /// The providers, for diagnostics and for the settings screen.
    pub fn registry(&self) -> &ProviderRegistry {
        &self.registry
    }

    /// The executor, so built-in commands can register handlers at startup.
    pub fn executor_mut(&mut self) -> &mut ActionExecutor {
        &mut self.executor
    }

    /// The active configuration.
    pub fn config(&self) -> &RuntoyConfig {
        &self.config
    }

    /// Put a message on the status line, e.g. a startup warning.
    ///
    /// Used for problems the user must see but that must not stop the palette,
    /// such as an unreadable config file.
    pub fn set_notice(&mut self, notice: Option<String>) {
        self.notice = notice;
    }

    /// Replace the configuration, e.g. after a hot reload.
    ///
    /// Re-runs the search so a changed limit or alias table takes effect without
    /// the user having to type again.
    pub fn set_config(&mut self, config: RuntoyConfig) -> Vec<PaletteEffect> {
        self.config = config;
        if self.state.query_text().is_empty() {
            return Vec::new();
        }
        self.run_search()
    }

    /// Flatten the current state into something a renderer can serialise.
    pub fn snapshot(&self) -> Snapshot {
        let selected = self.state.selected_index();
        let items = self
            .state
            .visible_results()
            .iter()
            .enumerate()
            .map(|(index, item)| ItemView::from_item(item, Some(index) == selected))
            .collect();

        Snapshot {
            query: self.state.query_text().to_string(),
            search_text: self.state.search_text().to_string(),
            group: self.state.active_group().map(|token| token.to_string()),
            items,
            selected,
            loading: self.state.is_loading(),
            notice: self.notice.clone(),
            truncated: self.last_search.truncated,
        }
    }

    /// Handle one user action, returning what the front end should do next.
    pub fn handle(&mut self, event: AppEvent) -> Vec<PaletteEffect> {
        tracing::trace!(event = event.kind(), "palette event");
        match event {
            AppEvent::QueryChanged(text) => {
                self.notice = None;
                if !self.state.set_query(text) {
                    // The text did not change; nothing to redraw.
                    return Vec::new();
                }
                self.run_search()
            }
            AppEvent::MoveSelection(delta) => {
                self.state.move_selection(delta);
                vec![PaletteEffect::Render]
            }
            AppEvent::SelectIndex(index) => {
                self.state.select(index);
                vec![PaletteEffect::Render]
            }
            AppEvent::Execute => self.execute_selected(),
            AppEvent::ExecuteIndex(index) => {
                self.state.select(index);
                self.execute_selected()
            }
            AppEvent::Show => {
                // Every summon starts from a clean box, which is what the original
                // does and what makes the "defaults" list the first thing seen.
                self.state.reset();
                self.notice = None;
                let mut effects = self.run_search();
                effects.push(PaletteEffect::ShowWindow);
                effects
            }
            AppEvent::Hide => {
                self.state.reset();
                self.notice = None;
                vec![PaletteEffect::HideWindow]
            }
            AppEvent::Refresh => self.run_search(),
        }
    }

    /// Search synchronously for the current query and store the result.
    fn run_search(&mut self) -> Vec<PaletteEffect> {
        let generation = self.state.begin_search();
        let query = self.state.query_text().to_string();
        let outcome = self.registry.search(&query, &self.config);
        tracing::debug!(
            query = %query,
            items = outcome.items.len(),
            elapsed_ms = outcome.elapsed_ms,
            "search finished"
        );
        self.state.apply_results(generation, outcome.clone());
        self.last_search = outcome;
        vec![PaletteEffect::Render]
    }

    /// Run the action of the selected item.
    fn execute_selected(&mut self) -> Vec<PaletteEffect> {
        let Some(item) = self.state.selected_item().cloned() else {
            return vec![PaletteEffect::Notify("Nothing selected".to_string())];
        };

        match self.executor.execute_item(&self.registry, &item) {
            Ok(outcome) => {
                let notice = outcome.describe();
                tracing::info!(item = %item.id, action = %notice, "action executed");
                self.notice = if notice.is_empty() {
                    None
                } else {
                    Some(notice.clone())
                };
                let mut effects = Vec::new();
                if !notice.is_empty() {
                    effects.push(PaletteEffect::Notify(notice));
                }
                // A successful run dismisses the palette, like every launcher.
                effects.push(PaletteEffect::HideWindow);
                effects
            }
            Err(error) => {
                // Failures keep the palette open so the user can see the reason
                // and try something else, rather than being left guessing.
                tracing::warn!(item = %item.id, error = %error, "action failed");
                self.notice = Some(error.to_string());
                vec![
                    PaletteEffect::Render,
                    PaletteEffect::Report(error.to_string()),
                ]
            }
        }
    }

    /// A one-line diagnostic for the palette footer.
    pub fn status_line(&self) -> String {
        describe_outcome(&self.last_search)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use runtoy_types::{Action, Icon, Item, Provider, Query};

    use super::*;
    use crate::action::ActionOutcome;

    struct FakeProvider {
        id: String,
        items: Vec<Item>,
        defaults: Vec<Item>,
        queries: Mutex<Vec<String>>,
    }

    impl FakeProvider {
        fn new(id: &str, items: Vec<Item>) -> Self {
            Self {
                id: id.to_string(),
                items,
                defaults: Vec::new(),
                queries: Mutex::new(Vec::new()),
            }
        }

        fn with_defaults(mut self, items: Vec<Item>) -> Self {
            self.defaults = items;
            self
        }

        fn queries(&self) -> Vec<String> {
            self.queries
                .lock()
                .map(|guard| guard.clone())
                .unwrap_or_default()
        }
    }

    impl Provider for FakeProvider {
        fn id(&self) -> &str {
            &self.id
        }
        fn name(&self) -> &str {
            &self.id
        }
        fn search(&self, query: &Query, limit: usize) -> Vec<Item> {
            if let Ok(mut queries) = self.queries.lock() {
                queries.push(query.text.clone());
            }
            self.items.iter().take(limit).cloned().collect()
        }
        fn defaults(&self, limit: usize) -> Vec<Item> {
            self.defaults.iter().take(limit).cloned().collect()
        }
    }

    fn item(id: &str, score: i32, action: Action) -> Item {
        Item {
            id: id.to_string(),
            title: id.to_string(),
            subtitle: String::new(),
            icon: Icon::None,
            source: "fake".to_string(),
            score,
            action,
        }
    }

    fn palette_with(registry: ProviderRegistry) -> Palette {
        Palette::new(registry, ActionExecutor::new(), RuntoyConfig::default())
    }

    #[test]
    fn typing_a_query_searches_and_renders() {
        let mut registry = ProviderRegistry::new();
        registry.register(Box::new(FakeProvider::new(
            "fake",
            vec![item("chrome", 10, Action::None)],
        )));
        let mut palette = palette_with(registry);

        let effects = palette.handle(AppEvent::QueryChanged("chr".to_string()));

        assert!(effects.contains(&PaletteEffect::Render));
        let snapshot = palette.snapshot();
        assert_eq!(snapshot.query, "chr");
        assert_eq!(snapshot.items.len(), 1);
        assert_eq!(snapshot.selected, Some(0));
        assert!(snapshot.items[0].selected);
        assert!(!snapshot.loading);
    }

    #[test]
    fn typing_the_same_text_twice_does_not_search_again() {
        let mut registry = ProviderRegistry::new();
        registry.register(Box::new(FakeProvider::new(
            "fake",
            vec![item("a", 1, Action::None)],
        )));
        let mut palette = palette_with(registry);

        assert!(!palette
            .handle(AppEvent::QueryChanged("x".to_string()))
            .is_empty());
        assert!(palette
            .handle(AppEvent::QueryChanged("x".to_string()))
            .is_empty());
    }

    #[test]
    fn show_resets_the_query_and_lists_defaults() {
        let mut registry = ProviderRegistry::new();
        registry.register(Box::new(
            FakeProvider::new("fake", vec![item("search-hit", 99, Action::None)])
                .with_defaults(vec![item("default", 1, Action::None)]),
        ));
        let mut palette = palette_with(registry);

        palette.handle(AppEvent::QueryChanged("leftover".to_string()));
        let effects = palette.handle(AppEvent::Show);

        assert!(effects.contains(&PaletteEffect::ShowWindow));
        assert!(effects.contains(&PaletteEffect::Render));
        let snapshot = palette.snapshot();
        assert_eq!(snapshot.query, "", "a summon starts from an empty box");
        assert_eq!(snapshot.items.len(), 1);
        assert_eq!(snapshot.items[0].id, "default");
    }

    #[test]
    fn hide_resets_and_asks_the_window_to_close() {
        let mut registry = ProviderRegistry::new();
        registry.register(Box::new(FakeProvider::new(
            "fake",
            vec![item("a", 1, Action::None)],
        )));
        let mut palette = palette_with(registry);

        palette.handle(AppEvent::QueryChanged("x".to_string()));
        let effects = palette.handle(AppEvent::Hide);

        assert_eq!(effects, vec![PaletteEffect::HideWindow]);
        assert!(palette.snapshot().items.is_empty());
        assert_eq!(palette.snapshot().query, "");
    }

    #[test]
    fn arrow_keys_move_the_selection_and_render() {
        let mut registry = ProviderRegistry::new();
        registry.register(Box::new(FakeProvider::new(
            "fake",
            vec![item("a", 30, Action::None), item("b", 20, Action::None)],
        )));
        let mut palette = palette_with(registry);
        palette.handle(AppEvent::QueryChanged("x".to_string()));

        let effects = palette.handle(AppEvent::MoveSelection(1));
        assert_eq!(effects, vec![PaletteEffect::Render]);
        assert_eq!(palette.snapshot().selected, Some(1));
        assert!(palette.snapshot().items[1].selected);
        assert!(!palette.snapshot().items[0].selected);
    }

    #[test]
    fn clicking_a_row_selects_it() {
        let mut registry = ProviderRegistry::new();
        registry.register(Box::new(FakeProvider::new(
            "fake",
            vec![item("a", 30, Action::None), item("b", 20, Action::None)],
        )));
        let mut palette = palette_with(registry);
        palette.handle(AppEvent::QueryChanged("x".to_string()));

        palette.handle(AppEvent::SelectIndex(1));
        assert_eq!(palette.snapshot().selected, Some(1));
    }

    #[test]
    fn executing_a_copy_action_copies_and_dismisses() {
        let mut registry = ProviderRegistry::new();
        registry.register(Box::new(FakeProvider::new(
            "fake",
            vec![item("copy-me", 10, Action::Internal("record".to_string()))],
        )));
        let mut palette = palette_with(registry);
        palette
            .executor_mut()
            .register_fn("record", |argument| Ok(format!("recorded {argument}")));
        palette.handle(AppEvent::QueryChanged("x".to_string()));

        let effects = palette.handle(AppEvent::Execute);
        assert!(effects.contains(&PaletteEffect::HideWindow));
        assert!(effects
            .iter()
            .any(|effect| matches!(effect, PaletteEffect::Notify(_))));
    }

    #[test]
    fn an_unregistered_internal_action_reports_and_keeps_the_palette_open() {
        let mut registry = ProviderRegistry::new();
        registry.register(Box::new(FakeProvider::new(
            "fake",
            vec![item(
                "broken",
                10,
                Action::Internal("missing-key".to_string()),
            )],
        )));
        let mut palette = palette_with(registry);
        palette.handle(AppEvent::QueryChanged("x".to_string()));

        let effects = palette.handle(AppEvent::Execute);

        assert!(
            !effects.contains(&PaletteEffect::HideWindow),
            "must stay open on failure"
        );
        assert!(effects.contains(&PaletteEffect::Render));
        let reported = effects.iter().any(|effect| match effect {
            PaletteEffect::Report(message) => message.contains("missing-key"),
            _ => false,
        });
        assert!(reported, "the user must be told which key is missing");
        assert!(palette.snapshot().notice.is_some());
    }

    #[test]
    fn executing_with_an_empty_list_is_harmless() {
        let mut palette = palette_with(ProviderRegistry::new());
        let effects = palette.handle(AppEvent::Execute);
        assert!(matches!(effects.as_slice(), [PaletteEffect::Notify(_)]));
    }

    #[test]
    fn execute_index_runs_that_row_rather_than_the_selected_one() {
        let mut registry = ProviderRegistry::new();
        registry.register(Box::new(FakeProvider::new(
            "fake",
            vec![
                item("first", 30, Action::Internal("a".to_string())),
                item("second", 20, Action::Internal("b".to_string())),
            ],
        )));
        let mut palette = palette_with(registry);
        palette
            .executor_mut()
            .register_fn("a", |_| Ok("ran a".to_string()));
        palette
            .executor_mut()
            .register_fn("b", |_| Ok("ran b".to_string()));
        palette.handle(AppEvent::QueryChanged("x".to_string()));

        let _ = palette.handle(AppEvent::ExecuteIndex(1));
        assert_eq!(palette.snapshot().selected, Some(1));
    }

    #[test]
    fn refresh_reruns_the_search_with_the_same_query() {
        let mut registry = ProviderRegistry::new();
        registry.register(Box::new(FakeProvider::new(
            "fake",
            vec![item("a", 1, Action::None)],
        )));
        let mut palette = palette_with(registry);
        palette.handle(AppEvent::QueryChanged("keep".to_string()));

        let effects = palette.handle(AppEvent::Refresh);
        assert_eq!(effects, vec![PaletteEffect::Render]);
        assert_eq!(palette.snapshot().query, "keep");
    }

    #[test]
    fn a_new_config_reapplies_the_result_limit() {
        let mut registry = ProviderRegistry::new();
        registry.register(Box::new(FakeProvider::new(
            "fake",
            vec![
                item("a", 40, Action::None),
                item("b", 30, Action::None),
                item("c", 20, Action::None),
            ],
        )));
        let mut palette = palette_with(registry);
        palette.handle(AppEvent::QueryChanged("x".to_string()));
        assert_eq!(palette.snapshot().items.len(), 3);

        let config = RuntoyConfig {
            max_results: 1,
            ..RuntoyConfig::default()
        };
        let effects = palette.set_config(config);

        assert_eq!(effects, vec![PaletteEffect::Render]);
        assert_eq!(palette.snapshot().items.len(), 1);
        assert!(palette.snapshot().truncated);
    }

    #[test]
    fn a_notice_is_cleared_on_the_next_keystroke() {
        let mut registry = ProviderRegistry::new();
        registry.register(Box::new(FakeProvider::new(
            "fake",
            vec![item("a", 1, Action::Internal("missing".to_string()))],
        )));
        let mut palette = palette_with(registry);
        palette.handle(AppEvent::QueryChanged("x".to_string()));
        palette.handle(AppEvent::Execute);
        assert!(palette.snapshot().notice.is_some());

        palette.handle(AppEvent::QueryChanged("xy".to_string()));
        assert!(palette.snapshot().notice.is_none());
    }

    #[test]
    fn the_status_line_reports_provider_count() {
        let mut registry = ProviderRegistry::new();
        registry.register(Box::new(FakeProvider::new("fake", Vec::new())));
        let mut palette = palette_with(registry);
        palette.handle(AppEvent::QueryChanged("x".to_string()));
        assert!(palette.status_line().contains("1 providers"));
    }

    #[test]
    fn outcomes_and_effects_are_comparable_for_tests() {
        // Both are plain data with derived PartialEq; this pins that property so
        // a future field cannot silently make them unassertable.
        assert_eq!(ActionOutcome::Nothing, ActionOutcome::Nothing);
        assert_ne!(PaletteEffect::Render, PaletteEffect::HideWindow);
    }
}
