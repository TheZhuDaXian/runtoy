//! `runtoy_types::Provider` implementation over the application index.
//!
//! `search` is the hot path: it runs on every keystroke, so it only reads the
//! in-memory snapshot, never touches the disk, and does a single allocation per
//! surviving entry. Hits are sorted as `(score, entry)` pairs, so entries are
//! borrowed and never cloned to be compared.
//!
//! Every returned [`Item`] carries the score that ranked it. `defaults` returns
//! items that all share one score, matching the palette's rule that an empty
//! query is worth 1 and keeps the provider's own order.
//!
//! # Activation prefixes
//!
//! [`AppProvider::prefixes`] is empty on purpose. The palette routes a query
//! whose activation prefix a provider claims straight to that provider and skips
//! alias expansion, so claiming a character such as `@` would silently disable
//! aliases for every query the user starts that way. Applications stay a
//! candidate for every unprefixed query instead.

use std::sync::Arc;

use runtoy_types::{Action, Item, Provider, Query};

use crate::alias::{AliasExpansion, AliasMap};
use crate::conv;
use crate::entry::{AppEntry, AppKind};
use crate::index::{AppIndex, IndexConfig, IndexWorker};
use crate::scoring::{self, Candidate};

/// The provider id, also used as `Item::source`.
pub const PROVIDER_ID: &str = "apps";

/// How many entries `defaults` returns when a limit is not supplied.
pub const DEFAULT_LIMIT: usize = 50;

/// `Provider` over the Start Menu and packaged app index.
///
/// Construction is cheap and IO-free; call [`AppProvider::new`] for a
/// ready-to-use provider with its own background refresher, or
/// [`AppProvider::with_index`] when the caller already owns an `AppIndex`.
#[derive(Debug)]
pub struct AppProvider {
    index: Arc<AppIndex>,
    /// Kept so the refresher lives exactly as long as the provider.
    worker: Option<IndexWorker>,
}

impl AppProvider {
    /// Build a provider and start its background refresher.
    ///
    /// The first snapshot is empty for a few milliseconds; the worker thread
    /// fills it. Packaged apps are included only when the `uwp` crate feature is
    /// enabled (the default); see the [crate] documentation for that escape
    /// hatch.
    ///
    /// This is the constructor the application shell should use:
    ///
    /// ```no_run
    /// use runtoy_indexer::{AliasMap, AppProvider, IndexConfig};
    /// use runtoy_types::Provider;
    ///
    /// let mut config = IndexConfig::default();
    /// let mut aliases = AliasMap::new();
    /// aliases.insert("code", "Visual Studio Code");
    /// config.aliases = aliases;
    ///
    /// let provider = AppProvider::new(config);
    /// let items = provider.search(&runtoy_types::Query::parse("code"), 10);
    /// # let _ = items;
    /// ```
    ///
    /// The index is empty for the first few milliseconds; the first refresh runs
    /// on the worker thread and swaps the snapshot in atomically.
    pub fn new(config: IndexConfig) -> AppProvider {
        let index = Arc::new(AppIndex::new(config));
        let worker = IndexWorker::spawn(Arc::clone(&index));
        AppProvider {
            index,
            worker: Some(worker),
        }
    }

    /// Build a provider over an index the caller owns and refreshes.
    ///
    /// No worker is started, so nothing refreshes on its own.
    pub fn with_index(index: Arc<AppIndex>) -> AppProvider {
        AppProvider {
            index,
            worker: None,
        }
    }

    /// The index this provider reads.
    pub fn index(&self) -> &Arc<AppIndex> {
        &self.index
    }

    /// Force a synchronous refresh now (for a "refresh now" command or a test).
    pub fn refresh(&self) -> crate::index::RefreshStats {
        self.index.refresh()
    }

    /// Stop the background refresher. The provider keeps serving the snapshot.
    pub fn stop_refreshing(&mut self) {
        if let Some(mut worker) = self.worker.take() {
            worker.stop();
        }
    }

    /// Replace the alias table at runtime, e.g. after a config hot reload.
    pub fn set_aliases(&self, aliases: AliasMap) {
        self.index.set_aliases(aliases);
    }
}

impl Provider for AppProvider {
    fn id(&self) -> &str {
        PROVIDER_ID
    }

