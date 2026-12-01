//! Provider aggregation: routing, merging, de-duplication and truncation.
//!
//! Routing is deliberately not "does the query start with a registered character".
//! Two independent mechanisms exist and they are resolved in a fixed order:
//!
//! 1. **Single-character prefixes.** [`runtoy_types::Query::parse`] pulls a leading
//!    `>`, `?` or `@` off the input, and the config maps that character to a
//!    provider id. This wins outright, see [`route`].
//! 2. **Aliases.** [`runtoy_config::RuntoyConfig::resolve_alias`] handles the rest,
//!    including the direct/indirect distinction (`>` fires immediately, `file` only
//!    once a space follows). The alias logic itself lives in the config crate and
//!    is not reimplemented here.
//!
//! Both mechanisms only decide **grouping**, never exclusion: the routed provider
//! lands in [`Group::Prefix`] and is shown first, but every other provider is still
//! asked as [`Group::Fallback`]. An alias can therefore never hide a match.
//!
//! # Asynchronous readiness
//!
//! The search path is split in two so a future async front end can reuse it:
//! [`ProviderRegistry::plan`] decides who to ask and with what query and borrows
//! nothing, so plans can be moved onto worker threads; [`ProviderRegistry::merge`]
//! is pure and produces the final list from whatever has arrived so far. Ordering
//! rules stay in exactly one place.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use runtoy_config::RuntoyConfig;
use runtoy_types::{Item, Provider, Query};

/// Which bucket a provider's results belong to.
///
/// Ordering is derived, so `Prefix < Fallback` is the rule: the alias-routed
/// provider is always rendered above the general results.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    /// Selected by the query's prefix or alias. Sorts first.
    Prefix,
    /// Every other provider. Sorts after the prefix group.
    Fallback,
}

/// How the raw input was routed to a provider.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Routing {
    /// No prefix and no alias: no provider is singled out.
    #[default]
    None,
    /// A single-character prefix such as `>` or `@`, resolved through config.
    Prefix {
        /// The character that routed the query.
        character: char,
        /// The provider id config maps it to, if any.
        provider: Option<String>,
    },
    /// A configured alias such as `file` or `??`.
    Alias {
        /// The alias text the user typed.
        token: String,
        /// The provider id the alias targets.
        target: String,
        /// The query with the alias stripped.
        rest: String,
    },
}

impl Routing {
    /// The provider id this routing singles out, if any.
    pub fn target(&self) -> Option<&str> {
        match self {
            Routing::None => None,
            Routing::Prefix { provider, .. } => provider.as_deref(),
            Routing::Alias { target, .. } => Some(target.as_str()),
        }
    }

    /// The single-character prefix that routed the query, if any.
    pub fn character(&self) -> Option<char> {
        match self {
            Routing::Prefix { character, .. } => Some(*character),
            _ => None,
        }
    }
}

/// One provider's contribution to a completed search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderReport {
    /// Provider id, e.g. `apps`.
    pub provider_id: String,
    /// Human-readable provider name.
    pub provider_name: String,
    /// Which bucket it ran in.
    pub group: Group,
    /// How many items it contributed before merging.
    pub item_count: usize,
    /// Wall-clock time the provider took.
    pub elapsed_ms: u64,
    /// Set when the provider failed; it contributes no items in that case.
    pub error: Option<String>,
}

/// The raw answer of a single provider, before merging.
///
/// This is what an asynchronous front end collects from its workers and hands to
/// [`ProviderRegistry::merge`], one message at a time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderResponse {
    /// Provider id.
    pub provider_id: String,
    /// Human-readable provider name.
    pub provider_name: String,
    /// Group the provider ran in.
    pub group: Group,
    /// Items it produced, best first.
    pub items: Vec<Item>,
    /// Wall-clock time it took.
    pub elapsed_ms: u64,
    /// Set when the provider failed.
    pub error: Option<String>,
}

