//! plugin.toml: the optional per-directory manifest.
//!
//! A plugin directory either has a plugin.toml or does not. Without one the host
//! falls back to the directory name as the plugin id and to the single
//! executable inside the directory as the entry point; name, version and
//! prefixes then come from the handshake alone.
//!
//! Discovery never fails as a whole: a broken directory is logged and skipped so
//! one bad plugin cannot stop the others from loading.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::error::PluginError;

/// The contents of a plugin.toml, flattened out of its plugin table.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct PluginManifest {
    /// Stable id, lowercase letters digits underscore and dash.
    pub id: String,
    /// Display name; the handshake may override it.
    pub name: Option<String>,
    /// Version string; the handshake may override it.
    pub version: Option<String>,
    /// One line shown in the settings UI.
    pub description: Option<String>,
    /// Executable, relative to the plugin directory (or absolute).
    pub entry: Option<String>,
    /// Activation prefixes; each must be exactly one character.
    pub prefixes: Vec<String>,
    /// Set to false to keep a plugin installed but not loaded.
    pub enabled: bool,
    /// Passed verbatim to the plugin in the initialize request.
    pub settings: serde_json::Value,
}

impl Default for PluginManifest {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: None,
            version: None,
            description: None,
            entry: None,
            prefixes: Vec::new(),
            enabled: true,
            settings: serde_json::Value::Null,
        }
    }
}

/// The on-disk shape of plugin.toml: everything lives under a plugin table.
#[derive(Debug, Deserialize)]
struct ManifestFile {
    #[serde(default)]
    plugin: PluginManifest,
}

/// A plugin directory that resolved to a manifest plus a concrete entry path.
#[derive(Debug, Clone, PartialEq)]
pub struct DiscoveredPlugin {
    /// The directory the plugin lives in.
    pub dir: PathBuf,
    /// Merged manifest (file contents plus directory-derived defaults).
    pub manifest: PluginManifest,
    /// Path to the executable to spawn.
    pub entry: PathBuf,
}

impl PluginManifest {
    /// Parse a plugin.toml body.
    ///
    /// The path is only used for the error message.
    pub fn parse(text: &str, path: &Path) -> Result<Self, PluginError> {
        let file: ManifestFile = toml::from_str(text).map_err(|error| PluginError::Manifest {
            path: path.to_path_buf(),
            message: error.to_string(),
        })?;
        Ok(file.plugin)
    }

    /// Load plugin.toml from a file path.
    pub fn load(path: &Path) -> Result<Self, PluginError> {
        let text = std::fs::read_to_string(path).map_err(|error| PluginError::Manifest {
            path: path.to_path_buf(),
            message: error.to_string(),
        })?;
        Self::parse(&text, path)
    }

    /// The id to use before the handshake happened.
    ///
    /// Falls back to the directory name when plugin.toml did not name one.
    pub fn effective_id(&self, dir: &Path) -> String {
        if !self.id.is_empty() {
            return self.id.clone();
        }
        dir.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("plugin")
            .to_string()
    }

    /// The display name to use before the handshake happened.
    pub fn effective_name(&self, dir: &Path) -> String {
        self.name.clone().unwrap_or_else(|| self.effective_id(dir))
    }

    /// Take name, version, prefixes and (when the manifest has none) the id from
    /// the plugin's handshake.
    ///
    /// The protocol says the handshake wins for name, version and prefixes; the
    /// manifest only supplies them so the UI has something to show while the
    /// plugin is still starting.
    pub fn apply_handshake(&mut self, handshake: &runtoy_plugin_sdk::InitializeResult) {
        if self.id.is_empty() {
            self.id = handshake.plugin_id.clone();
        }
        if !handshake.name.is_empty() {
            self.name = Some(handshake.name.clone());
        }
        if !handshake.version.is_empty() {
            self.version = Some(handshake.version.clone());
        }
        if !handshake.prefixes.is_empty() {
            self.prefixes = handshake.prefixes.clone();
        }
        if self.description.is_none() {
            self.description = handshake.description.clone();
        }
    }

    /// Activation prefixes as chars.
    ///
    /// Anything that is not exactly one character is dropped, because the
    /// protocol only allows single-character prefixes.
    pub fn prefix_chars(&self) -> Vec<char> {
        let mut out = Vec::new();
        for prefix in &self.prefixes {
            let mut chars = prefix.chars();
            match (chars.next(), chars.next()) {
                (Some(single), None) => out.push(single),
                _ => tracing::warn!(%prefix, "ignoring prefix that is not one character"),
            }
        }
        out
    }
}

/// Scan a plugins directory and return every plugin that has a usable entry.
///
/// Faults are isolated: a directory with a broken manifest or without an
/// executable is logged and skipped, and the returned list is simply shorter.
pub fn discover(dir: &Path) -> Vec<DiscoveredPlugin> {
    let mut found = Vec::new();
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => {
            tracing::info!(dir = %dir.display(), %error, "plugins directory is not readable");
            return found;
        }
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        match discover_one(&path) {
            Ok(Some(plugin)) => found.push(plugin),
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(dir = %path.display(), %error, "skipping plugin directory");
            }
        }
    }

    found.sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
    found
}