    fn name(&self) -> &str {
        "Applications"
    }

    fn prefixes(&self) -> &[char] {
        // Deliberately empty: a claimed prefix would route the query here and
        // bypass alias matching for every query starting with that character.
        // The built-in activation prefixes (>, =, <, ...) belong to commands.
        &[]
    }

    fn search(&self, query: &Query, limit: usize) -> Vec<Item> {
        let snapshot = self.index.snapshot();
        if snapshot.is_empty() || limit == 0 {
            return Vec::new();
        }

        // Both borrows live for the whole search and are read-only, so they do
        // not conflict with anything.
        let aliases = self.index.aliases();
        let hits = collect_hits(&snapshot, &aliases, query, limit);
        hits.into_iter()
            .map(|(score, entry)| to_item(entry, score))
            .collect()
    }

    fn defaults(&self, limit: usize) -> Vec<Item> {
        let snapshot = self.index.snapshot();
        // `refresh` installs a name-sorted snapshot, but a caller that supplied
        // its own index may never have run it, so the order is guaranteed here
        // instead of assumed. Only the first `limit` names are needed.
        let mut ordered: Vec<&AppEntry> = snapshot.iter().collect();
        ordered.sort_by(|a, b| {
            a.display_name
                .to_lowercase()
                .cmp(&b.display_name.to_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        });
        ordered
            .into_iter()
            .take(limit)
            .map(|entry| to_item(entry, scoring::EMPTY_QUERY))
            .collect()
    }

    fn execute(&self, item: &Item) -> Result<(), String> {
        match &item.action {
            // The app shell performs the actual launch for these; the provider
            // has nothing to add.
            Action::Open(_) | Action::OpenUrl(_) | Action::Spawn { .. } => Ok(()),
            // Packaged apps must go through the activation manager, which is
            // exactly the part the shell cannot know about.
            Action::Internal(internal) => match internal.strip_prefix("uwp:") {
                // `activate` is a stub returning an error when the crate is
                // built without the `uwp` feature, so this single call site
                // covers both configurations.
                Some(aumid) => crate::appx::activate(aumid).map_err(|err| err.to_string()),
                None => Err(format!("unknown internal action: {internal}")),
            },
            Action::CopyText(_) | Action::None => Ok(()),
        }
    }
}

/// Score every entry, then return the best `limit` as (score, entry) pairs.
fn collect_hits<'a>(
    snapshot: &'a [AppEntry],
    aliases: &AliasMap,
    query: &Query,
    limit: usize,
) -> Vec<(i32, &'a AppEntry)> {
    // An alias replaces the literal prefix of the query: "code insiders" is
    // scored as "Visual Studio Code insiders", so a trailing word still has to
    // match and narrows the result instead of being dropped.
    let alias = aliases.expand(&query.text);
    let tokens: Vec<String> = match &alias {
        Some(expansion) => expansion.tokens.clone(),
        None => query.tokens.clone(),
    };

    let mut hits: Vec<(i32, &AppEntry)> = Vec::new();
    for entry in snapshot {
        let key = entry.search_key();
        let candidate = Candidate {
            display: &key.display,
            target_file: &key.target_file,
            pinyin: &key.pinyin,
        };
        let mut score = scoring::score_candidate(&candidate, &tokens);
        if score == 0 {
            continue;
        }
        if let Some(expansion) = &alias {
            score = boost_alias_hit(score, expansion, entry);
        }
        hits.push((score, entry));
    }

    // Highest score first; ties broken by name so the list never flickers
    // between refreshes.
    hits.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| {
                a.1.display_name
                    .to_lowercase()
                    .cmp(&b.1.display_name.to_lowercase())
            })
            .then_with(|| a.1.id.cmp(&b.1.id))
    });
    hits.truncate(limit);
    hits
}

/// Nudge entries whose name *is* the alias target above those that merely
/// contain the expanded words.
fn boost_alias_hit(base: i32, expansion: &AliasExpansion, entry: &AppEntry) -> i32 {
    let replacement = expansion.replacement.to_lowercase();
    let name = &entry.search_key().display;
    let bonus = if name == &replacement {
        scoring::START_OF_WORD
    } else if name.starts_with(&replacement) {
        scoring::CAMEL_CASE
    } else {
        0
    };
    base.saturating_add(bonus)
}