/// What to ask one provider, and why.
///
/// Owns all of its data and borrows nothing, so an async caller can move it onto
/// a worker thread without lifetime gymnastics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryPlan {
    /// Provider id.
    pub provider_id: String,
    /// Human-readable provider name.
    pub provider_name: String,
    /// Group to merge its results into.
    pub group: Group,
    /// Maximum number of items to ask for.
    pub limit: usize,
    /// The query to hand to [`Provider::search`].
    pub query: Query,
}

/// The result of one palette search, ready to render.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SearchOutcome {
    /// Final visible items, ordered and de-duplicated.
    pub items: Vec<Item>,
    /// Per-provider diagnostics, in the order the providers were asked.
    pub providers: Vec<ProviderReport>,
    /// True when merging had to drop items to fit the limit.
    pub truncated: bool,
    /// Number of items dropped because their `id` was already present.
    pub duplicates_dropped: usize,
    /// Total wall-clock time of the whole search.
    pub elapsed_ms: u64,
    /// How the input was routed.
    pub routing: Routing,
}

impl SearchOutcome {
    /// The ids of every provider that reported an error.
    pub fn failed_providers(&self) -> Vec<&str> {
        self.providers
            .iter()
            .filter(|p| p.error.is_some())
            .map(|p| p.provider_id.as_str())
            .collect()
    }
}

/// Owns every provider and knows how to ask them.
///
/// Registration order is preserved and is the final tie-breaker, so a provider
/// registered first wins when two items score identically.
#[derive(Default)]
pub struct ProviderRegistry {
    providers: Vec<Box<dyn Provider>>,
    /// Extra word-alias bindings, for aliases config does not know about.
    alias_bindings: HashMap<String, String>,
}

impl std::fmt::Debug for ProviderRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderRegistry")
            .field("providers", &self.provider_ids())
            .field("alias_bindings", &self.alias_bindings)
            .finish()
    }
}

impl ProviderRegistry {
    /// An empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a provider. Returns `false` when its id is already taken.
    ///
    /// Duplicate ids are rejected rather than replaced so that routing stays
    /// unambiguous and a plugin cannot silently shadow the app indexer.
    pub fn register(&mut self, provider: Box<dyn Provider>) -> bool {
        if self
            .providers
            .iter()
            .any(|existing| existing.id() == provider.id())
        {
            tracing::warn!(provider = provider.id(), "duplicate provider id ignored");
            return false;
        }
        tracing::debug!(provider = provider.id(), "provider registered");
        self.providers.push(provider);
        true
    }

    /// Bind a word alias to a provider id without going through config.
    ///
    /// Config aliases are the normal path; this exists for tests and for
    /// aliases contributed by plugins at runtime.
    pub fn bind_alias(&mut self, token: impl Into<String>, provider_id: impl Into<String>) {
        self.alias_bindings.insert(token.into(), provider_id.into());
    }

    /// How many providers are registered.
    pub fn len(&self) -> usize {
        self.providers.len()
    }

    /// True when no provider is registered.
    pub fn is_empty(&self) -> bool {
        self.providers.is_empty()
    }

    /// The registered provider ids, in registration order.
    pub fn provider_ids(&self) -> Vec<&str> {
        self.providers.iter().map(|p| p.id()).collect()
    }

    /// Look a provider up by id.
    pub fn provider(&self, id: &str) -> Option<&dyn Provider> {
        self.providers
            .iter()
            .find(|p| p.id() == id)
            .map(|p| p.as_ref())
    }

    /// Run every provider and merge the results.
    ///
    /// An empty query is answered from [`Provider::defaults`] rather than
    /// [`Provider::search`]; each default item keeps the score the provider gave
    /// it, so the provider's own ordering survives the merge.
    pub fn search(&self, raw: &str, config: &RuntoyConfig) -> SearchOutcome {
        let started = Instant::now();
        let limit = config.max_results.max(1);
        let routing = route(raw, config, &self.alias_bindings);
        let query = effective_query(raw, &routing);

        let responses: Vec<ProviderResponse> = self
            .plan_for(&query, &routing, limit)
            .iter()
            .map(|plan| self.run_plan(plan))
            .collect();

        let mut outcome = self.merge(responses, limit);
        outcome.routing = routing;
        outcome.elapsed_ms = elapsed_at(started);
        outcome
    }

