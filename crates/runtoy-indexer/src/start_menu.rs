//! Walking the Start Menu folders and turning shortcuts into [`AppEntry`]s.
//!
//! Two directories matter on every Windows install:
//!
//! * `%ProgramData%\Microsoft\Windows\Start Menu\Programs` (all users), and
//! * `%APPDATA%\Microsoft\Windows\Start Menu\Programs` (this user).
//!
//! Both are resolved through environment variables with hard-coded fallbacks,
//! because a stripped-down process (a service, a scheduled task, a container)
//! can start without `%APPDATA%` set, and looping over an empty directory list
//! would silently produce an empty index.
//!
//! The walk is bounded on purpose: a recursive scan of a redirected or
//! junction-pointed Start Menu can otherwise run for a very long time. Beyond
//! [`ScanLimits`] the scan stops and returns what it has.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::alias::AliasMap;
use crate::conv;
use crate::entry::{AppEntry, AppKind, Icon};
use crate::pinyin::{self, SharedPinyinIndexer};
use crate::shell_link;
use crate::url_shortcut;

/// Fallback used when %ProgramData% is not set.
const FALLBACK_PROGRAM_DATA: &str = r"C:\ProgramData";

/// Sub-path shared by the machine-wide and per-user Start Menu folders.
const START_MENU_TAIL: &str = r"Microsoft\Windows\Start Menu\Programs";

/// Bounds on one scan, so a pathological directory tree cannot stall a refresh.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScanLimits {
    /// Maximum directory depth below each root.
    pub max_depth: usize,
    /// Maximum number of shortcut files considered per refresh.
    pub max_files: usize,
}

impl Default for ScanLimits {
    fn default() -> ScanLimits {
        ScanLimits {
            max_depth: 8,
            max_files: 20_000,
        }
    }
}

/// Resolve the Start Menu `Programs` directories that exist on this machine.
///
/// Directories that do not exist are dropped rather than reported as errors:
/// a missing per-user folder is normal for service accounts.
pub fn defaults() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(program_data) = env_or("ProgramData", FALLBACK_PROGRAM_DATA) {
        dirs.push(Path::new(&program_data).join(START_MENU_TAIL));
    }
    if let Some(app_data) = roaming_app_data() {
        dirs.push(Path::new(&app_data).join(START_MENU_TAIL));
    }
    dirs.retain(|dir| dir.is_dir());
    if dirs.is_empty() {
        tracing::warn!(
            "no Start Menu Programs directory found; the application index will be empty"
        );
    }
    dirs
}

/// This user's `%APPDATA%`, with a fallback for processes that start without it.
///
/// `%APPDATA%` is simply `%USERPROFILE%\AppData\Roaming`, so a service or a
/// container that stripped the environment still gets its per-user Start Menu
/// instead of silently indexing half of what the user can launch.
fn roaming_app_data() -> Option<String> {
    if let Some(app_data) = env_or("APPDATA", "") {
        return Some(app_data);
    }
    let profile = env_or("USERPROFILE", "")?;
    Some(format!(r"{profile}\AppData\Roaming"))
}

fn env_or(name: &str, fallback: &str) -> Option<String> {
    match std::env::var(name) {
        Ok(value) if !value.trim().is_empty() => Some(value),
        _ => {
            if fallback.is_empty() {
                None
            } else {
                Some(fallback.to_string())
            }
        }
    }
}

/// Scan the default Start Menu directories with default limits and no aliases.
pub fn scan_default() -> Vec<AppEntry> {
    scan(&defaults(), ScanLimits::default(), &AliasMap::new(), None)
}

/// Scan `dirs` for shortcuts and build index entries.
///
/// `aliases` supplies the user's alias table so an entry can also be found
/// under its alias; `pinyin` is the optional transliterator. Neither is
/// required for a usable index.
pub fn scan(
    dirs: &[PathBuf],
    limits: ScanLimits,
    aliases: &AliasMap,
    pinyin: Option<&SharedPinyinIndexer>,
) -> Vec<AppEntry> {
    let mut builder = EntryBuilder::new(aliases, pinyin);
    let mut seen_files: HashSet<PathBuf> = HashSet::new();
    let mut stack: Vec<(PathBuf, usize)> = dirs
        .iter()
        .filter(|dir| dir.is_dir())
        .map(|dir| (dir.clone(), 0usize))
        .collect();

    while let Some((dir, depth)) = stack.pop() {
        if depth > limits.max_depth {
            tracing::debug!(dir = %dir.display(), "start menu scan: depth limit reached");
            continue;
        }
        let read_dir = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(err) => {
                // Access denied on another account's folder is expected and must
                // not abort the whole scan.
                tracing::debug!(dir = %dir.display(), error = %err, "start menu directory skipped");
                continue;
            }
        };
        for entry in read_dir {
            let entry = match entry {
                Ok(entry) => entry,
                Err(err) => {
                    tracing::debug!(dir = %dir.display(), error = %err, "start menu entry skipped");
                    continue;
                }
            };
            let path = entry.path();
            let file_type = match entry.file_type() {
                Ok(file_type) => file_type,
                Err(_) => continue,
            };
            // file_type does not follow symlinks, so a junction point cannot
            // send the walk in circles.
            if file_type.is_dir() {
                stack.push((path, depth + 1));
                continue;
            }
            if !builder.wants(&path) {
                continue;
            }
            if builder.len() >= limits.max_files {
                tracing::warn!(
                    limit = limits.max_files,
                    "start menu scan: file limit reached, stopping"
                );
                return builder.finish();
            }
            let normalized = conv::normalize_path(&path);
            if !seen_files.insert(normalized) {
                continue;
            }
            builder.add_file(&path);
        }
    }

    builder.finish()
}

