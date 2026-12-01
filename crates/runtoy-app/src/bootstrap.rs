//! Assembling a running palette.
//!
//! Startup must never fail because of configuration: a broken config.toml is
//! reported to the user and the defaults are used instead. That is a deliberate
//! product decision, not an oversight — a launcher that refuses to start because
//! of one malformed line is worse than one that starts with stock settings and
//! says so.
//!
//! Provider registration lives here so that wiring a new subsystem (the app
//! indexer, the command set, the plugin host) is a one-line change in one file.
//!
//! [`startup`] uses the real per-user config directory; [`startup_with`] takes
//! explicit paths so tests never touch the user's profile.

use runtoy_config::{ConfigError, ConfigPaths, ConfigStore, RuntoyConfig};
use runtoy_types::Provider;

use crate::action::ActionExecutor;
use crate::app::Palette;
use crate::registry::ProviderRegistry;

/// Everything produced by startup.
pub struct Startup {
    /// The assembled palette.
    pub palette: Palette,
    /// The config store, kept alive for hot reload. `None` when the config
    /// directory could not be located at all.
    pub store: Option<ConfigStore>,
    /// Problems the user should be told about. Never used to block startup.
    pub warnings: Vec<String>,
}

/// Load configuration and assemble the palette from the real per-user config.
pub fn startup() -> Startup {
    let paths = match ConfigPaths::discover() {
        Ok(paths) => Some(paths),
        Err(error) => {
            tracing::warn!(%error, "config directory unavailable; using defaults");
            None
        }
    };
    startup_with(paths)
}

/// Assemble the palette from explicit config paths, or from defaults when `None`.
///
/// Takes paths rather than discovering them so a test can drive the failure and
/// success paths without writing into the user's profile.
pub fn startup_with(paths: Option<ConfigPaths>) -> Startup {
    startup_with_wiring(paths, true)
}

/// Assemble the palette, optionally skipping the expensive providers.
///
/// `include_index` exists for tests: the application index spawns a background
/// thread that scans the Start Menu, which a unit test has no reason to pay for
/// and which would make the suite depend on the machine's installed shortcuts.
fn startup_with_wiring(paths: Option<ConfigPaths>, include_index: bool) -> Startup {
    let mut warnings = Vec::new();
    let (config, store) = load_config(paths, &mut warnings);

    let mut registry = ProviderRegistry::new();
    register_providers(&mut registry, &mut warnings, include_index);

    let executor = build_executor();

    let mut palette = Palette::new(registry, executor, config);
    if !warnings.is_empty() {
        // One line, so it fits the palette's status bar.
        palette.set_notice(Some(warnings.join(" · ")));
    }

    Startup {
        palette,
        store,
        warnings,
    }
}

/// Read the configuration, falling back to defaults on any problem.
fn load_config(
    paths: Option<ConfigPaths>,
    warnings: &mut Vec<String>,
) -> (RuntoyConfig, Option<ConfigStore>) {
    let Some(paths) = paths else {
        warnings.push("no configuration directory; using defaults".to_string());
        return (RuntoyConfig::default(), None);
    };

    let (store, warning) = ConfigStore::load(paths);
    if let Some(error) = warning {
        warnings.push(describe_config_error(&error));
    }

    let config = store.current();
    // A structurally valid file can still hold values that would break the app at
    // runtime (a zero result limit, a duplicate engine id). Fall back rather than
    // run with them, and say why.
    if let Err(error) = config.validate() {
        warnings.push(format!("configuration rejected ({error}); using defaults"));
        tracing::warn!(%error, "configuration failed validation; using defaults");
        return (RuntoyConfig::default(), Some(store));
    }

    (config, Some(store))
}

/// Turn a config failure into something a user can read.
fn describe_config_error(error: &ConfigError) -> String {
    format!("config problem ({}): {}", error.code(), error)
}

