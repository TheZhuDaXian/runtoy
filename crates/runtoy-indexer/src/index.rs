//! The in-memory application index and its background refresher.
//!
//! # Shape
//!
//! `AppIndex` owns an `ArcSwap` of `Vec<AppEntry>`. Readers - above all
//! `AppProvider::search` - do one atomic load and get an `Arc` they can walk
//! without any lock, so a refresh never blocks a keystroke and an interrupt in
//! the middle of a refresh can never expose a half-built vector.
//!
//! # Threading
//!
//! Construction does **no IO**: an empty snapshot is installed immediately, so
//! the application shell can create the index on the UI thread and start
//! painting. Real data arrives when `IndexWorker` runs its first refresh on a
//! background thread.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use arc_swap::ArcSwap;

use crate::alias::AliasMap;
use crate::appx;
use crate::entry::{AppEntry, AppKind, Icon};
use crate::pinyin::SharedPinyinIndexer;
use crate::start_menu::{self, ScanLimits};

/// How long the index stays valid before the worker rebuilds it.
pub const DEFAULT_TTL: Duration = Duration::from_secs(300);

/// Glyph drawn for a packaged app, whose logo would otherwise need extra WinRT
/// calls; Segoe MDL2 Assets "AllApps".
const PACKAGED_APP_GLYPH: char = '\u{E71D}';

/// Everything the indexer needs to know.
///
/// `aliases` is the *initial* alias table; use `AppIndex::set_aliases` to
/// change it at runtime (a config hot reload), and `AppIndex::aliases` to read
/// the live one. The remaining fields are fixed for the lifetime of the index.
#[derive(Clone)]
pub struct IndexConfig {
    /// Start Menu directories to scan. Defaults to the two real ones.
    pub dirs: Vec<PathBuf>,
    /// How long a snapshot stays valid.
    pub ttl: Duration,
    /// Scan bounds.
    pub limits: ScanLimits,
    /// Initial alias table.
    pub aliases: AliasMap,
    /// Optional pinyin transliterator; `None` disables pinyin matching.
    pub pinyin: Option<SharedPinyinIndexer>,
    /// Set to `false` to index Start Menu shortcuts only.
    pub include_packaged_apps: bool,
}

impl std::fmt::Debug for IndexConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The pinyin indexer is a trait object with no Debug bound; report
        // whether one is configured instead of printing it.
        f.debug_struct("IndexConfig")
            .field("dirs", &self.dirs)
            .field("ttl", &self.ttl)
            .field("limits", &self.limits)
            .field("aliases", &self.aliases)
            .field("pinyin", &self.pinyin.is_some())
            .field("include_packaged_apps", &self.include_packaged_apps)
            .finish()
    }
}

impl Default for IndexConfig {
    fn default() -> IndexConfig {
        IndexConfig {
            dirs: start_menu::defaults(),
            ttl: DEFAULT_TTL,
            limits: ScanLimits::default(),
            aliases: AliasMap::new(),
            pinyin: None,
            include_packaged_apps: true,
        }
    }
}

/// What one refresh produced. Logged, and returned to callers that force a
/// refresh (tests, a "refresh now" command).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RefreshStats {
    /// Entries currently in the snapshot.
    pub apps: usize,
    /// Entries that came from the package manager.
    pub packaged: usize,
    /// How long the refresh took.
    pub elapsed: Duration,
    /// Monotonic snapshot counter, incremented on every successful refresh.
    pub generation: u64,
}

/// The shared, queryable application index.
#[derive(Debug)]
pub struct AppIndex {
    snapshot: ArcSwap<Vec<AppEntry>>,
    aliases: ArcSwap<AliasMap>,
    config: IndexConfig,
    generation: AtomicU64,
}

