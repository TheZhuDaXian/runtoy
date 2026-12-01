//! The palette state machine.
//!
//! [`AppState`] is a plain value: no handles, no threads, no widgets. A UI layer
//! owns one, renders it, and mutates it through the methods here, which keeps the
//! behaviour testable without a window.
//!
//! Searches are asynchronous in practice, so results carry the generation they
//! were requested at. [`AppState::apply_results`] drops answers that arrive after
//! the user has typed again; without that the list could snap back to an older
//! query's results while the user is still typing.

use runtoy_types::{Item, Query};

use crate::registry::SearchOutcome;

/// What the palette is doing right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LoadState {
    /// Nothing is in flight; the list matches the query.
    #[default]
    Idle,
    /// A search is running.
    Loading,
}

impl LoadState {
    /// True while a search is in flight.
    pub fn is_loading(self) -> bool {
        matches!(self, LoadState::Loading)
    }
}

/// Everything the renderer needs to know about the palette.
#[derive(Debug, Clone, Default)]
pub struct AppState {
    /// Exactly what the user typed, before alias handling.
    query_text: String,
    /// The text handed to providers, with any prefix or alias stripped.
    search_text: String,
    /// The alias in effect, e.g. ">" or "file".
    group: Option<String>,
    /// Items currently shown, already merged and truncated.
    items: Vec<Item>,
    /// Index into [`AppState::items`]; `None` when the list is empty.
    selected: Option<usize>,
    /// Whether a search is in flight.
    load: LoadState,
    /// Bumped on every query change; older results are discarded.
    generation: u64,
}

impl AppState {
    /// An empty palette showing nothing.
    pub fn new() -> Self {
        Self::default()
    }

    /// Exactly what the user typed.
    pub fn query_text(&self) -> &str {
        &self.query_text
    }

    /// The text actually searched for, with any alias removed.
    pub fn search_text(&self) -> &str {
        &self.search_text
    }

    /// The alias token currently in effect, if any.
    pub fn active_group(&self) -> Option<&str> {
        self.group.as_deref()
    }

    /// True while a search is in flight.
    pub fn is_loading(&self) -> bool {
        self.load.is_loading()
    }

    /// The current load state.
    pub fn load_state(&self) -> LoadState {
        self.load
    }

    /// The generation a [`AppState::apply_results`] call must carry to be applied.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Items currently shown, best first.
    ///
    /// Named `visible_results` rather than `results` because visibility is already
    /// decided upstream: the registry merged, de-duplicated and truncated to the
    /// configured limit, so everything here is meant to be drawn.
    pub fn visible_results(&self) -> &[Item] {
        &self.items
    }

    /// The selected row index, if the list is non-empty.
    pub fn selected_index(&self) -> Option<usize> {
        self.selected
    }

    /// The item Enter would execute, if any.
    pub fn selected_item(&self) -> Option<&Item> {
        self.selected.and_then(|index| self.items.get(index))
    }

    /// Record a new query.
    ///
    /// Returns `true` when the text actually changed, which is the only case in
    /// which the caller needs to start a search. The selection resets to the top
    /// because the old index refers to a list that is about to be replaced.
    pub fn set_query(&mut self, raw: impl Into<String>) -> bool {
        let raw = raw.into();
        if raw == self.query_text {
            return false;
        }
        self.query_text = raw;
        self.generation = self.generation.wrapping_add(1);
        self.load = LoadState::Loading;
        self.selected = if self.items.is_empty() { None } else { Some(0) };
        true
    }

    /// Record the alias decision for the current query.
    ///
    /// The registry already worked this out while routing; the palette only
    /// stores it so the renderer can show a chip such as `>`.
    pub fn set_alias_view(&mut self, token: Option<String>, search_text: impl Into<String>) {
        self.group = token;
        self.search_text = search_text.into();
    }

