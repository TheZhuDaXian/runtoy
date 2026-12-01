//! Test fixture: a real plugin binary used by runtoy-plugin-host integration tests.
//!
//! The behaviour is chosen with a command line flag so one binary can play the
//! good plugin, the silent one, the garbage one and the crashing one:
//!
//! | flag | behaviour |
//! | --- | --- |
//! | (none) | a well behaved plugin: handshake, search, defaults, execute |
//! | crash | exits with code 1 before answering the handshake |
//! | silent | never answers anything, just sleeps |
//! | garbage | answers the handshake with a line that is not JSON |
//! | missing | exits immediately without writing anything |
//! | slow | answers search after a delay longer than the host timeout |
//! | no-defaults | a well behaved plugin that does not advertise defaults |
//!
//! The mode is read from the initialize settings (settings.mode) or, as a
//! fallback for manual runs, from the first command line argument.
//!
//! It is a separate workspace on purpose: the host tests spawn it through
//! CARGO_BIN_EXE_runtoy-test-plugin, which only works because cargo builds it
//! as its own package.

use std::time::Duration;

use runtoy_plugin_sdk::{
    run, ActionJson, ExecuteOutcome, IconJson, ItemJson, PluginHandler, QueryJson,
};

/// The misbehaviour selected on the command line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Well behaved.
    Good,
    /// Exit before the handshake completes.
    Crash,
    /// Never write anything.
    Silent,
    /// Write a non-JSON line instead of a handshake result.
    Garbage,
    /// Exit without writing anything.
    Missing,
    /// Sleep past the search timeout.
    Slow,
    /// Well behaved but without the defaults capability.
    NoDefaults,
}

impl Mode {
    /// Map a mode name to a mode.
    fn from_name(name: Option<&str>) -> Self {
        match name {
            Some("crash") => Self::Crash,
            Some("silent") => Self::Silent,
            Some("garbage") => Self::Garbage,
            Some("missing") => Self::Missing,
            Some("slow") => Self::Slow,
            Some("no-defaults") => Self::NoDefaults,
            _ => Self::Good,
        }
    }

    /// The mode requested on the command line, if any.
    fn from_args() -> Option<Self> {
        std::env::args().nth(1).map(|arg| Self::from_name(Some(&arg)))
    }
}

/// The fixture plugin.
struct TestPlugin {
    mode: Mode,
}

impl TestPlugin {
    /// Pick the mode from the settings the host sends in the handshake.
    ///
    /// Reading it there (rather than from argv) is what lets the host tests use
    /// a plain PluginSpec: the protocol has no command line.
    fn mode_from_settings(params: &runtoy_plugin_sdk::InitializeParams) -> Option<Mode> {
        params
            .settings
            .get("mode")
            .and_then(|value| value.as_str())
            .map(|name| Mode::from_name(Some(name)))
    }
}

impl PluginHandler for TestPlugin {
    fn id(&self) -> &str {
        "test-plugin"
    }

    fn name(&self) -> &str {
        "Test Plugin"
    }

    fn version(&self) -> &str {
        "0.1.0"
    }

    fn prefixes(&self) -> Vec<String> {
        vec!["t".to_string()]
    }

    fn supports_defaults(&self) -> bool {
        self.mode != Mode::NoDefaults
    }

    fn search(&self, query: &QueryJson, limit: usize) -> Vec<ItemJson> {
        if self.mode == Mode::Slow {
            std::thread::sleep(Duration::from_millis(1500));
        }
        (0..limit.min(3))
            .map(|index| {
                ItemJson::new(
                    format!("test:{index}"),
                    format!("{} {}", query.text, index),
                    ActionJson::CopyText(query.text.clone()),
                )
                .with_icon(IconJson::Glyph("\u{e8bd}".to_string()))
                .with_score(100 - index as i32)
            })
            .collect()
    }

    fn defaults(&self, limit: usize) -> Vec<ItemJson> {
        std::iter::once(ItemJson::new("test:default", "default", ActionJson::None))
            .take(limit)
            .collect()
    }

    fn execute(&self, _item: &ItemJson) -> ExecuteOutcome {
        ExecuteOutcome::Ok
    }

    fn initialize(
        &mut self,
        params: &runtoy_plugin_sdk::InitializeParams,
    ) -> Result<(), runtoy_plugin_sdk::ErrorObject> {
        runtoy_plugin_sdk::default_initialize_check(params)?;
        if let Some(mode) = TestPlugin::mode_from_settings(params) {
            self.mode = mode;
        }
        Ok(())
    }
}

fn main() -> std::process::ExitCode {
    let mode = Mode::from_args().unwrap_or(Mode::Good);
    match mode {
        Mode::Crash => {
            eprintln!("[test-plugin] crashing on purpose");
            std::process::exit(1);
        }
        Mode::Missing => std::process::ExitCode::SUCCESS,
        Mode::Silent => {
            std::thread::sleep(Duration::from_secs(30));
            std::process::ExitCode::SUCCESS
        }
        Mode::Garbage => {
            // A line that is valid UTF-8 but not a JSON-RPC message: the host
            // must ignore it, count it and eventually time out.
            println!("this is definitely not json");
            std::thread::sleep(Duration::from_secs(30));
            std::process::ExitCode::SUCCESS
        }
        Mode::Good | Mode::Slow | Mode::NoDefaults => run(TestPlugin { mode }),
    }
}