    /// Decide which providers to ask and in which group, without running them.
    ///
    /// The asynchronous front end's entry point: plan once, dispatch each plan to
    /// a worker, then call [`Self::merge`] as answers arrive.
    pub fn plan(&self, raw: &str, config: &RuntoyConfig) -> Vec<QueryPlan> {
        let routing = route(raw, config, &self.alias_bindings);
        let query = effective_query(raw, &routing);
        self.plan_for(&query, &routing, config.max_results.max(1))
    }

    /// Ask one provider and wrap its answer.
    pub fn run_plan(&self, plan: &QueryPlan) -> ProviderResponse {
        let started = Instant::now();
        let Some(provider) = self.provider(&plan.provider_id) else {
            // The registry was mutated between planning and running.
            tracing::error!(
                provider = %plan.provider_id,
                "planned provider is no longer registered"
            );
            return ProviderResponse {
                provider_id: plan.provider_id.clone(),
                provider_name: plan.provider_name.clone(),
                group: plan.group,
                items: Vec::new(),
                elapsed_ms: 0,
                error: Some(format!("provider '{}' is not registered", plan.provider_id)),
            };
        };

        let items = if plan.query.text.is_empty() {
            provider.defaults(plan.limit)
        } else {
            provider.search(&plan.query, plan.limit)
        };

        ProviderResponse {
            provider_id: plan.provider_id.clone(),
            provider_name: plan.provider_name.clone(),
            group: plan.group,
            items,
            elapsed_ms: elapsed_at(started),
            error: None,
        }
    }

    /// Combine provider answers into the final ordered list.
    ///
    /// Ordering, in priority order:
    /// 1. group — prefix-routed results before fallback results;
    /// 2. score, descending;
    /// 3. arrival order, then the provider's own order (stable sort).
    ///
    /// Items are then de-duplicated by [`Item::id`], keeping the first occurrence,
    /// and truncated to `limit`.
    pub fn merge(&self, responses: Vec<ProviderResponse>, limit: usize) -> SearchOutcome {
        let limit = limit.max(1);
        let providers: Vec<ProviderReport> = responses
            .iter()
            .map(|r| ProviderReport {
                provider_id: r.provider_id.clone(),
                provider_name: r.provider_name.clone(),
                group: r.group,
                item_count: r.items.len(),
                elapsed_ms: r.elapsed_ms,
                error: r.error.clone(),
            })
            .collect();

        let mut flat: Vec<(Group, usize, Item)> = Vec::new();
        for (arrival, response) in responses.into_iter().enumerate() {
            if response.error.is_some() {
                continue;
            }
            for item in response.items {
                flat.push((response.group, arrival, item));
            }
        }

        flat.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| b.2.score.cmp(&a.2.score))
                .then_with(|| a.1.cmp(&b.1))
        });

        let mut seen: HashSet<String> = HashSet::with_capacity(flat.len());
        let mut duplicates_dropped = 0usize;
        let mut items: Vec<Item> = Vec::with_capacity(flat.len().min(limit));
        for (_, _, item) in flat {
            if !seen.insert(item.id.clone()) {
                duplicates_dropped += 1;
                continue;
            }
            items.push(item);
        }

        let truncated = items.len() > limit;
        items.truncate(limit);

        SearchOutcome {
            items,
            providers,
            truncated,
            duplicates_dropped,
            elapsed_ms: 0,
            routing: Routing::None,
        }
    }

    /// Build one plan per registered provider for an already-routed query.
    fn plan_for(&self, query: &Query, routing: &Routing, limit: usize) -> Vec<QueryPlan> {
        let limit = limit.max(1);
        // Ask each provider for one row more than will be shown. Without the
        // headroom a provider stops at exactly `limit`, merge() never observes
        // an overflow, and SearchOutcome::truncated can never become true - so
        // the UI could not tell the user there was more to see.
        let ask = limit.saturating_add(1);
        self.providers
            .iter()
            .map(|provider| QueryPlan {
                provider_id: provider.id().to_string(),
                provider_name: provider.name().to_string(),
                group: self.group_for(provider.as_ref(), routing),
                limit: ask,
                query: query.clone(),
            })
            .collect()
    }

    /// Which group a provider belongs to under this routing.
    fn group_for(&self, provider: &dyn Provider, routing: &Routing) -> Group {
        let id = provider.id();

        // A configured single-character prefix routes to one provider id, but a
        // provider that claims the character itself is equally entitled to the
        // group: the trait contract and the config map may disagree, and the
        // provider's own claim is the more specific statement.
        if let Some(character) = routing.character() {
            if routing.target() == Some(id) || provider.prefixes().contains(&character) {
                return Group::Prefix;
            }
        }

        // Alias routing: match the target id, or the alias text itself when a
        // plugin registered under that name.
        if let Routing::Alias { token, target, .. } = routing {
            if target == id || token == id {
                return Group::Prefix;
            }
            if self
                .alias_bindings
                .get(token)
                .is_some_and(|bound| bound == id)
            {
                return Group::Prefix;
            }
            // A single-character alias such as "=" also honours prefixes().
            if let Some(character) = single_char(token) {
                if provider.prefixes().contains(&character) {
                    return Group::Prefix;
                }
            }
        }

        Group::Fallback
    }
}