    /// Copy the routing decision out of a completed search.
    ///
    /// Both fields are recomputed rather than carried over: a search that used an
    /// alias must not leave that alias's text behind when the next query is a
    /// plain one, and vice versa.
    pub fn adopt_routing(&mut self, outcome: &SearchOutcome) {
        match &outcome.routing {
            crate::registry::Routing::None => {
                self.group = None;
                // No alias and no prefix: the search text is the typed text.
                self.search_text = Query::parse(&self.query_text).text;
            }
            crate::registry::Routing::Prefix { character, .. } => {
                self.group = Some(character.to_string());
                // Query::parse strips the prefix and trims the rest.
                self.search_text = Query::parse(&self.query_text).text;
            }
            crate::registry::Routing::Alias { token, rest, .. } => {
                self.group = Some(token.clone());
                self.search_text = rest.clone();
            }
        }
    }

    /// Mark a search as started and hand back the generation to tag it with.
    pub fn begin_search(&mut self) -> u64 {
        self.load = LoadState::Loading;
        self.generation
    }

    /// Store the results of a search.
    ///
    /// Returns `false` and discards the outcome when `generation` is stale, i.e.
    /// the user typed again before this answer arrived.
    pub fn apply_results(&mut self, generation: u64, outcome: SearchOutcome) -> bool {
        if generation != self.generation {
            tracing::debug!(
                stale = generation,
                current = self.generation,
                "discarding results from an obsolete query"
            );
            return false;
        }
        self.adopt_routing(&outcome);
        self.items = outcome.items;
        self.load = LoadState::Idle;
        self.selected = if self.items.is_empty() { None } else { Some(0) };
        true
    }

    /// Move the selection by `delta` rows, wrapping at both ends.
    ///
    /// Wrapping rather than stopping is what makes Up on the first row land on the
    /// last one, which is how every launcher behaves.
    pub fn move_selection(&mut self, delta: isize) {
        let count = self.items.len();
        if count == 0 || delta == 0 {
            return;
        }
        // INVARIANT: a Vec length always fits in i64.
        let count = i64::try_from(count).unwrap_or(i64::MAX);
        let current = i64::try_from(self.selected.unwrap_or(0)).unwrap_or(0);
        let delta = i64::try_from(delta).unwrap_or(0);
        let next = current.saturating_add(delta).rem_euclid(count);
        self.selected = usize::try_from(next)
            .ok()
            .filter(|index| *index < self.items.len());
        if self.selected.is_none() {
            // Only reachable if the index could not be represented at all; showing
            // the first row beats showing nothing selected.
            self.selected = Some(0);
        }
    }

    /// Select a row by index, clamped into range. Ignored when the list is empty.
    pub fn select(&mut self, index: usize) {
        if self.items.is_empty() {
            self.selected = None;
            return;
        }
        self.selected = Some(index.min(self.items.len() - 1));
    }

