//! The pure scoring rule behind `AppProvider::search`.
//!
//! Kept in its own module so it can be unit-tested without a single Windows
//! call, and so the weights can be tuned in one place.
//!
//! # Weight provenance
//!
//! `runtoy_types::score::field` is Runtoy's shared, simplified matcher: every
//! query token must hit, and it returns 0 otherwise. It is deliberately not a
//! copy of PowerToys' Smith-Waterman variant, and phase one keeps it as is, so
//! the constants below are **not** the whole ranking. What they are is the
//! verified Command Palette weight table, kept here so the numbers live in one
//! documented place and so the one place that needs an explicit bonus - the
//! alias boost in the provider - uses the real values instead of a guess:
//!
//! | PowerToys constant | value | here |
//! | --- | --- | --- |
//! | `ExactMatch` | 16 | [`EXACT`] = 160 |
//! | `StartOfWordBonus` | 8 | [`START_OF_WORD`] = 80 |
//! | `ConsecutiveMultiplier` | 5 | [`CONSECUTIVE`] = 50 |
//! | `PathSeparatorBonus` | 5 | [`PATH_SEPARATOR`] = 50 |
//! | `WordSeparatorBonus` | 4 | [`WORD_SEPARATOR`] = 40 |
//! | `CamelCaseBonus` | 2 | [`CAMEL_CASE`] = 20 |
//! | `SeparatorAlignmentBonus` | 2 | [`SEPARATOR_ALIGNMENT`] = 20 |
//! | `CharMatchBonus` | 1 | [`CHAR_MATCH`] = 10 |
//! | `SameCaseBonus` | 1 | [`SAME_CASE`] = 10 |
//! | `ExactSeparatorBonus` | 1 | [`EXACT_SEPARATOR`] = 10 |
//!
//! They are scaled by ten so they stay integers and remain comparable with
//! `score::field` output, which ranges from 0 to 1000. Two of them -
//! [`START_OF_WORD`] and [`CAMEL_CASE`] - are applied directly by the provider
//! to prefer an entry whose name *is* the alias target over one that merely
//! contains the expanded words.
//!
//! # Field composition
//!
//! PowerToys orders a row by `max(titleScore, (subtitleScore - 4) / 2, 0)`: a
//! subtitle hit counts, but is heavily discounted against a title hit. The same
//! idea applies here — the executable file name is a weak signal, the display
//! name is the strong one — except that a pinyin hit is allowed to win outright,
//! because for `weixin` -> `微信` it is the *only* signal.

use runtoy_types::score;

/// Whole-field equality.
pub const EXACT: i32 = 160;
/// The needle starts a word inside the haystack.
pub const START_OF_WORD: i32 = 80;
/// Two matched characters were adjacent.
pub const CONSECUTIVE: i32 = 50;
/// The match sits right after a `\` or `/`.
pub const PATH_SEPARATOR: i32 = 50;
/// The match sits right after a word separator (`. ` or `\n`).
pub const WORD_SEPARATOR: i32 = 40;
/// The match lines up with a camel-case hump.
pub const CAMEL_CASE: i32 = 20;
/// The match starts exactly where a separator in the needle starts.
pub const SEPARATOR_ALIGNMENT: i32 = 20;
/// One character matched.
pub const CHAR_MATCH: i32 = 10;
/// The matched character had the same case as typed.
pub const SAME_CASE: i32 = 10;
/// Both sides agree that a separator belongs here.
pub const EXACT_SEPARATOR: i32 = 10;

/// Score for an empty query, matching PowerToys: everything is worth one.
pub const EMPTY_QUERY: i32 = 1;

/// The fields of one entry that get scored, already lowercased.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Candidate<'a> {
    /// Lowercased display name.
    pub display: &'a str,
    /// Lowercased executable file name, if any.
    pub target_file: &'a str,
    /// Lowercased pinyin, empty when unavailable.
    pub pinyin: &'a str,
}

/// Score one candidate against already-lowercased query tokens.
///
/// Returns 0 when the entry cannot match at all, which the caller drops.
pub(crate) fn score_candidate(candidate: &Candidate<'_>, tokens: &[String]) -> i32 {
    if tokens.is_empty() {
        return EMPTY_QUERY;
    }
    let display = score::field(candidate.display, tokens);
    // A short needle inside a long file name ("code" in "visualstudiocode.exe")
    // is far less meaningful than in the title, so the file name is discounted
    // rather than merely tie-broken.
    let target = score::field(candidate.target_file, tokens) / 3;
    // Pinyin is decisive when it is the only thing that matched; when the name
    // itself matched, this term is normally dominated and costs nothing.
    let pinyin = if candidate.pinyin.is_empty() {
        0
    } else {
        score::field(candidate.pinyin, tokens).saturating_mul(2)
    };
    combine(display, target, pinyin)
}

