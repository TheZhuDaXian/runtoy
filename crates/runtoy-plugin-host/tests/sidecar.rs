//! End to end tests against a real plugin process.
//!
//! These are the only tests that exercise the failure matrix of protocol section
//! 15 for real: they spawn tests/fixtures/test-plugin, an actual executable, and
//! check that a plugin which is missing, crashes, stays silent or answers
//! garbage costs its own results and nothing else.
//!
//! The fixture has its own workspace root, so it is not built by cargo when this
//! package is built. Point RUNTOY_TEST_PLUGIN at the built binary to run these
//! tests; without it they skip with a log line instead of failing. CI builds the
//! plugins directory separately.
//!
//! Example (PowerShell):
//!
//! ```text
//! cargo build --release --manifest-path tests/fixtures/test-plugin/Cargo.toml
//! $env:RUNTOY_TEST_PLUGIN = "tests/fixtures/test-plugin/target/release/runtoy-test-plugin.exe"
//! cargo test -p runtoy-plugin-host --test sidecar
//! ```

use std::path::PathBuf;
use std::time::{Duration, Instant};

use runtoy_plugin_host::{
    Health, PluginError, PluginProcess, PluginSpec, RestartPolicy, Timeouts,
};
use runtoy_plugin_sdk::QueryJson;

/// Locate the fixture binary: the environment variable wins, then the default
/// build output location.
fn fixture_binary() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(path) = std::env::var_os("RUNTOY_TEST_PLUGIN") {
        candidates.push(PathBuf::from(path));
    }
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let fixture_target = manifest_dir
        .join("tests")
        .join("fixtures")
        .join("test-plugin")
        .join("target");
    for profile in ["release", "debug"] {
        candidates.push(fixture_target.join(profile).join("runtoy-test-plugin.exe"));
    }
    candidates.into_iter().find(|path| path.is_file())
}

/// Build a spec for the fixture in the requested mode, or None when it is not built.
///
/// The mode travels through the handshake settings, exactly like a real
/// plugin.toml setting would.
fn spec(mode: &str) -> Option<PluginSpec> {
    let entry = match fixture_binary() {
        Some(entry) => entry,
        None => {
            eprintln!("skipping: the runtoy-test-plugin fixture is not built");
            return None;
        }
    };
    let working_dir = entry
        .parent()
        .map(|path| path.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    let mut spec = PluginSpec::new(format!("test-{mode}"), entry, working_dir);
    spec.settings = serde_json::json!({ "mode": mode });
    Some(spec)
}

/// Timeouts trimmed for tests so a failure is fast.
fn test_timeouts() -> Timeouts {
    Timeouts {
        handshake: Duration::from_millis(1500),
        search: Duration::from_millis(300),
        execute: Duration::from_millis(500),
        shutdown_grace: Duration::from_millis(200),
    }
}

fn query() -> QueryJson {
    QueryJson {
        raw: "abc".to_string(),
        prefix: None,
        text: "abc".to_string(),
        tokens: vec!["abc".to_string()],
    }
}

#[test]
fn a_working_plugin_handshakes_searches_and_executes() {
    let spec = match spec("good") {
        Some(spec) => spec,
        None => return,
    };
    let process = PluginProcess::new(spec).with_timeouts(test_timeouts());
    assert!(process.ensure_ready().is_ok(), "a good plugin must start");
    assert!(process.is_ready());

    let handshake = match process.handshake() {
        Some(handshake) => handshake,
        None => panic!("a ready plugin must expose its handshake"),
    };
    assert_eq!(handshake.plugin_id, "test-plugin");
    assert_eq!(handshake.prefixes, vec!["t".to_string()]);

    let items = match process.search(&query(), 2) {
        Ok(items) => items,
        Err(error) => panic!("search failed: {error}"),
    };
    assert_eq!(items.len(), 2, "the limit must be honoured");
    assert_eq!(items[0].title, "abc 0");

    assert!(process.execute(&items[0]).is_ok(), "execute must succeed");

    process.shutdown();
    assert!(!process.health().running);
}

#[test]
fn a_missing_executable_is_reported_and_not_spawned() {
    let spec = PluginSpec::new("ghost", "C:/definitely/not/here/ghost.exe", "C:/definitely");
    let process = PluginProcess::new(spec).with_timeouts(test_timeouts());
    match process.ensure_ready() {
        Err(PluginError::EntryNotFound { .. }) => {}
        other => panic!("expected EntryNotFound, got {:?}", other.is_err()),
    }
    assert!(!process.is_ready());
    // A plugin that cannot exist is not retried forever.
    let _ = process.ensure_ready();
    assert!(process.health().disabled);
}

#[test]
fn a_plugin_that_crashes_before_the_handshake_fails_fast() {
    let spec = match spec("crash") {
        Some(spec) => spec,
        None => return,
    };
    let process = PluginProcess::new(spec).with_timeouts(test_timeouts());
    let started = Instant::now();
    assert!(process.ensure_ready().is_err());
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "a crashing plugin must fail fast, not eat the whole handshake budget"
    );
    assert!(!process.is_ready());
}