    /// Reset for the next summon: clear the query and the list, keep nothing.
    ///
    /// Bumping the generation makes any in-flight search land as stale, so a slow
    /// provider cannot repopulate a palette the user already dismissed.
    pub fn reset(&mut self) {
        self.query_text.clear();
        self.search_text.clear();
        self.group = None;
        self.items.clear();
        self.selected = None;
        self.load = LoadState::Idle;
        self.generation = self.generation.wrapping_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::SearchOutcome;
    use runtoy_types::{Action, Icon};

    fn item(id: &str) -> Item {
        Item {
            id: id.to_string(),
            title: id.to_string(),
            subtitle: String::new(),
            icon: Icon::None,
            source: "test".to_string(),
            score: 10,
            action: Action::None,
        }
    }

    fn outcome(ids: &[&str]) -> SearchOutcome {
        SearchOutcome {
            items: ids.iter().map(|id| item(id)).collect(),
            ..SearchOutcome::default()
        }
    }

    #[test]
    fn new_state_is_empty_and_idle() {
        let state = AppState::new();
        assert!(state.visible_results().is_empty());
        assert!(state.selected_item().is_none());
        assert!(!state.is_loading());
        assert_eq!(state.query_text(), "");
    }

    #[test]
    fn set_query_marks_loading_and_bumps_the_generation() {
        let mut state = AppState::new();
        let before = state.generation();
        assert!(state.set_query("chr"));
        assert!(state.is_loading());
        assert_eq!(state.generation(), before + 1);
        assert_eq!(state.query_text(), "chr");
    }

    #[test]
    fn setting_the_same_query_is_a_no_op() {
        let mut state = AppState::new();
        state.set_query("chrome");
        let generation = state.generation();
        assert!(!state.set_query("chrome"));
        assert_eq!(state.generation(), generation);
    }

    #[test]
    fn results_are_dropped_when_the_query_moved_on() {
        let mut state = AppState::new();
        state.set_query("ch");
        let stale = state.generation();
        state.set_query("chrom");

        assert!(!state.apply_results(stale, outcome(&["old"])));
        assert!(
            state.visible_results().is_empty(),
            "a stale answer must not repaint the list"
        );
        assert!(
            state.is_loading(),
            "still waiting for the current generation"
        );

        assert!(state.apply_results(state.generation(), outcome(&["chrome"])));
        assert_eq!(state.visible_results().len(), 1);
        assert!(!state.is_loading());
        assert_eq!(state.selected_index(), Some(0));
    }

    #[test]
    fn empty_results_leave_nothing_selected() {
        let mut state = AppState::new();
        let generation = state.begin_search();
        assert!(state.apply_results(generation, outcome(&[])));
        assert!(state.selected_item().is_none());
        state.move_selection(1);
        assert!(state.selected_index().is_none());
    }

    #[test]
    fn selection_wraps_in_both_directions() {
        let mut state = AppState::new();
        let generation = state.begin_search();
        state.apply_results(generation, outcome(&["a", "b", "c"]));
        assert_eq!(state.selected_index(), Some(0));

        state.move_selection(-1);
        assert_eq!(state.selected_index(), Some(2));

        state.move_selection(1);
        assert_eq!(state.selected_index(), Some(0));

        state.move_selection(5);
        assert_eq!(state.selected_index(), Some(2));

        state.move_selection(-5);
        assert_eq!(state.selected_index(), Some(0));
    }

    #[test]
    fn selected_item_follows_the_selection() {
        let mut state = AppState::new();
        let generation = state.begin_search();
        state.apply_results(generation, outcome(&["a", "b"]));
        state.move_selection(1);
        assert_eq!(state.selected_item().map(|i| i.id.as_str()), Some("b"));
    }

    #[test]
    fn select_clamps_out_of_range_indices() {
        let mut state = AppState::new();
        let generation = state.begin_search();
        state.apply_results(generation, outcome(&["a", "b"]));
        state.select(99);
        assert_eq!(state.selected_index(), Some(1));
        state.select(0);
        assert_eq!(state.selected_index(), Some(0));
    }

    #[test]
    fn select_on_an_empty_list_clears_the_selection() {
        let mut state = AppState::new();
        state.select(3);
        assert!(state.selected_index().is_none());
    }

    #[test]
    fn reset_clears_everything_and_invalidates_in_flight_searches() {
        let mut state = AppState::new();
        state.set_query("chrome");
        let in_flight = state.generation();
        state.reset();
        assert_eq!(state.query_text(), "");
        assert!(state.visible_results().is_empty());
        assert!(!state.is_loading());
        assert!(!state.apply_results(in_flight, outcome(&["late"])));
    }

    #[test]
    fn the_alias_view_is_tracked_for_the_renderer() {
        let mut state = AppState::new();
        state.set_alias_view(Some(">".to_string()), "calc 1+1");
        assert_eq!(state.active_group(), Some(">"));
        assert_eq!(state.search_text(), "calc 1+1");

        state.set_alias_view(None, "chrome");
        assert_eq!(state.active_group(), None);
        assert_eq!(state.search_text(), "chrome");
    }

    #[test]
    fn applying_results_adopts_the_routing_of_that_search() {
        use crate::registry::Routing;

        let mut state = AppState::new();
        let generation = state.begin_search();
        let mut outcome = outcome(&["a"]);
        outcome.routing = Routing::Alias {
            token: "file".to_string(),
            target: "files".to_string(),
            rest: "report.txt".to_string(),
        };
        assert!(state.apply_results(generation, outcome));
        assert_eq!(state.active_group(), Some("file"));
        assert_eq!(state.search_text(), "report.txt");
    }
}