/// Combine the three field scores into one sortable number.
///
/// This mirrors PowerToys' `max(title, (subtitle - 4) / 2, 0)` shape: the best
/// single field decides, fields never add up, so a name that matches only
/// weakly cannot outrank a name that matches strongly just by matching often.
pub(crate) fn combine(display: i32, target: i32, pinyin: i32) -> i32 {
    display.max(target).max(pinyin).max(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toks(s: &str) -> Vec<String> {
        s.split_whitespace().map(|t| t.to_lowercase()).collect()
    }

    fn cand<'a>(display: &'a str, target: &'a str, pinyin: &'a str) -> Candidate<'a> {
        Candidate {
            display,
            target_file: target,
            pinyin,
        }
    }

    #[test]
    fn empty_query_scores_one() {
        assert_eq!(score_candidate(&cand("notepad", "notepad.exe", ""), &[]), 1);
    }

    #[test]
    fn exact_name_beats_prefix_beats_substring() {
        let q = toks("code");
        let exact = score_candidate(&cand("code", "code.exe", ""), &q);
        let prefix = score_candidate(&cand("code blocks", "code.exe", ""), &q);
        let sub = score_candidate(&cand("visual studio code", "code.exe", ""), &q);
        assert!(exact > prefix, "exact {exact} vs prefix {prefix}");
        assert!(prefix >= sub, "prefix {prefix} vs sub {sub}");
        assert!(sub > 0);
    }

    #[test]
    fn non_matching_entry_scores_zero() {
        assert_eq!(
            score_candidate(&cand("notepad", "notepad.exe", ""), &toks("zzz")),
            0
        );
    }

    #[test]
    fn every_token_must_match() {
        assert_eq!(
            score_candidate(
                &cand("visual studio code", "code.exe", ""),
                &toks("visual zzz")
            ),
            0
        );
    }

    #[test]
    fn executable_name_is_a_weak_fallback() {
        // Query hits only the file name, not the display name.
        let scored = score_candidate(&cand("untitled", "notepad.exe", ""), &toks("notepad"));
        assert!(scored > 0, "file name must still match");
        let by_name = score_candidate(&cand("notepad", "notepad.exe", ""), &toks("notepad"));
        assert!(
            by_name > scored,
            "name must outrank the same hit on the file name"
        );
    }

    #[test]
    fn pinyin_matches_win_when_the_name_cannot() {
        // Hanzi name, latin query: only the pinyin field can match.
        let scored = score_candidate(&cand("微信", "", "wei xin wx"), &toks("weixin"));
        assert!(scored > 0, "pinyin should match, got {scored}");
    }

    #[test]
    fn empty_pinyin_field_is_ignored() {
        let with = score_candidate(&cand("weixin", "", "wei xin"), &toks("weixin"));
        let without = score_candidate(&cand("weixin", "", ""), &toks("weixin"));
        assert!(with >= without);
    }

    #[test]
    fn acronym_still_works_through_the_shared_matcher() {
        assert!(score_candidate(&cand("visual studio code", "code.exe", ""), &toks("vsc")) > 0);
    }

    #[test]
    fn combine_takes_the_best_field_not_the_sum() {
        // A strong single field must beat several weak ones.
        assert_eq!(combine(900, 2400, 0), 2400);
        assert!(combine(990, 10, 10) > combine(300, 300, 300));
    }

    #[test]
    fn combine_never_returns_negative() {
        assert_eq!(combine(-5, -7, -9), 0);
    }

    #[test]
    fn documented_weight_order_holds() {
        // The relative order of the Command Palette's verified constants must be
        // preserved; ties are intentional (PathSeparator == Consecutive, and the
        // three unit bonuses share one value).
        // These compare constants, so they are checked at compile time. A plain
        // runtime assert! would be a constant expression clippy rejects.
        const {
            assert!(EXACT > START_OF_WORD);
            assert!(START_OF_WORD > CONSECUTIVE);
            assert!(CONSECUTIVE >= PATH_SEPARATOR);
            assert!(PATH_SEPARATOR >= WORD_SEPARATOR);
            assert!(WORD_SEPARATOR > CAMEL_CASE);
            assert!(CAMEL_CASE >= SEPARATOR_ALIGNMENT);
            assert!(SEPARATOR_ALIGNMENT > CHAR_MATCH);
            assert!(CHAR_MATCH >= SAME_CASE);
            assert!(SAME_CASE >= EXACT_SEPARATOR);
            assert!(EMPTY_QUERY >= 1);
        }
    }
}