impl AppIndex {
    /// Create an index with an empty snapshot.
    ///
    /// Cheap and IO-free by design: the caller may be the UI thread. Use
    /// [`IndexWorker::spawn`] to fill it.
    pub fn new(config: IndexConfig) -> AppIndex {
        let aliases = config.aliases.clone();
        AppIndex {
            snapshot: ArcSwap::from_pointee(Vec::new()),
            aliases: ArcSwap::from_pointee(aliases),
            config,
            generation: AtomicU64::new(0),
        }
    }

    /// The current snapshot. One atomic load; never blocks, never fails.
    pub fn snapshot(&self) -> Arc<Vec<AppEntry>> {
        self.snapshot.load_full()
    }

    /// Number of entries currently indexed.
    pub fn len(&self) -> usize {
        self.snapshot.load().len()
    }

    /// True when nothing has been indexed yet (or everything failed).
    pub fn is_empty(&self) -> bool {
        self.snapshot.load().is_empty()
    }

    /// The live alias table, as installed by [`set_aliases`](Self::set_aliases).
    ///
    /// Returns an owned `Arc` rather than a guard: the search path holds the
    /// table only for the duration of one query, and paying one atomic
    /// increment to keep the type trivial is the right trade.
    pub fn aliases(&self) -> Arc<AliasMap> {
        self.aliases.load_full()
    }

    /// Replace the alias table without a full refresh.
    ///
    /// Safe to call from any thread and safe to call while a refresh runs: the
    /// new table is visible to the next query, and the next refresh will also
    /// pick it up when precomputing pinyin.
    pub fn set_aliases(&self, aliases: AliasMap) {
        tracing::debug!(count = aliases.len(), "alias table replaced");
        self.aliases.store(Arc::new(aliases));
    }

    /// Read-only access to the fixed configuration.
    pub fn config(&self) -> &IndexConfig {
        &self.config
    }

