//! Optional pinyin matching for Chinese application names.
//!
//! # Why this is an extension point and not a dependency
//!
//! PowerToys matches Chinese app names through a pinyin-enabled variant of its
//! fuzzy matcher, so typing `weixin` finds `微信`. Doing that properly needs a
//! Hanzi-to-pinyin table, which is several hundred kilobytes of data and a
//! dependency this crate refuses to take on for phase one.
//!
//! Instead the indexer asks an optional [`PinyinIndexer`] to transliterate each
//! display name once, at refresh time. Whatever the indexer returns is folded
//! into the same scoring pass as the name itself, so:
//!
//! * with no indexer configured (the default) the whole feature is a no-op,
//! * an indexer that panics on one name only loses that name's pinyin,
//! * nothing is ever fetched or computed on the `search` path.
//!
//! A future implementation can wrap a crate such as `pinyin`, or ship a reduced
//! CJK table, without touching the scanner or the Provider.

use std::panic::AssertUnwindSafe;
use std::sync::Arc;

/// Turns a display name into searchable pinyin.
///
/// Implementations should return:
/// * the full pinyin, space separated (`"wei xin"`), and
/// * the initials (`"wx"`),
///
/// joined into one string, because both are useful to type. Returning an empty
/// string means "no transliteration available", which is always safe.
pub trait PinyinIndexer: Send + Sync {
    /// Transliterate one display name. Must not panic; see [`call_safely`] for
    /// the guard the scanner puts around this anyway.
    fn transliterate(&self, display_name: &str) -> String;
}

/// Call a [`PinyinIndexer`] without letting a bug in it kill the refresh.
///
/// Providers of this trait are optional third-party-pattern code, so a panic is
/// caught and downgraded to "no pinyin for this entry". The panic payload is not
/// inspected: the only useful outcome is the empty string.
pub(crate) fn call_safely(indexer: &dyn PinyinIndexer, display_name: &str) -> String {
    let name = display_name.to_string();
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| indexer.transliterate(&name)));
    match result {
        Ok(text) => text,
        Err(_) => {
            tracing::warn!(
                app = %display_name,
                "pinyin indexer panicked; continuing without pinyin for this entry"
            );
            String::new()
        }
    }
}

/// Shared, optional pinyin indexer stored in the scanner configuration.
pub type SharedPinyinIndexer = Arc<dyn PinyinIndexer>;

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed(&'static str);

    impl PinyinIndexer for Fixed {
        fn transliterate(&self, _display_name: &str) -> String {
            self.0.to_string()
        }
    }

    struct Exploding;

    impl PinyinIndexer for Exploding {
        fn transliterate(&self, _display_name: &str) -> String {
            // Deliberate panic: the guard below must contain it.
            panic!("boom");
        }
    }

    #[test]
    fn passes_through_a_working_indexer() {
        let idx = Fixed("wei xin wx");
        assert_eq!(call_safely(&idx, "微信"), "wei xin wx");
    }

    #[test]
    fn a_panicking_indexer_degrades_to_empty() {
        assert_eq!(call_safely(&Exploding, "微信"), "");
    }

    #[test]
    fn boxed_trait_object_is_accepted() {
        let idx: SharedPinyinIndexer = Arc::new(Fixed("wx"));
        assert_eq!(call_safely(idx.as_ref(), "微信"), "wx");
    }
}
