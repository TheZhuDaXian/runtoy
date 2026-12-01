//! Small pure helpers shared by the Windows-facing modules.
//!
//! Everything here is deliberately free of `windows` types: it is the part of
//! the crate that is unit-testable without a real Windows session, and it is
//! also where the "never panic on weird input" rules are enforced.

use std::path::{Path, PathBuf};

use crate::entry::AppKind;

/// Narrow a NUL-terminated UTF-16 buffer coming from a Win32 API into a `String`.
///
/// Win32 fills caller-provided buffers and NUL-terminates them in the success
/// case, but a silent failure can leave anything behind, so the buffer is
/// always cut at the first NUL and trailing whitespace is trimmed. No length is
/// trusted, which is why this cannot read out of bounds.
pub(crate) fn utf16_buf_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end]).trim().to_string()
}

/// File name (with extension) of a path, as a lossy `String`; empty when the
/// path has no final component.
pub(crate) fn file_name(path: impl AsRef<Path>) -> String {
    path.as_ref()
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Expand `%VAR%` references in a stored path.
///
/// Shell shortcuts frequently store `%ProgramFiles%\App\app.exe` instead of a
/// literal path. Unknown or malformed references are left untouched rather than
/// dropped, so a path is never made shorter than what the shortcut said.
/// Environment lookup is done through `std::env`, which reads the process block
/// only — this never touches the registry, so it is cheap enough for the scan.
pub(crate) fn expand_env_vars(raw: &str) -> String {
    let raw = raw.trim();
    if !raw.contains('%') {
        return raw.to_string();
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else {
            // Unterminated reference: keep it verbatim and stop looking.
            out.push_str(&rest[start..]);
            return out;
        };
        let name = &after[..end];
        let is_plausible = !name.is_empty()
            && name.len() <= 64
            && !name.contains('\\')
            && !name.contains(' ')
            && !name.contains('/');
        match (is_plausible, std::env::var(name)) {
            (true, Ok(value)) if !value.is_empty() => out.push_str(&value),
            _ => {
                // Unknown or implausible: preserve the original text.
                out.push('%');
                out.push_str(name);
                out.push('%');
            }
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Canonical-ish form of a path used for identity, sorting and display.
///
/// `fs::canonicalize` is intentionally **not** used: it hits the disk, resolves
/// symlinks and returns `\\?\` verbatim paths, all of which are wrong for an
/// index that must stay fast and readable. Instead this only normalises the
/// textual form: case folding, separator unification and redundant-component
/// removal. It must never be called from `AppProvider::search`.
pub(crate) fn normalize_path(path: impl AsRef<Path>) -> PathBuf {
    let lowered = path.as_ref().to_string_lossy().to_lowercase();
    let unified = lowered.replace('/', "\\");
    // Built as text rather than with `PathBuf::push`, because pushing a relative
    // fragment onto a bare drive (`c:\`) yields `c:windows` without a
    // separator, which would silently break idempotence.
    let mut parts: Vec<&str> = Vec::new();
    for component in unified.split('\\') {
        match component {
            "" => {}
            "." => {}
            ".." => {
                let last = parts.last().copied().unwrap_or("");
                let is_drive = last.len() == 2 && last.ends_with(':');
                // Pop a plain component; never pop the drive itself.
                if !parts.is_empty() && !is_drive {
                    parts.pop();
                }
            }
            other => parts.push(other),
        }
    }
    PathBuf::from(parts.join("\\"))
}

/// Fold an arbitrary string into a stable, filesystem-independent id fragment.
///
/// Only ASCII alphanumerics survive; everything else collapses into single
/// dashes. Two different names can therefore collide, so callers combine this
/// with a disambiguating counter rather than using it alone as an id.
pub(crate) fn sanitize_id(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut last_dash = false;
    for c in raw.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash {
            out.push('-');
            last_dash = true;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "app".to_string()
    } else {
        trimmed
    }
}

/// Turn a display name into the primary search key.
///
/// Start Menu folders often name a shortcut after its executable
/// ("Code.exe") while the useful label is the shortcut's own name. The
/// conventional `<exe> - <Product Name>` form is therefore unwrapped, and a bare
/// `.exe` suffix is stripped, so both spell better in the result list.
pub(crate) fn display_name_from(stem: &str, description: &str) -> String {
    let bare = stem.trim_end_matches(".exe").trim();
    let bare = if bare.is_empty() { stem.trim() } else { bare };
    let description = description.trim();
    if description.is_empty() || description.eq_ignore_ascii_case(bare) {
        return bare.to_string();
    }
    let joined = format!("{bare} - {description}");
    // Long target paths are sometimes stuffed into the Description field of
    // hand-made shortcuts; such a value is never a readable title.
    if description.contains('\\') || description.len() > 120 {
        return bare.to_string();
    }
    joined
}

/// A finished index entry plus the precomputed strings the search path needs.
///
/// `search` must not touch the disk or allocate more than it has to, so the
/// lowercase forms of the fields it scores are computed once, here, at refresh
/// time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SearchKey {
    /// Lowercased `display_name`.
    pub display: String,
    /// Lowercased file name of `target`.
    pub target_file: String,
    /// Lowercased pinyin (full form or initials) of the display name; empty
    /// when no [`crate::PinyinIndexer`] is configured or it declined the entry.
    pub pinyin: String,
}

/// Build an `AppKind` label for logging and for `Item::subtitle`.
pub(crate) fn kind_label(kind: AppKind) -> &'static str {
    match kind {
        AppKind::StartMenu => "Start Menu",
        AppKind::Desktop => "Desktop",
        AppKind::Packaged => "Packaged app",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_stops_at_nul() {
        let buf = [b'N' as u16, b'o' as u16, 0, b'X' as u16];
        assert_eq!(utf16_buf_to_string(&buf), "No");
    }

    #[test]
    fn utf16_without_nul_uses_whole_buffer() {
        let buf = [b'a' as u16, b'b' as u16];
        assert_eq!(utf16_buf_to_string(&buf), "ab");
    }

    #[test]
    fn utf16_handles_chinese_text() {
        let s: Vec<u16> = "记事本".encode_utf16().chain(std::iter::once(0)).collect();
        assert_eq!(utf16_buf_to_string(&s), "记事本");
    }

    #[test]
    fn utf16_of_empty_buffer_is_empty() {
        assert_eq!(utf16_buf_to_string(&[]), "");
    }

    #[test]
    fn expands_known_environment_variables() {
        std::env::set_var("RUNTOY_TEST_ROOT", r"C:\Apps");
        assert_eq!(
            expand_env_vars(r"%RUNTOY_TEST_ROOT%\x.exe"),
            r"C:\Apps\x.exe"
        );
        std::env::remove_var("RUNTOY_TEST_ROOT");
    }

    #[test]
    fn unknown_variables_are_left_verbatim() {
        assert_eq!(
            expand_env_vars(r"%RUNTOY_DEFINITELY_NOT_SET%\x.exe"),
            r"%RUNTOY_DEFINITELY_NOT_SET%\x.exe"
        );
    }

    #[test]
    fn unterminated_reference_does_not_loop_or_panic() {
        assert_eq!(expand_env_vars(r"C:\a%b"), r"C:\a%b");
        assert_eq!(expand_env_vars("%"), "%");
    }

    #[test]
    fn text_without_percent_is_untouched() {
        assert_eq!(
            expand_env_vars(r"C:\Windows\notepad.exe"),
            r"C:\Windows\notepad.exe"
        );
        assert_eq!(expand_env_vars("   "), "");
    }

    #[test]
    fn multiple_references_all_expand() {
        std::env::set_var("RUNTOY_TEST_A", "aa");
        std::env::set_var("RUNTOY_TEST_B", "bb");
        assert_eq!(expand_env_vars("%RUNTOY_TEST_A%-%RUNTOY_TEST_B%"), "aa-bb");
        std::env::remove_var("RUNTOY_TEST_A");
        std::env::remove_var("RUNTOY_TEST_B");
    }

    #[test]
    fn normalize_lowercases_and_unifies_separators() {
        let p = normalize_path(r"C:/Program Files/App/App.EXE");
        assert_eq!(p, PathBuf::from(r"c:\program files\app\app.exe"));
    }

    #[test]
    fn normalize_drops_redundant_components() {
        assert_eq!(normalize_path(r"C:\a\.\b\..\c"), PathBuf::from(r"c:\a\c"));
    }

    #[test]
    fn normalize_keeps_leading_dotdot_at_root() {
        // Must not eat the root while walking "..".
        assert_eq!(normalize_path(r"..\x"), PathBuf::from("x"));
    }

    #[test]
    fn normalize_is_idempotent() {
        let once = normalize_path(r"C:\Windows\Notepad.exe");
        let twice = normalize_path(&once);
        assert_eq!(once, twice);
    }

    #[test]
    fn sanitize_id_keeps_ascii_and_folds_the_rest() {
        assert_eq!(sanitize_id("Visual Studio Code"), "visual-studio-code");
        assert_eq!(sanitize_id("  Notepad++  "), "notepad");
    }

    #[test]
    fn sanitize_id_of_unusable_input_is_stable() {
        assert_eq!(sanitize_id("---"), "app");
        assert_eq!(sanitize_id(""), "app");
        assert_eq!(sanitize_id("记事本"), "app");
    }

    #[test]
    fn display_name_strips_exe_suffix() {
        assert_eq!(display_name_from("notepad.exe", ""), "notepad");
    }

    #[test]
    fn display_name_prefers_folder_over_description() {
        assert_eq!(
            display_name_from("Code.exe", "Visual Studio Code"),
            "Code - Visual Studio Code"
        );
    }

    #[test]
    fn display_name_ignores_duplicate_and_pathlike_description() {
        assert_eq!(display_name_from("Notepad", "notepad"), "Notepad");
        assert_eq!(
            display_name_from("Notepad", r"C:\Windows\System32\notepad.exe"),
            "Notepad"
        );
    }

    #[test]
    fn file_name_of_plain_path() {
        assert_eq!(file_name(r"C:\Windows\System32\notepad.exe"), "notepad.exe");
        assert_eq!(file_name(""), "");
    }

    #[test]
    fn kind_label_is_human_readable() {
        assert_eq!(kind_label(AppKind::StartMenu), "Start Menu");
        assert_eq!(kind_label(AppKind::Packaged), "Packaged app");
    }
}