/// Accumulates entries while keeping ids and duplicate names under control.
struct EntryBuilder<'a> {
    aliases: &'a AliasMap,
    pinyin: Option<&'a SharedPinyinIndexer>,
    entries: Vec<AppEntry>,
    used_ids: HashSet<String>,
    used_targets: HashSet<PathBuf>,
}

impl<'a> EntryBuilder<'a> {
    fn new(aliases: &'a AliasMap, pinyin: Option<&'a SharedPinyinIndexer>) -> EntryBuilder<'a> {
        EntryBuilder {
            aliases,
            pinyin,
            entries: Vec::new(),
            used_ids: HashSet::new(),
            used_targets: HashSet::new(),
        }
    }

    fn len(&self) -> usize {
        self.entries.len()
    }

    /// True for the two shortcut kinds the Start Menu is made of.
    fn wants(&self, path: &Path) -> bool {
        matches!(extension(path).as_str(), "lnk" | "url")
    }

    fn add_file(&mut self, path: &Path) {
        match extension(path).as_str() {
            "lnk" => self.add_lnk(path),
            "url" => self.add_url(path),
            _ => {}
        }
    }

    fn add_lnk(&mut self, path: &Path) {
        let target = match shell_link::parse(path) {
            Ok(Some(target)) => target,
            Ok(None) => {
                tracing::debug!(path = %path.display(), "shortcut has no usable target");
                return;
            }
            Err(err) => {
                // Corruption, a denied read, a failing HRESULT: all
                // per-shortcut, none of them fatal to the scan.
                tracing::debug!(path = %path.display(), error = %err, "shortcut skipped");
                return;
            }
        };
        if target.target.as_os_str().is_empty() {
            return;
        }
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let description = target.description.clone().unwrap_or_default();
        let display_name = conv::display_name_from(&stem, &description);
        let icon = Icon::File(path.to_path_buf());
        self.add_entry(display_name, target.target, target.args, icon);
    }

    fn add_url(&mut self, path: &Path) {
        // A missing or corrupt .url only costs this one entry; the scan keeps
        // going, which is why the error is logged and dropped here.
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(err) => {
                let error = crate::error::IndexError::io(path, err);
                tracing::debug!(error = %error, "url shortcut skipped");
                return;
            }
        };
        let parsed = url_shortcut::parse_bytes(&bytes);
        if parsed.is_empty() {
            return;
        }
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        // The shortcut file itself is what gets shell-executed: that is exactly
        // how the Start Menu launches it, and it keeps the stored URL, icon and
        // working directory intact without us re-implementing any of it.
        let icon = parsed
            .icon_file
            .as_deref()
            .map(|raw| PathBuf::from(conv::expand_env_vars(raw)))
            .filter(|icon| icon.is_file())
            .map(Icon::File)
            .unwrap_or_else(|| Icon::File(path.to_path_buf()));
        self.add_entry(
            conv::display_name_from(&stem, ""),
            path.to_path_buf(),
            None,
            icon,
        );
    }

    /// Record one candidate entry, dropping exact duplicates of an earlier one.
    fn add_entry(
        &mut self,
        display_name: String,
        target: PathBuf,
        args: Option<String>,
        icon: Icon,
    ) {
        if display_name.trim().is_empty() || target.as_os_str().is_empty() {
            return;
        }
        let identity = conv::normalize_path(&target);
        let is_new_target = self.used_targets.insert(identity);
        if !is_new_target {
            // A second shortcut for the same executable is only worth keeping
            // when it carries a different label (e.g. a normal and an elevated
            // variant of the same tool).
            let duplicate = self.entries.iter().any(|existing| {
                existing.display_name.eq_ignore_ascii_case(&display_name)
                    && conv::normalize_path(&existing.target) == conv::normalize_path(&target)
            });
            if duplicate {
                return;
            }
        }

        let pinyin_text = self.collect_pinyin(&display_name);
        let id = self.unique_id(&display_name);
        let entry = AppEntry::new(
            id,
            display_name,
            target,
            args,
            icon,
            None,
            AppKind::StartMenu,
        )
        .with_pinyin(pinyin_text);
        self.entries.push(entry);
    }

    /// Ask the optional transliterator for this name and for any alias that
    /// expands to it, so an alias such as "code" keeps matching once pinyin is
    /// enabled.
    fn collect_pinyin(&self, display_name: &str) -> String {
        let Some(indexer) = self.pinyin else {
            return String::new();
        };
        let mut text = pinyin::call_safely(indexer.as_ref(), display_name);
        if let Some(alias) = self.alias_for(display_name) {
            let extra = pinyin::call_safely(indexer.as_ref(), &alias);
            text = join_search_text(text, extra);
        }
        text
    }

    /// The alias whose replacement names this app, if any.
    fn alias_for(&self, display_name: &str) -> Option<String> {
        let lower = display_name.to_lowercase();
        self.aliases
            .iter()
            .find(|entry| {
                let replacement = entry.replacement.to_lowercase();
                lower == replacement || lower.starts_with(&format!("{replacement} "))
            })
            .map(|entry| entry.name.clone())
    }

    fn unique_id(&mut self, display_name: &str) -> String {
        let base = format!(
            "{}:{}",
            AppKind::StartMenu.tag(),
            conv::sanitize_id(display_name)
        );
        let mut candidate = base.clone();
        let mut counter = 2usize;
        while !self.used_ids.insert(candidate.clone()) {
            candidate = format!("{base}-{counter}");
            counter += 1;
        }
        candidate
    }

    fn finish(self) -> Vec<AppEntry> {
        self.entries
    }
}