/// Resolve one plugin directory.
///
/// Returns Ok(None) when the plugin is explicitly disabled in plugin.toml.
pub fn discover_one(dir: &Path) -> Result<Option<DiscoveredPlugin>, PluginError> {
    let manifest_path = dir.join("plugin.toml");
    let mut manifest = if manifest_path.is_file() {
        PluginManifest::load(&manifest_path)?
    } else {
        PluginManifest::default()
    };

    if !manifest.enabled {
        tracing::info!(dir = %dir.display(), "plugin is disabled in plugin.toml");
        return Ok(None);
    }

    let entry = match manifest.entry.as_deref() {
        Some(entry) if !entry.is_empty() => {
            let candidate = PathBuf::from(entry);
            if candidate.is_absolute() {
                candidate
            } else {
                dir.join(candidate)
            }
        }
        _ => find_single_executable(dir)?,
    };

    if !entry.is_file() {
        return Err(PluginError::EntryNotFound { path: entry });
    }

    if manifest.id.is_empty() {
        manifest.id = manifest.effective_id(dir);
    }

    Ok(Some(DiscoveredPlugin {
        dir: dir.to_path_buf(),
        manifest,
        entry,
    }))
}

/// Find the only executable in a plugin directory.
///
/// Two or more candidates is ambiguous and therefore an error rather than a
/// guess: the author should name the entry in plugin.toml.
fn find_single_executable(dir: &Path) -> Result<PathBuf, PluginError> {
    let entries = std::fs::read_dir(dir).map_err(|_| PluginError::NoEntryPoint {
        dir: dir.to_path_buf(),
    })?;
    let mut candidates: Vec<PathBuf> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() && has_extension(&path, "exe") {
            candidates.push(path);
        }
    }
    if candidates.len() > 1 {
        tracing::warn!(
            dir = %dir.display(),
            "several executables and no plugin.toml entry; skipping"
        );
        return Err(PluginError::NoEntryPoint {
            dir: dir.to_path_buf(),
        });
    }
    match candidates.pop() {
        Some(path) => Ok(path),
        None => Err(PluginError::NoEntryPoint {
            dir: dir.to_path_buf(),
        }),
    }
}

/// Case-insensitive extension comparison without allocating a String.
fn has_extension(path: &Path, wanted: &str) -> bool {
    match path.extension().and_then(|ext| ext.to_str()) {
        Some(ext) => ext.eq_ignore_ascii_case(wanted),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "
[plugin]
id = \"hello\"
name = \"Hello Plugin\"
version = \"0.1.0\"
description = \"示例插件\"
entry = \"hello-plugin.exe\"
prefixes = [\"h\"]
enabled = true

[plugin.settings]
greeting = \"你好\"
";

    #[test]
    fn parses_the_documented_manifest() {
        let manifest = match PluginManifest::parse(SAMPLE, Path::new("plugin.toml")) {
            Ok(manifest) => manifest,
            Err(error) => panic!("sample manifest failed to parse: {error}"),
        };
        assert_eq!(manifest.id, "hello");
        assert_eq!(manifest.name.as_deref(), Some("Hello Plugin"));
        assert_eq!(manifest.entry.as_deref(), Some("hello-plugin.exe"));
        assert_eq!(manifest.prefix_chars(), vec!['h']);
        assert!(manifest.enabled);
        assert_eq!(
            manifest.settings.get("greeting").and_then(|v| v.as_str()),
            Some("你好")
        );
    }

    #[test]
    fn empty_manifest_uses_defaults() {
        let manifest = match PluginManifest::parse("", Path::new("plugin.toml")) {
            Ok(manifest) => manifest,
            Err(error) => panic!("empty manifest failed to parse: {error}"),
        };
        assert!(manifest.enabled, "enabled must default to true");
        assert_eq!(manifest.effective_id(Path::new("plugins/hello")), "hello");
    }

    #[test]
    fn malformed_manifest_reports_the_path() {
        let result = PluginManifest::parse("this is not toml {{{", Path::new("bad.toml"));
        match result {
            Err(PluginError::Manifest { path, .. }) => assert_eq!(path, Path::new("bad.toml")),
            other => panic!("expected a manifest error, got {:?}", other.is_err()),
        }
    }

    #[test]
    fn prefixes_that_are_not_one_character_are_dropped() {
        let manifest = PluginManifest {
            prefixes: vec!["h".to_string(), "toolong".to_string(), String::new()],
            ..PluginManifest::default()
        };
        assert_eq!(manifest.prefix_chars(), vec!['h']);
    }

    #[test]
    fn handshake_fills_in_a_manifest_without_one() {
        let mut manifest = PluginManifest::default();
        let handshake = runtoy_plugin_sdk::InitializeResult {
            plugin_id: "hello".to_string(),
            name: "Hello Plugin".to_string(),
            version: "0.1.0".to_string(),
            prefixes: vec!["h".to_string()],
            ..runtoy_plugin_sdk::InitializeResult::default()
        };
        manifest.apply_handshake(&handshake);
        assert_eq!(manifest.id, "hello");
        assert_eq!(manifest.name.as_deref(), Some("Hello Plugin"));
        assert_eq!(manifest.prefix_chars(), vec!['h']);
    }

    #[test]
    fn handshake_overrides_the_manifest_name() {
        let mut manifest = PluginManifest {
            id: "hello".to_string(),
            name: Some("Old Name".to_string()),
            ..PluginManifest::default()
        };
        let handshake = runtoy_plugin_sdk::InitializeResult {
            plugin_id: "hello".to_string(),
            name: "New Name".to_string(),
            ..runtoy_plugin_sdk::InitializeResult::default()
        };
        manifest.apply_handshake(&handshake);
        assert_eq!(manifest.name.as_deref(), Some("New Name"));
    }

    #[test]
    fn extension_matching_is_case_insensitive() {
        assert!(has_extension(Path::new("C:/a/B.EXE"), "exe"));
        assert!(has_extension(Path::new("C:/a/b.exe"), "EXE"));
        assert!(!has_extension(Path::new("C:/a/b.dll"), "exe"));
        assert!(!has_extension(Path::new("C:/a/b"), "exe"));
    }

    #[test]
    fn discovering_a_missing_directory_yields_nothing() {
        let found = discover(Path::new("definitely/not/here/at/all"));
        assert!(found.is_empty());
    }
}