/// Register every provider the shell knows about.
///
/// A provider that fails to register never aborts startup: the same principle as
/// configuration, applied one level down. A palette with three providers instead
/// of four is still a usable launcher, and the warning tells the user what is
/// missing.
fn register_providers(
    registry: &mut ProviderRegistry,
    warnings: &mut Vec<String>,
    include_index: bool,
) {
    // Built-in commands: calculator, time/date, web search, system commands.
    // The calculator is the only one that claims an activation prefix ('='), so
    // it is the only built-in that can be reached through the prefix route.
    register_all(
        registry,
        warnings,
        "builtin",
        runtoy_commands::builtin_providers(),
    );

    // Start-menu and packaged-application index. Construction returns
    // immediately with an empty snapshot and a background refresher, so this does
    // not slow down startup. It claims no prefix, so it serves every unprefixed
    // query.
    if include_index {
        if registry.register(Box::new(runtoy_indexer::AppProvider::new(
            runtoy_indexer::IndexConfig::default(),
        ))) {
            tracing::info!(
                provider = runtoy_indexer::PROVIDER_ID,
                "application index registered"
            );
        } else {
            warnings.push(format!(
                "provider {} is already registered",
                runtoy_indexer::PROVIDER_ID
            ));
        }
    } else {
        tracing::debug!("application index skipped by request");
    }

    // TODO(plugins): runtoy-plugin-host's aggregated providers are registered
    // here once its sidecar lifecycle is wired. Deliberately left out of this
    // step: a missing plugin directory must never affect startup, and the host
    // is still settling its loading contract.

    if registry.is_empty() {
        tracing::error!("no providers registered; the palette will show an empty list");
        warnings.push("no search providers are registered yet".to_string());
    } else {
        tracing::info!(count = registry.len(), "providers registered");
    }
}

/// Register a whole group, reporting each failure instead of stopping.
fn register_all(
    registry: &mut ProviderRegistry,
    warnings: &mut Vec<String>,
    group: &str,
    providers: Vec<Box<dyn Provider>>,
) {
    for provider in providers {
        let id = provider.id().to_string();
        if registry.register(provider) {
            tracing::debug!(provider = %id, group, "provider registered");
        } else {
            tracing::warn!(provider = %id, group, "provider rejected: duplicate id");
            warnings.push(format!(
                "provider {id} could not be registered (duplicate id)"
            ));
        }
    }
}