#[test]
fn a_silent_plugin_hits_the_handshake_timeout() {
    let spec = match spec("silent") {
        Some(spec) => spec,
        None => return,
    };
    let process = PluginProcess::new(spec).with_timeouts(test_timeouts());
    let started = Instant::now();
    assert!(process.ensure_ready().is_err());
    let elapsed = started.elapsed();
    assert!(
        elapsed >= Duration::from_millis(1000),
        "the handshake timeout must actually be waited out, took {elapsed:?}"
    );
    assert!(elapsed < Duration::from_secs(6));
    assert!(!process.is_ready());
}

#[test]
fn a_plugin_that_answers_garbage_never_becomes_ready() {
    let spec = match spec("garbage") {
        Some(spec) => spec,
        None => return,
    };
    let process = PluginProcess::new(spec).with_timeouts(test_timeouts());
    // The host drops the malformed line, so the handshake never completes.
    assert!(process.ensure_ready().is_err());
    assert!(!process.is_ready());
    assert!(process.search(&query(), 3).is_err());
}

#[test]
fn a_search_that_takes_too_long_yields_no_items_and_keeps_the_process() {
    let spec = match spec("slow") {
        Some(spec) => spec,
        None => return,
    };
    let process = PluginProcess::new(spec).with_timeouts(test_timeouts());
    if process.ensure_ready().is_err() {
        return;
    }
    let started = Instant::now();
    let result = process.search(&query(), 3);
    assert!(
        result.is_err(),
        "an over-budget search must report a timeout"
    );
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "the search timeout must fire instead of waiting for the plugin"
    );
    let health = process.health();
    assert_eq!(health.consecutive_timeouts, 1);
    assert!(!health.disabled, "a timeout must not disable the plugin");
}

#[test]
fn a_plugin_without_defaults_reports_an_unsupported_method() {
    let spec = match spec("no-defaults") {
        Some(spec) => spec,
        None => return,
    };
    let process = PluginProcess::new(spec).with_timeouts(test_timeouts());
    if process.ensure_ready().is_err() {
        return;
    }
    match process.defaults(3) {
        Err(PluginError::UnsupportedMethod { method, .. }) => assert_eq!(method, "defaults"),
        other => panic!("expected UnsupportedMethod, got {:?}", other.is_ok()),
    }
}

#[test]
fn a_plugin_that_keeps_dying_is_disabled_instead_of_retried_forever() {
    let spec = match spec("crash") {
        Some(spec) => spec,
        None => return,
    };
    let policy = RestartPolicy {
        max_restarts: 1,
        initial_backoff: Duration::from_millis(1),
        max_backoff: Duration::from_millis(2),
        ..RestartPolicy::default()
    };
    let process = PluginProcess::new(spec)
        .with_timeouts(test_timeouts())
        .with_policy(policy);
    for _ in 0..5 {
        let _ = process.ensure_ready();
    }
    let health: Health = process.health();
    assert!(!health.running);
    assert!(
        health.disabled,
        "a plugin that cannot start must eventually be disabled, got {health:?}"
    );
}