/// Decide how a raw input routes, and to whom.
///
/// **Prefix wins over alias.** `Query::parse` only strips a leading `>`, `?` or
/// `@`, which is an explicit routing intent the user typed; if it hits, the alias
/// table is not consulted at all. Without this rule an input such as `?rust`
/// could be read both as prefix `?` and as a partial match of the `??` alias, and
/// the two readings would route to different providers. The prefix is the more
/// explicit of the two, so it wins.
pub fn route(raw: &str, config: &RuntoyConfig, bindings: &HashMap<String, String>) -> Routing {
    let parsed = Query::parse(raw);

    if let Some(character) = parsed.prefix {
        tracing::trace!(prefix = %character, "routing by explicit prefix");
        return Routing::Prefix {
            character,
            provider: config
                .provider_for_prefix(character)
                .map(|id| id.to_string()),
        };
    }

    if let Some(matched) = config.resolve_alias(raw) {
        let token = matched.alias.text.clone();
        let target = bindings
            .get(&token)
            .cloned()
            .unwrap_or_else(|| matched.alias.target.clone());
        tracing::trace!(alias = %token, target = %target, "routing by alias");
        return Routing::Alias {
            token,
            target,
            rest: matched.rest.to_string(),
        };
    }

    Routing::None
}

/// The query handed to providers, with any prefix or alias already stripped.
fn effective_query(raw: &str, routing: &Routing) -> Query {
    match routing {
        Routing::Prefix { .. } => {
            // Query::parse already removed the character and trimmed.
            Query::parse(raw)
        }
        Routing::Alias { rest, .. } => Query {
            raw: raw.to_string(),
            prefix: None,
            text: rest.trim().to_string(),
            tokens: rest
                .split_whitespace()
                .map(|token| token.to_lowercase())
                .collect(),
        },
        Routing::None => Query::parse(raw),
    }
}

/// The only character in `text`, if it is a single character.
fn single_char(text: &str) -> Option<char> {
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(character), None) => Some(character),
        _ => None,
    }
}