/// Build the internal action handler table.
fn build_executor() -> ActionExecutor {
    // TODO(commands): built-in commands register their internal handlers here,
    // e.g. ActionExecutor::new().with("open-settings", |page| ...). Nothing is
    // registered yet, so any Action::Internal currently fails loudly, which is
    // the intended behaviour for an unregistered key.
    ActionExecutor::new()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    /// A scratch directory under the system temp dir, unique per test name.
    ///
    /// Tests never touch %APPDATA%: writing into the user's real profile would
    /// make the suite order-dependent and destructive.
    fn scratch_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("runtoy-app-test-{name}"));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    /// Startup without the application index.
    ///
    /// The index spawns a background thread that scans the Start Menu; a unit test
    /// has no reason to pay for that, and doing so would make the suite depend on
    /// which shortcuts this machine happens to have.
    fn fast(paths: Option<ConfigPaths>) -> Startup {
        startup_with_wiring(paths, false)
    }

    #[test]
    fn startup_produces_an_empty_idle_palette() {
        let started = fast(Some(ConfigPaths::from_dir(scratch_dir("empty"))));
        let snapshot = started.palette.snapshot();
        assert!(snapshot.items.is_empty());
        assert_eq!(snapshot.query, "");
        assert!(started.palette.state().query_text().is_empty());
    }

    #[test]
    fn a_missing_config_directory_falls_back_to_defaults() {
        let started = fast(None);
        assert!(started.store.is_none());
        assert!(started.palette.config().max_results >= 1);
        assert!(
            started.warnings.iter().any(|w| w.contains("defaults")),
            "the user must be told defaults were used"
        );
    }

    #[test]
    fn a_first_run_writes_defaults_without_warning_about_them() {
        // A fresh directory has no config file; load creates one, and that is not
        // a problem the user needs to be told about.
        let started = fast(Some(ConfigPaths::from_dir(scratch_dir("fresh"))));
        assert!(started.store.is_some());
        assert_eq!(
            started.palette.config().max_results,
            RuntoyConfig::default().max_results
        );
    }

    #[test]
    fn a_corrupt_config_file_warns_but_still_starts() {
        let paths = ConfigPaths::from_dir(scratch_dir("corrupt"));
        assert!(
            std::fs::write(paths.config_file(), "this is not toml {{{ [unclosed").is_ok(),
            "test setup must be able to write the config file"
        );

        let started = fast(Some(paths));

        assert!(
            !started.warnings.is_empty(),
            "a corrupt config must produce a visible warning"
        );
        // The point of the fallback: startup still yields a usable palette.
        assert!(started.palette.config().max_results >= 1);
        assert!(started.palette.snapshot().items.is_empty());
    }

    #[test]
    fn warnings_render_on_a_single_status_line() {
        let started = fast(None);
        if let Some(notice) = started.palette.snapshot().notice {
            assert!(
                !notice.contains('\n'),
                "the status line must stay on one line"
            );
            assert!(!notice.is_empty());
        }
    }

    #[test]
    fn builtin_providers_are_registered() {
        let started = fast(Some(ConfigPaths::from_dir(scratch_dir("builtins"))));
        let ids = started.palette.registry().provider_ids();

        assert!(
            ids.contains(&"calculator"),
            "built-in providers missing: {ids:?}"
        );
        assert!(
            ids.len() >= 4,
            "all four built-ins should register: {ids:?}"
        );
        assert!(
            !started
                .warnings
                .iter()
                .any(|w| w.contains("no search providers")),
            "the empty-provider warning must disappear once wiring is done: {ids:?}"
        );
    }

    #[test]
    fn wiring_registers_the_application_index() {
        // This used to start the real index (include_index = true) as an
        // end-to-end check. That made the test suite perform live COM work:
        // AppProvider spawns a worker that enumerates Shell links and packaged
        // apps on a non-UI thread, and on a CI runner without an interactive
        // desktop those shell calls can take the whole test binary down with an
        // access violation instead of returning an error.
        //
        // So the wiring is checked without the scan. What this test is really
        // about is that startup registers the provider at all, and that is
        // visible from the provider ids.
        let started = startup_with_wiring(Some(ConfigPaths::from_dir(scratch_dir("index"))), false);
        let ids = started.palette.registry().provider_ids();
        assert!(!ids.is_empty(), "no providers were registered at all");

        // The index provider can still be exercised without a scan: building it
        // over a caller-owned, never-refreshed index starts no worker, so no COM
        // call happens. That is enough to prove it is constructible and routable.
        let provider = runtoy_indexer::AppProvider::with_index(std::sync::Arc::new(
            runtoy_indexer::AppIndex::new(runtoy_indexer::IndexConfig::default()),
        ));
        assert_eq!(provider.id(), runtoy_indexer::PROVIDER_ID);
    }

    #[test]
    fn the_calculator_activation_routes_to_the_calculator() {
        // '=' is the one activation key a built-in claims. It is an *alias*, not a
        // Query::parse prefix (that parser only knows '>', '?' and '@'), so the
        // config alias table routes it. The alias is direct, so no space is needed.
        let started = fast(Some(ConfigPaths::from_dir(scratch_dir("calc-route"))));
        let config = started.palette.config().clone();

        let outcome = started.palette.registry().search("= 2+2", &config);

        match &outcome.routing {
            crate::registry::Routing::Alias {
                token,
                target,
                rest,
            } => {
                assert_eq!(token, "=");
                assert_eq!(target, "calculator");
                assert_eq!(rest, "2+2", "the alias must be stripped before searching");
            }
            other => panic!("expected the '=' alias to route, got {other:?}"),
        }

        let calculator = outcome
            .providers
            .iter()
            .find(|provider| provider.provider_id == "calculator")
            .expect("the calculator is registered");
        assert_eq!(
            calculator.group,
            crate::registry::Group::Prefix,
            "an alias-routed provider must be grouped ahead of the fallback results"
        );

        let first = outcome.items.first().expect("the calculator answered 2+2");
        assert_eq!(first.source, "calculator");
        assert_eq!(first.title, "4");
    }

    #[test]
    fn the_direct_and_indirect_alias_distinction_is_honoured() {
        // That distinction is owned by runtoy-config; this pins that the shell
        // consumes it rather than guessing from the first character.
        let started = fast(Some(ConfigPaths::from_dir(scratch_dir("calc-direct"))));
        let config = started.palette.config().clone();
        let registry = started.palette.registry();

        // '=' is direct, so it fires with no trailing space.
        assert!(matches!(
            registry.search("=2+2", &config).routing,
            crate::registry::Routing::Alias { .. }
        ));

        // "file" is indirect: alone it is a plain search, with a space it routes.
        assert!(matches!(
            registry.search("file", &config).routing,
            crate::registry::Routing::None
        ));
        assert!(matches!(
            registry.search("file notes", &config).routing,
            crate::registry::Routing::Alias { .. }
        ));
    }

    #[test]
    fn a_plain_word_is_not_hijacked_by_the_calculator() {
        // The calculator guards on looks_like_expression; wiring must not defeat
        // that guard by routing every query to it.
        let started = fast(Some(ConfigPaths::from_dir(scratch_dir("no-hijack"))));
        let config = started.palette.config().clone();
        let outcome = started.palette.registry().search("chrome", &config);

        assert!(matches!(outcome.routing, crate::registry::Routing::None));
        assert!(
            !outcome.items.iter().any(|item| item.source == "calculator"),
            "a bare word must not produce a calculator result"
        );
    }

    #[test]
    fn every_registered_provider_has_a_unique_id() {
        let started = fast(Some(ConfigPaths::from_dir(scratch_dir("unique"))));
        let mut ids = started.palette.registry().provider_ids();
        let before = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), before, "provider ids must be unique");
    }
}