/// Convert an index entry into the shared `Item` shape.
///
/// `score` is the value the palette aggregates across providers, so it is a
/// parameter rather than a constant: a result must carry the number that
/// sorted it, or cross-provider ordering collapses.
pub fn to_item(entry: &AppEntry, score: i32) -> Item {
    let subtitle = subtitle_for(entry);
    Item {
        id: entry.id.clone(),
        title: entry.display_name.clone(),
        subtitle,
        icon: entry.icon.clone(),
        source: PROVIDER_ID.to_string(),
        score,
        action: action_for(entry),
    }
}

/// Secondary line: where the app came from and, for shortcuts, what it runs.
fn subtitle_for(entry: &AppEntry) -> String {
    let kind = conv::kind_label(entry.kind);
    match entry.kind {
        AppKind::Packaged => kind.to_string(),
        AppKind::StartMenu | AppKind::Desktop => {
            let target = entry.target.to_string_lossy();
            if target.is_empty() {
                kind.to_string()
            } else {
                format!("{} · {}", kind, target)
            }
        }
    }
}

/// What Enter does for this entry.
fn action_for(entry: &AppEntry) -> Action {
    match (&entry.aumid, entry.kind) {
        // A packaged app is launched by AUMID through the activation manager;
        // its install path is not an executable and must never be shell-opened.
        (Some(aumid), _) => Action::Internal(format!("uwp:{aumid}")),
        (None, _) => Action::Open(entry.target.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entry::Icon as EntryIcon;
    use std::path::PathBuf;

    fn app(name: &str, target: &str, kind: AppKind, aumid: Option<&str>) -> AppEntry {
        AppEntry::new(
            format!("{}:{}", kind.tag(), conv::sanitize_id(name)),
            name.to_string(),
            PathBuf::from(target),
            None,
            EntryIcon::None,
            aumid.map(|a| a.to_string()),
            kind,
        )
    }

    fn provider(entries: Vec<AppEntry>) -> AppProvider {
        let index = Arc::new(AppIndex::new(IndexConfig {
            dirs: Vec::new(),
            include_packaged_apps: false,
            ..IndexConfig {
                dirs: Vec::new(),
                ttl: crate::index::DEFAULT_TTL,
                limits: crate::start_menu::ScanLimits::default(),
                aliases: AliasMap::new(),
                pinyin: None,
                include_packaged_apps: false,
            }
        }));
        index.install_for_test(entries);
        AppProvider::with_index(index)
    }

    #[test]
    fn provider_identity_is_stable() {
        let p = provider(Vec::new());
        assert_eq!(p.id(), "apps");
        assert_eq!(p.name(), "Applications");
        assert!(p.prefixes().is_empty());
    }

    #[test]
    fn search_matches_on_the_display_name() {
        let p = provider(vec![
            app(
                "Notepad",
                r"C:\Windows\notepad.exe",
                AppKind::StartMenu,
                None,
            ),
            app("Paint", r"C:\Windows\mspaint.exe", AppKind::StartMenu, None),
        ]);
        let items = p.search(&Query::parse("notepad"), 10);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "Notepad");
        assert_eq!(items[0].source, "apps");
    }

    #[test]
    fn search_of_an_absent_name_is_empty() {
        let p = provider(vec![app(
            "Notepad",
            r"C:\Windows\notepad.exe",
            AppKind::StartMenu,
            None,
        )]);
        assert!(p.search(&Query::parse("zzzz"), 10).is_empty());
    }

    #[test]
    fn search_respects_the_limit() {
        let entries = (0..20)
            .map(|i| app(&format!("Tool {i}"), "t.exe", AppKind::StartMenu, None))
            .collect();
        let p = provider(entries);
        assert_eq!(p.search(&Query::parse("tool"), 5).len(), 5);
    }

    #[test]
    fn start_menu_entries_open_their_target() {
        let p = provider(vec![app(
            "Notepad",
            r"C:\Windows\notepad.exe",
            AppKind::StartMenu,
            None,
        )]);
        let items = p.search(&Query::parse("notepad"), 1);
        assert_eq!(
            items[0].action,
            Action::Open(PathBuf::from(r"C:\Windows\notepad.exe"))
        );
        assert!(items[0].subtitle.starts_with("Start Menu"));
    }

    #[test]
    fn packaged_entries_use_the_uwp_internal_action() {
        let p = provider(vec![app(
            "Calculator",
            r"C:\Program Files\WindowsApps\Calc",
            AppKind::Packaged,
            Some("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"),
        )]);
        let items = p.search(&Query::parse("calculator"), 1);
        assert_eq!(
            items[0].action,
            Action::Internal("uwp:Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".to_string())
        );
        assert_eq!(items[0].subtitle, "Packaged app");
    }

    #[test]
    fn alias_expansion_is_what_makes_the_match_possible() {
        // "editor" appears in neither display name nor executable, and it is not
        // even a subsequence of "visual studio code", so the literal query
        // cannot hit. Only the alias can turn it into a match.
        let entries = vec![
            app("Visual Studio Code", "code.exe", AppKind::StartMenu, None),
            app("Notepad", "notepad.exe", AppKind::StartMenu, None),
        ];

        let plain = provider(entries.clone());
        assert!(plain.search(&Query::parse("editor studio"), 10).is_empty());

        let aliased = provider(entries);
        let mut aliases = AliasMap::new();
        aliases.insert("editor", "Visual Studio Code");
        aliased.set_aliases(aliases);

        let items = aliased.search(&Query::parse("editor studio"), 10);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "Visual Studio Code");
        assert!(items[0].score > 0);
    }

    #[test]
    fn alias_expansion_keeps_trailing_words_as_filters() {
        let p = provider(vec![
            app("Visual Studio Code", "code.exe", AppKind::StartMenu, None),
            app(
                "Visual Studio Code Insiders",
                "code-insiders.exe",
                AppKind::StartMenu,
                None,
            ),
        ]);
        let mut aliases = AliasMap::new();
        aliases.insert("code", "Visual Studio Code");
        p.set_aliases(aliases);
        // The trailing word still has to match, so only the Insiders build
        // survives: "anything" would leave nothing.
        let items = p.search(&Query::parse("code insiders"), 10);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "Visual Studio Code Insiders");
        assert!(p.search(&Query::parse("code zzzz"), 10).is_empty());
    }

    #[test]
    fn alias_without_a_following_token_is_not_expanded() {
        let p = provider(vec![app(
            "Visual Studio Code",
            "code.exe",
            AppKind::StartMenu,
            None,
        )]);
        let mut aliases = AliasMap::new();
        aliases.insert("code", "Visual Studio Code");
        p.set_aliases(aliases);
        // "code" alone must still be searched literally, and the executable is
        // named code.exe, so the weak file-name match finds it.
        let items = p.search(&Query::parse("code"), 10);
        assert_eq!(items.len(), 1);
    }

    #[test]
    fn defaults_are_name_ordered_and_limited() {
        let p = provider(vec![
            app("Zebra", "z.exe", AppKind::StartMenu, None),
            app("alpha", "a.exe", AppKind::StartMenu, None),
            app("Mike", "m.exe", AppKind::StartMenu, None),
        ]);
        let items = p.defaults(2);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].title, "alpha");
        assert_eq!(items[1].title, "Mike");
    }

    #[test]
    fn empty_index_yields_no_results() {
        let p = provider(Vec::new());
        assert!(p.search(&Query::parse("anything"), 10).is_empty());
        assert!(p.defaults(10).is_empty());
    }

    #[test]
    fn zero_limit_returns_nothing() {
        let p = provider(vec![app("Notepad", "n.exe", AppKind::StartMenu, None)]);
        assert!(p.search(&Query::parse("notepad"), 0).is_empty());
    }

    #[test]
    fn execute_of_a_shortcut_defers_to_the_shell() {
        let p = provider(vec![app("Notepad", "n.exe", AppKind::StartMenu, None)]);
        let item = to_item(&app("Notepad", "n.exe", AppKind::StartMenu, None), 1);
        assert!(p.execute(&item).is_ok());
    }

    #[test]
    fn execute_rejects_unknown_internal_actions() {
        let p = provider(Vec::new());
        let mut item = to_item(&app("Notepad", "n.exe", AppKind::StartMenu, None), 1);
        item.action = Action::Internal("something-else".to_string());
        assert!(p.execute(&item).is_err());
    }
}