    /// The snapshot generation, starting at 0 before the first refresh.
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    /// Rebuild the snapshot synchronously on the calling thread.
    ///
    /// This is the single code path used by both the worker thread and callers
    /// that want a fresh index right now. It never returns an error: a directory
    /// that cannot be read, a shortcut that cannot be parsed and an unavailable
    /// package manager each cost entries, not the snapshot.
    pub fn refresh(&self) -> RefreshStats {
        let started = Instant::now();
        let aliases = self.aliases.load_full();

        let mut entries = start_menu::scan(
            &self.config.dirs,
            self.config.limits,
            aliases.as_ref(),
            self.config.pinyin.as_ref(),
        );
        let shortcut_count = entries.len();

        let mut packaged = 0usize;
        // `enumerate` degrades internally and returns whatever it managed to
        // read, so there is no error branch: a machine with no usable package
        // manager - or a build compiled without the `uwp` feature, where the
        // function is a stub - simply contributes nothing here, and the Start
        // Menu entries still make a complete index.
        if self.config.include_packaged_apps {
            for app in appx::enumerate() {
                entries.push(packaged_entry(app, self.config.pinyin.as_ref()));
                packaged += 1;
            }
        }

        // Deterministic order for `defaults` and for stable de-duplication;
        // `search` re-sorts by score anyway.
        entries.sort_by(|a, b| {
            a.display_name
                .to_lowercase()
                .cmp(&b.display_name.to_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        });
        dedupe_by_id(&mut entries);

        let total = entries.len();
        let generation = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        self.snapshot.store(Arc::new(entries));

        let stats = RefreshStats {
            apps: total,
            packaged,
            elapsed: started.elapsed(),
            generation,
        };
        tracing::info!(
            apps = stats.apps,
            packaged = stats.packaged,
            shortcuts = shortcut_count,
            elapsed_ms = u64::try_from(stats.elapsed.as_millis()).unwrap_or(u64::MAX),
            generation = stats.generation,
            "application index refreshed"
        );
        stats
    }
}

#[cfg(test)]
impl AppIndex {
    /// Install a prepared snapshot without scanning anything.
    ///
    /// Test-only: production code always goes through [`AppIndex::refresh`] so
    /// that sorting, de-duplication and logging stay on one path.
    pub(crate) fn install_for_test(&self, entries: Vec<AppEntry>) {
        self.snapshot.store(Arc::new(entries));
        self.generation.fetch_add(1, Ordering::AcqRel);
    }
}

/// Turn one packaged app into an index entry.
fn packaged_entry(app: appx::PackagedApp, pinyin: Option<&SharedPinyinIndexer>) -> AppEntry {
    let pinyin_text = match pinyin {
        Some(indexer) => crate::pinyin::call_safely(indexer.as_ref(), &app.display_name),
        None => String::new(),
    };
    AppEntry::new(
        format!("{}:{}", AppKind::Packaged.tag(), app.aumid),
        app.display_name,
        app.install_path,
        None,
        Icon::Glyph(PACKAGED_APP_GLYPH.to_string()),
        Some(app.aumid),
        AppKind::Packaged,
    )
    .with_pinyin(pinyin_text)
}

/// Drop entries that share an id, keeping the first under the sorted order.
fn dedupe_by_id(entries: &mut Vec<AppEntry>) {
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    entries.retain(|entry| seen.insert(entry.id.clone()));
}

/// Drives periodic refreshes on a background thread.
///
/// Dropping the worker stops the thread and joins it, so the index is never
/// mutated after the owner is gone. The stop is caught by a condition variable
/// rather than a polling loop, so shutting down is immediate even with a long
/// TTL.
#[derive(Debug)]
pub struct IndexWorker {
    index: Arc<AppIndex>,
    stop: Arc<(Mutex<bool>, Condvar)>,
    handle: Option<JoinHandle<()>>,
}

impl IndexWorker {
    /// Start refreshing `index` in the background.
    ///
    /// The first refresh happens immediately; later refreshes follow
    /// `index.config().ttl`. Errors never kill the thread: a failed refresh is
    /// logged and the previous snapshot keeps serving queries.
    pub fn spawn(index: Arc<AppIndex>) -> IndexWorker {
        let stop = Arc::new((Mutex::new(false), Condvar::new()));
        let thread_stop = Arc::clone(&stop);
        let thread_index = Arc::clone(&index);
        let handle = std::thread::Builder::new()
            .name("runtoy-indexer".to_string())
            .spawn(move || run_worker(thread_index, thread_stop));

        match handle {
            Ok(handle) => {
                tracing::debug!("index worker started");
                IndexWorker {
                    index,
                    stop,
                    handle: Some(handle),
                }
            }
            Err(err) => {
                // The index still works, it just will not refresh on its own.
                tracing::warn!(
                    error = %err,
                    "cannot spawn the index worker; refresh will be manual"
                );
                IndexWorker {
                    index,
                    stop,
                    handle: None,
                }
            }
        }
    }

    /// The index this worker refreshes.
    pub fn index(&self) -> &Arc<AppIndex> {
        &self.index
    }