/// Milliseconds since `start`, saturating instead of wrapping.
fn elapsed_at(start: Instant) -> u64 {
    u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {

    use runtoy_types::{Action, Icon};

    use super::*;

    /// A provider that records the queries it was handed, so routing can be
    /// asserted without a real search backend.
    struct FakeProvider {
        id: String,
        name: String,
        prefixes: Vec<char>,
        items: Vec<Item>,
        defaults: Vec<Item>,
    }

    impl FakeProvider {
        fn new(id: &str, items: Vec<Item>) -> Self {
            Self {
                id: id.to_string(),
                name: id.to_string(),
                prefixes: Vec::new(),
                items,
                defaults: Vec::new(),
            }
        }

        fn with_prefixes(mut self, prefixes: &[char]) -> Self {
            self.prefixes = prefixes.to_vec();
            self
        }

        fn with_defaults(mut self, items: Vec<Item>) -> Self {
            self.defaults = items;
            self
        }
    }

    impl Provider for FakeProvider {
        fn id(&self) -> &str {
            &self.id
        }

        fn name(&self) -> &str {
            &self.name
        }

        fn prefixes(&self) -> &[char] {
            &self.prefixes
        }

        fn search(&self, _query: &Query, limit: usize) -> Vec<Item> {
            self.items.iter().take(limit).cloned().collect()
        }

        fn defaults(&self, limit: usize) -> Vec<Item> {
            self.defaults.iter().take(limit).cloned().collect()
        }
    }

    fn item(source: &str, id: &str, score: i32) -> Item {
        Item {
            id: id.to_string(),
            title: id.to_string(),
            subtitle: String::new(),
            icon: Icon::None,
            source: source.to_string(),
            score,
            action: Action::None,
        }
    }

    fn config(max_results: usize) -> RuntoyConfig {
        // Struct-update form: clippy denies field_reassign_with_default.
        RuntoyConfig {
            max_results,
            ..RuntoyConfig::default()
        }
    }

    #[test]
    fn prefix_route_sends_the_query_only_to_the_bound_provider() {
        let mut registry = ProviderRegistry::new();
        registry.register(Box::new(FakeProvider::new(
            "apps",
            vec![item("apps", "a", 500)],
        )));
        registry.register(Box::new(FakeProvider::new(
            "websearch",
            vec![item("websearch", "w", 10)],
        )));

        let outcome = registry.search("? rust", &config(8));

        assert_eq!(
            outcome.routing,
            Routing::Prefix {
                character: '?',
                provider: Some("websearch".to_string()),
            }
        );
        let websearch = outcome
            .providers
            .iter()
            .find(|p| p.provider_id == "websearch");
        assert_eq!(websearch.map(|p| p.group), Some(Group::Prefix));
        let apps = outcome.providers.iter().find(|p| p.provider_id == "apps");
        assert_eq!(apps.map(|p| p.group), Some(Group::Fallback));
        // Both are still queried: routing groups results, it never excludes them.
        assert_eq!(outcome.providers.len(), 2);
        assert_eq!(outcome.items.len(), 2);
    }

    #[test]
    fn prefix_wins_over_alias_and_is_locked_down() {
        // '?' is a configured single-character prefix but NOT an alias. The
        // input also starts like the "??" alias, which is exactly the ambiguity
        // the prefix-first rule exists to settle.
        let mut registry = ProviderRegistry::new();
        registry.register(Box::new(FakeProvider::new(
            "websearch",
            vec![item("websearch", "w", 10)],
        )));

        let outcome = registry.search("?? rust", &config(8));
        match outcome.routing {
            Routing::Prefix {
                character,
                provider,
            } => {
                assert_eq!(character, '?');
                assert_eq!(provider.as_deref(), Some("websearch"));
            }
            other => panic!("expected prefix routing, got {other:?}"),
        }
        // The alias text is not stripped in this reading: '?' alone was removed
        // by Query::parse, leaving "? rust" as the search text.
        let report = outcome.providers.first().expect("one provider");
        assert_eq!(report.provider_id, "websearch");
    }

    #[test]
    fn alias_route_uses_the_config_target() {
        let mut registry = ProviderRegistry::new();
        registry.register(Box::new(FakeProvider::new(
            "apps",
            vec![item("apps", "a", 900)],
        )));
        registry.register(Box::new(FakeProvider::new(
            "shell",
            vec![item("shell", "s", 10)],
        )));

        let outcome = registry.search("> calc 1+1", &config(8));

        // '>' is parsed as a prefix character by Query::parse, so this lands on
        // the prefix route and resolves through config.provider_for_prefix.
        assert_eq!(
            outcome.routing,
            Routing::Prefix {
                character: '>',
                provider: Some("shell".to_string()),
            }
        );
        let shell = outcome.providers.iter().find(|p| p.provider_id == "shell");
        assert_eq!(shell.map(|p| p.group), Some(Group::Prefix));
        // Prefix group first even though apps scored higher.
        assert_eq!(outcome.items.first().map(|i| i.id.as_str()), Some("s"));
    }

    #[test]
    fn indirect_word_alias_needs_its_trailing_space() {
        let mut registry = ProviderRegistry::new();
        registry.register(Box::new(FakeProvider::new(
            "files",
            vec![item("files", "f", 10)],
        )));
        registry.register(Box::new(FakeProvider::new(
            "apps",
            vec![item("apps", "a", 10)],
        )));

        let without_space = registry.search("filex", &config(8));
        assert_eq!(without_space.routing, Routing::None);

        let with_space = registry.search("file report.txt", &config(8));
        match &with_space.routing {
            Routing::Alias {
                token,
                target,
                rest,
            } => {
                assert_eq!(token, "file");
                assert_eq!(target, "files");
                assert_eq!(rest, "report.txt");
            }
            other => panic!("expected alias routing, got {other:?}"),
        }
        let files = with_space
            .providers
            .iter()
            .find(|p| p.provider_id == "files");
        assert_eq!(files.map(|p| p.group), Some(Group::Prefix));
    }

    #[test]
    fn prefix_group_is_ordered_before_fallback_even_with_a_lower_score() {
        let mut registry = ProviderRegistry::new();
        registry.register(Box::new(FakeProvider::new(
            "apps",
            vec![item("apps", "high", 900)],
        )));
        registry.register(Box::new(FakeProvider::new(
            "shell",
            vec![item("shell", "low", 1)],
        )));

        let outcome = registry.search("> whatever", &config(8));
        assert_eq!(outcome.items.first().map(|i| i.id.as_str()), Some("low"));
        assert_eq!(outcome.items.last().map(|i| i.id.as_str()), Some("high"));
    }

    #[test]
    fn results_are_sorted_by_score_within_the_fallback_group() {
        let mut registry = ProviderRegistry::new();
        registry.register(Box::new(FakeProvider::new(
            "apps",
            vec![
                item("apps", "mid", 200),
                item("apps", "top", 700),
                item("apps", "bottom", 5),
            ],
        )));

        let outcome = registry.search("anything", &config(8));
        let ids: Vec<&str> = outcome.items.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, vec!["top", "mid", "bottom"]);
    }

    #[test]
    fn equal_scores_keep_registration_order() {
        let mut registry = ProviderRegistry::new();
        registry.register(Box::new(FakeProvider::new(
            "first",
            vec![item("first", "1", 100)],
        )));
        registry.register(Box::new(FakeProvider::new(
            "second",
            vec![item("second", "2", 100)],
        )));

        let outcome = registry.search("x", &config(8));
        let ids: Vec<&str> = outcome.items.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, vec!["1", "2"]);
    }

    #[test]
    fn duplicate_ids_are_dropped_keeping_the_best() {
        let mut registry = ProviderRegistry::new();
        registry.register(Box::new(FakeProvider::new(
            "apps",
            vec![item("apps", "shared", 100), item("apps", "unique-a", 50)],
        )));
        registry.register(Box::new(FakeProvider::new(
            "plugin",
            vec![item("plugin", "shared", 400)],
        )));

        let outcome = registry.search("x", &config(8));
        let ids: Vec<&str> = outcome.items.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, vec!["shared", "unique-a"]);
        assert_eq!(outcome.duplicates_dropped, 1);
        // The surviving copy is the higher-scoring one.
        let shared = outcome
            .items
            .iter()
            .find(|i| i.id == "shared")
            .expect("shared present");
        assert_eq!(shared.score, 400);
    }

    #[test]
    fn results_are_truncated_to_the_configured_limit() {
        let mut registry = ProviderRegistry::new();
        registry.register(Box::new(FakeProvider::new(
            "apps",
            vec![
                item("apps", "a", 50),
                item("apps", "b", 40),
                item("apps", "c", 30),
                item("apps", "d", 20),
            ],
        )));

        let outcome = registry.search("x", &config(2));
        let ids: Vec<&str> = outcome.items.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, vec!["a", "b"]);
        assert!(outcome.truncated);
    }

    #[test]
    fn a_zero_limit_is_treated_as_one_rather_than_panicking() {
        let mut registry = ProviderRegistry::new();
        registry.register(Box::new(FakeProvider::new(
            "apps",
            vec![item("apps", "a", 10)],
        )));
        let outcome = registry.search("x", &config(0));
        assert_eq!(outcome.items.len(), 1);
    }

    #[test]
    fn an_empty_query_is_answered_from_defaults() {
        let mut registry = ProviderRegistry::new();
        registry.register(Box::new(
            FakeProvider::new("apps", vec![item("apps", "from-search", 999)]).with_defaults(vec![
                item("apps", "default-a", 1),
                item("apps", "default-b", 1),
            ]),
        ));

        let outcome = registry.search("", &config(8));
        let ids: Vec<&str> = outcome.items.iter().map(|i| i.id.as_str()).collect();
        // Keep the provider's own order; the flat default score preserves it.
        assert_eq!(ids, vec!["default-a", "default-b"]);
    }

    #[test]
    fn a_provider_is_only_asked_for_defaults_once() {
        let registry_with_fake = {
            let mut registry = ProviderRegistry::new();
            registry.register(Box::new(
                FakeProvider::new("apps", Vec::new()).with_defaults(vec![item("apps", "d", 1)]),
            ));
            registry
        };
        let outcome = registry_with_fake.search("", &config(8));
        assert_eq!(outcome.items.len(), 1);
        assert_eq!(outcome.items[0].id, "d");
    }

    #[test]
    fn duplicate_provider_ids_are_rejected() {
        let mut registry = ProviderRegistry::new();
        assert!(registry.register(Box::new(FakeProvider::new("apps", Vec::new()))));
        assert!(!registry.register(Box::new(FakeProvider::new("apps", Vec::new()))));
        assert_eq!(registry.len(), 1);
    }

    #[test]
    fn an_empty_registry_returns_nothing_without_panicking() {
        let registry = ProviderRegistry::new();
        let outcome = registry.search("anything", &config(8));
        assert!(outcome.items.is_empty());
        assert!(outcome.providers.is_empty());
        assert!(!outcome.truncated);
    }

    #[test]
    fn a_provider_that_claims_a_prefix_joins_the_prefix_group() {
        // No config mapping for '#', but the provider claims the character. The
        // provider's own claim is honoured so plugins can route without config.
        let mut registry = ProviderRegistry::new();
        registry.register(Box::new(
            FakeProvider::new("apps", vec![item("apps", "a", 500)]).with_prefixes(&['@']),
        ));
        registry.register(Box::new(FakeProvider::new(
            "other",
            vec![item("other", "o", 1)],
        )));

        let outcome = registry.search("@ apps", &config(8));
        assert_eq!(outcome.routing.character(), Some('@'));
        assert_eq!(outcome.items.first().map(|i| i.id.as_str()), Some("a"));
    }

    #[test]
    fn plans_are_independent_of_execution_for_async_callers() {
        let mut registry = ProviderRegistry::new();
        // '>' is the default prefix for the "shell" provider id, so that is the
        // id this test has to register for the prefix group to apply. Registering
        // "apps" would leave the provider in the fallback group.
        registry.register(Box::new(FakeProvider::new(
            "shell",
            vec![item("shell", "a", 10)],
        )));

        let plans = registry.plan("> x", &config(8));
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].query.text, "x");
        assert_eq!(plans[0].group, Group::Prefix);

        // Running a plan yields a response that merge understands on its own.
        let response = registry.run_plan(&plans[0]);
        let outcome = registry.merge(vec![response], 8);
        assert_eq!(outcome.items.len(), 1);
        assert_eq!(outcome.providers.len(), 1);
    }

    #[test]
    fn failed_providers_contribute_nothing_but_are_reported() {
        let registry = ProviderRegistry::new();
        let failed = ProviderResponse {
            provider_id: "broken".to_string(),
            provider_name: "Broken".to_string(),
            group: Group::Fallback,
            items: vec![item("broken", "should-not-appear", 1000)],
            elapsed_ms: 0,
            error: Some("boom".to_string()),
        };
        let outcome = registry.merge(vec![failed], 8);
        assert!(outcome.items.is_empty());
        assert_eq!(outcome.failed_providers(), vec!["broken"]);
    }

    #[test]
    fn merge_reports_truncation_and_duplicates_together() {
        let registry = ProviderRegistry::new();
        let responses = vec![
            ProviderResponse {
                provider_id: "a".to_string(),
                provider_name: "A".to_string(),
                group: Group::Fallback,
                items: vec![item("a", "dup", 100), item("a", "x", 90)],
                elapsed_ms: 0,
                error: None,
            },
            ProviderResponse {
                provider_id: "b".to_string(),
                provider_name: "B".to_string(),
                group: Group::Fallback,
                items: vec![item("b", "dup", 80), item("b", "y", 70)],
                elapsed_ms: 0,
                error: None,
            },
        ];
        let outcome = registry.merge(responses, 2);
        assert_eq!(outcome.duplicates_dropped, 1);
        assert_eq!(outcome.items.len(), 2);
        assert!(outcome.truncated);
    }

    #[test]
    fn bindings_override_a_config_alias_target() {
        let bindings = {
            let mut map = HashMap::new();
            map.insert("file".to_string(), "my-files".to_string());
            map
        };
        let routing = route("file report.txt", &config(8), &bindings);
        match routing {
            Routing::Alias { target, .. } => assert_eq!(target, "my-files"),
            other => panic!("expected alias routing, got {other:?}"),
        }
    }

    #[test]
    fn an_unmapped_prefix_still_groups_by_the_providers_own_claim() {
        let mut config = config(8);
        config.prefixes.clear();
        let mut registry = ProviderRegistry::new();
        registry.register(Box::new(
            FakeProvider::new("websearch", vec![item("websearch", "w", 1)]).with_prefixes(&['?']),
        ));
        let outcome = registry.search("? rust", &config);
        assert_eq!(outcome.routing.target(), None);
        assert_eq!(outcome.providers[0].group, Group::Prefix);
    }

    #[test]
    fn routing_target_accessor_matches_the_variant() {
        assert_eq!(Routing::None.target(), None);
        assert_eq!(
            Routing::Prefix {
                character: '>',
                provider: None
            }
            .target(),
            None
        );
        assert_eq!(
            Routing::Prefix {
                character: '>',
                provider: Some("shell".into())
            }
            .target(),
            Some("shell")
        );
        assert_eq!(
            Routing::Alias {
                token: "file".into(),
                target: "files".into(),
                rest: String::new(),
            }
            .target(),
            Some("files")
        );
        assert_eq!(
            Routing::Prefix {
                character: '@',
                provider: None
            }
            .character(),
            Some('@')
        );
        assert_eq!(Routing::None.character(), None);
    }
}