fn join_search_text(mut base: String, extra: String) -> String {
    if extra.is_empty() {
        return base;
    }
    if !base.is_empty() {
        base.push(' ');
    }
    base.push_str(&extra);
    base
}

fn extension(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_is_lowercased() {
        assert_eq!(extension(Path::new(r"C:\a\b.LNK")), "lnk");
        assert_eq!(extension(Path::new(r"C:\a\b.Url")), "url");
        assert_eq!(extension(Path::new(r"C:\a\b")), "");
    }

    #[test]
    fn only_shortcut_extensions_are_wanted() {
        let aliases = AliasMap::new();
        let builder = EntryBuilder::new(&aliases, None);
        assert!(builder.wants(Path::new(r"C:\a\Notepad.lnk")));
        assert!(builder.wants(Path::new(r"C:\a\Site.url")));
        assert!(!builder.wants(Path::new(r"C:\a\readme.txt")));
        assert!(!builder.wants(Path::new(r"C:\a\folder")));
    }

    #[test]
    fn ids_are_unique_and_deterministic() {
        let aliases = AliasMap::new();
        let mut builder = EntryBuilder::new(&aliases, None);
        let first = builder.unique_id("Visual Studio Code");
        let second = builder.unique_id("Visual Studio Code");
        let other = builder.unique_id("Notepad");
        assert_eq!(first, "start-menu:visual-studio-code");
        assert_eq!(second, "start-menu:visual-studio-code-2");
        assert_ne!(first, other);
        assert_eq!(builder.len(), 0);
    }

    #[test]
    fn entries_without_a_target_are_dropped() {
        let aliases = AliasMap::new();
        let mut builder = EntryBuilder::new(&aliases, None);
        builder.add_entry("Ghost".to_string(), PathBuf::new(), None, Icon::None);
        assert_eq!(builder.finish().len(), 0);
    }

    #[test]
    fn duplicate_entries_are_collapsed() {
        let aliases = AliasMap::new();
        let mut builder = EntryBuilder::new(&aliases, None);
        for _ in 0..3 {
            builder.add_entry(
                "Notepad".to_string(),
                PathBuf::from(r"C:\Windows\notepad.exe"),
                None,
                Icon::None,
            );
        }
        assert_eq!(builder.finish().len(), 1);
    }

    #[test]
    fn same_target_with_different_labels_is_kept() {
        let aliases = AliasMap::new();
        let mut builder = EntryBuilder::new(&aliases, None);
        builder.add_entry(
            "Command Prompt".to_string(),
            PathBuf::from(r"C:\Windows\System32\cmd.exe"),
            None,
            Icon::None,
        );
        builder.add_entry(
            "Command Prompt (Admin)".to_string(),
            PathBuf::from(r"C:\Windows\System32\cmd.exe"),
            None,
            Icon::None,
        );
        assert_eq!(builder.finish().len(), 2);
    }

    #[test]
    fn aliases_are_matched_against_the_display_name() {
        let mut aliases = AliasMap::new();
        aliases.insert("code", "Visual Studio Code");
        let builder = EntryBuilder::new(&aliases, None);
        assert_eq!(
            builder.alias_for("Visual Studio Code").as_deref(),
            Some("code")
        );
        assert_eq!(builder.alias_for("Notepad"), None);
    }

    #[test]
    fn scanning_a_missing_directory_yields_nothing() {
        let missing = vec![PathBuf::from(r"Z:\runtoy-does-not-exist")];
        let entries = scan(&missing, ScanLimits::default(), &AliasMap::new(), None);
        assert!(entries.is_empty());
    }

    #[test]
    fn join_search_text_avoids_leading_space() {
        assert_eq!(join_search_text(String::new(), "wx".into()), "wx");
        assert_eq!(join_search_text("微信".into(), "".into()), "微信");
        assert_eq!(join_search_text("a".into(), "b".into()), "a b");
    }

    #[test]
    fn default_limits_are_sane() {
        let limits = ScanLimits::default();
        assert!((4..=16).contains(&limits.max_depth));
        assert!(limits.max_files >= 1_000);
    }
}
