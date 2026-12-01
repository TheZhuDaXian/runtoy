//! The indexed application model.
//!
//! `AppEntry` is what the scanner produces and what the Provider searches. It is
//! deliberately plain data: no COM handles, no open files, no borrow of the
//! `windows` crate, so a snapshot can be shared across threads and cloned into
//! `Item`s without any lifetime dance.

use std::path::PathBuf;

pub use runtoy_types::Icon;

use crate::conv::{self, SearchKey};

/// Where an entry came from. Also rendered as the `Item` subtitle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AppKind {
    /// A `.lnk` / `.url` found under a Start Menu `Programs` folder.
    StartMenu,
    /// A packaged (UWP / MSIX / WinUI) app, launched by AUMID.
    Packaged,
    /// Reserved for a future desktop scan; never produced in phase one.
    ///
    /// It exists so the type stays stable when the desktop scan lands, and so
    /// `match`es over `AppKind` stay exhaustive in downstream code.
    Desktop,
}

impl AppKind {
    /// Stable lowercase tag used in ids.
    pub fn tag(self) -> &'static str {
        match self {
            AppKind::StartMenu => "start-menu",
            AppKind::Packaged => "packaged",
            AppKind::Desktop => "desktop",
        }
    }
}

/// One launchable application in the index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppEntry {
    /// Stable, unique within the index, e.g. `"start-menu:visual-studio-code"`
    /// or `"packaged:Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"`.
    pub id: String,
    /// What the user sees and what the fuzzy search scores first.
    pub display_name: String,
    /// The executable (or shortcut) that gets launched.
    ///
    /// For a packaged app this is the package's install path as reported by the
    /// package manager; it is only used as a fallback identity, because the
    /// entry is launched through its AUMID, not through this path.
    pub target: PathBuf,
    /// Arguments baked into the shortcut, if any.
    pub args: Option<String>,
    /// What to draw next to the title.
    pub icon: Icon,
    /// Application User Model Id, present exactly for packaged apps.
    pub aumid: Option<String>,
    /// Where this entry came from.
    pub kind: AppKind,
    /// Precomputed lowercase fields; keeps `search` off the heap and off disk.
    pub(crate) search: SearchKey,
}

impl AppEntry {
    /// Create an entry, precomputing the lowercase search fields.
    ///
    /// Pinyin starts empty; chain [`AppEntry::with_pinyin`] when a
    /// [`crate::PinyinIndexer`] produced one. Keeping it out of the parameter
    /// list is not cosmetic: eight positional arguments of six different types
    /// is a call site waiting to be written in the wrong order.
    pub fn new(
        id: String,
        display_name: String,
        target: PathBuf,
        args: Option<String>,
        icon: Icon,
        aumid: Option<String>,
        kind: AppKind,
    ) -> AppEntry {
        let search = SearchKey {
            display: display_name.to_lowercase(),
            target_file: conv::file_name(&target).to_lowercase(),
            pinyin: String::new(),
        };
        AppEntry {
            id,
            display_name,
            target,
            args,
            icon,
            aumid,
            kind,
            search,
        }
    }

    /// Attach the precomputed pinyin search text.
    ///
    /// Must be called before the entry is inserted into an index; the value is
    /// folded into the precomputed search key and is not re-derived later.
    pub fn with_pinyin(mut self, pinyin: impl Into<String>) -> AppEntry {
        self.search.pinyin = pinyin.into().to_lowercase();
        self
    }

    /// The precomputed lowercase fields, for the scoring module.
    pub(crate) fn search_key(&self) -> &SearchKey {
        &self.search
    }

    /// True when this entry is launched through the app activation manager.
    pub fn is_packaged(&self) -> bool {
        self.aumid.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, file: &str) -> AppEntry {
        AppEntry::new(
            "id".into(),
            name.into(),
            PathBuf::from(file),
            None,
            Icon::None,
            None,
            AppKind::StartMenu,
        )
    }

    #[test]
    fn new_precomputes_lowercase_fields() {
        let e = entry("Visual Studio Code", r"C:\Apps\Code.EXE");
        assert_eq!(e.search_key().display, "visual studio code");
        assert_eq!(e.search_key().target_file, "code.exe");
        assert_eq!(e.search_key().pinyin, "");
    }

    #[test]
    fn pinyin_is_lowercased_on_construction() {
        let e = AppEntry::new(
            "id".into(),
            "微信".into(),
            PathBuf::from(r"C:\WeChat\WeChat.exe"),
            None,
            Icon::None,
            None,
            AppKind::StartMenu,
        )
        .with_pinyin("WX");
        assert_eq!(e.search_key().pinyin, "wx");
    }

    #[test]
    fn kind_tags_are_distinct() {
        assert_ne!(AppKind::StartMenu.tag(), AppKind::Packaged.tag());
        assert_ne!(AppKind::Packaged.tag(), AppKind::Desktop.tag());
    }

    #[test]
    fn packaged_detection_follows_aumid() {
        let e = entry("Calculator", "calc.exe");
        assert!(!e.is_packaged());
        let p = AppEntry::new(
            "id2".into(),
            "Calculator".into(),
            PathBuf::from(""),
            None,
            Icon::None,
            Some("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".into()),
            AppKind::Packaged,
        );
        assert!(p.is_packaged());
    }
}