    /// Stop refreshing and join the thread. Idempotent.
    pub fn stop(&mut self) {
        {
            let (lock, cvar) = &*self.stop;
            // A poisoned mutex here would mean the worker panicked while holding
            // it, which it cannot do: the guard is only ever taken to read or
            // write one bool. Recovering the value keeps stop() total.
            let mut stopped = lock.lock().unwrap_or_else(|poison| poison.into_inner());
            *stopped = true;
            cvar.notify_all();
        }
        if let Some(handle) = self.handle.take() {
            if handle.join().is_err() {
                tracing::warn!("index worker thread panicked while shutting down");
            }
        }
    }
}

impl Drop for IndexWorker {
    fn drop(&mut self) {
        self.stop();
    }
}

fn run_worker(index: Arc<AppIndex>, stop: Arc<(Mutex<bool>, Condvar)>) {
    let ttl = index.config().ttl;
    loop {
        index.refresh();

        let (lock, cvar) = &*stop;
        let stopped = lock.lock().unwrap_or_else(|poison| poison.into_inner());
        if *stopped {
            return;
        }
        let (stopped, _timeout) = match cvar.wait_timeout(stopped, ttl) {
            Ok(result) => result,
            Err(poison) => poison.into_inner(),
        };
        if *stopped {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, name: &str) -> AppEntry {
        AppEntry::new(
            id.to_string(),
            name.to_string(),
            PathBuf::from("t.exe"),
            None,
            Icon::None,
            None,
            AppKind::StartMenu,
        )
    }

    fn empty_config() -> IndexConfig {
        IndexConfig {
            dirs: Vec::new(),
            ttl: Duration::from_millis(50),
            limits: ScanLimits::default(),
            aliases: AliasMap::new(),
            pinyin: None,
            // Keeps the unit test away from the package manager.
            include_packaged_apps: false,
        }
    }

    #[test]
    fn new_index_is_empty_and_io_free() {
        let index = AppIndex::new(empty_config());
        assert!(index.is_empty());
        assert_eq!(index.len(), 0);
        assert_eq!(index.generation(), 0);
    }

    #[test]
    fn refresh_installs_a_snapshot_and_bumps_generation() {
        let index = AppIndex::new(empty_config());
        let stats = index.refresh();
        assert_eq!(stats.generation, 1);
        assert_eq!(stats.apps, 0);
        assert_eq!(index.generation(), 1);
        assert!(index.snapshot().is_empty());
    }

    #[test]
    fn snapshot_is_shared_not_copied() {
        let index = AppIndex::new(empty_config());
        index.refresh();
        let first = index.snapshot();
        let second = index.snapshot();
        assert!(Arc::ptr_eq(&first, &second));
    }

    #[test]
    fn set_aliases_is_visible_to_later_reads() {
        let index = AppIndex::new(empty_config());
        assert!(index.aliases().is_empty());
        let mut aliases = AliasMap::new();
        aliases.insert("code", "Visual Studio Code");
        index.set_aliases(aliases);
        assert_eq!(index.aliases().len(), 1);
        assert!(index.aliases().expand("code now").is_some());
    }

    #[test]
    fn dedupe_keeps_the_first_entry_per_id() {
        let mut entries = vec![
            entry("a", "Alpha"),
            entry("a", "Alpha again"),
            entry("b", "Beta"),
        ];
        dedupe_by_id(&mut entries);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].display_name, "Alpha");
    }

    /// Poll until the worker has installed its first snapshot.
    ///
    /// The wait is generous and the polling is bounded, so a loaded CI machine
    /// cannot turn this into a flaky failure.
    fn wait_for_first_refresh(index: &AppIndex) -> u64 {
        for _ in 0..400 {
            let generation = index.generation();
            if generation > 0 {
                return generation;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("the index worker did not refresh within two seconds");
    }

    #[test]
    fn worker_refreshes_then_stops() {
        let index = Arc::new(AppIndex::new(empty_config()));
        let mut worker = IndexWorker::spawn(Arc::clone(&index));
        let first = wait_for_first_refresh(&index);
        assert!(first >= 1);

        worker.stop();
        let after_stop = index.generation();
        // Well past the 50 ms TTL: a worker that ignored the stop signal would
        // have refreshed several times by now.
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(
            index.generation(),
            after_stop,
            "worker must not refresh after stop()"
        );
    }

    #[test]
    fn stop_is_idempotent() {
        let index = Arc::new(AppIndex::new(empty_config()));
        let mut worker = IndexWorker::spawn(Arc::clone(&index));
        worker.stop();
        worker.stop();
        assert!(worker.index().generation() >= 1);
    }

    #[test]
    fn dropping_the_worker_stops_it() {
        let index = Arc::new(AppIndex::new(empty_config()));
        {
            let _worker = IndexWorker::spawn(Arc::clone(&index));
            wait_for_first_refresh(&index);
        }
        let after_drop = index.generation();
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(
            index.generation(),
            after_drop,
            "dropping the worker must stop the refresher"
        );
    }
}
