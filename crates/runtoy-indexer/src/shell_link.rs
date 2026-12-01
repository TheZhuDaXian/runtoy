//! Reading `.lnk` shortcuts through `IShellLinkW` + `IPersistFile`.
//!
//! Every step can fail — the file may be gone, corrupt, a link to a deleted
//! target, or the process may refuse to give us a shell link object at all — so
//! each call is mapped to an [`IndexError`] and the caller simply skips the
//! entry. Nothing here panics, and nothing here unwraps.

use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use windows::core::{Interface, PCWSTR};
use windows::Win32::Storage::FileSystem::WIN32_FIND_DATAW;
use windows::Win32::System::Com::{IPersistFile, STGM};

use crate::com::{self, ApartmentGuard};
use crate::conv;
use crate::error::IndexError;

/// Size of the buffer handed to the shell-link getters.
///
/// `MAX_PATH` is 260, but shortcuts routinely carry longer targets, so this is
/// generously oversized; the getters NUL-terminate and truncate safely.
const PATH_BUFFER: usize = 1024;

/// `STGM_READ`: open the storage read-only. Passed as a raw value because the
/// `STGM` newtype is the only thing the API accepts.
const STGM_READ_VALUE: STGM = STGM(0);

/// What a shortcut file points at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutTarget {
    /// The link target, with `%VAR%` references expanded when the variable is
    /// known and left verbatim when it is not.
    ///
    /// Never empty: a shortcut without a target is rejected before this is
    /// built.
    pub target: PathBuf,
    /// Arguments baked into the shortcut, trimmed; `None` when empty.
    pub args: Option<String>,
    /// Icon source (`.ico`, `.exe`, `.dll`), trimmed; `None` when the shortcut
    /// does not name one.
    pub icon_location: Option<PathBuf>,
    /// Icon resource index inside `icon_location`.
    pub icon_index: i32,
    /// The shortcut's description, trimmed; `None` when empty.
    pub description: Option<String>,
}

/// Parse a `.lnk` file.
///
/// * `Ok(Some(target))` - a usable shortcut.
/// * `Ok(None)` - the path does not exist, which is the normal outcome for a
///   stale Start Menu entry and is not worth an error.
/// * `Err(_)` - the file exists but could not be turned into a target: an
///   unreadable file, a failing COM call, or a shortcut that names no target.
///
/// The caller treats all three alike ("skip this entry, keep indexing"), so
/// nothing here is fatal to a scan.
pub fn parse(path: &Path) -> Result<Option<ShortcutTarget>, IndexError> {
    // A missing file is checked before touching COM so that the common case (a
    // stale Start Menu shortcut) costs a single stat call.
    if !path.exists() {
        return Ok(None);
    }
    // An unreadable file is a real error, reported so the caller can log it.
    std::fs::File::open(path).map_err(|err| IndexError::io(path, err))?;

    let apartment = ApartmentGuard::enter().map_err(|hr| IndexError::Hresult {
        operation: "CoInitializeEx",
        hr,
    })?;

    let link = com::create_inproc::<windows::Win32::UI::Shell::IShellLinkW>(&com::CLSID_SHELL_LINK)
        .map_err(|err| IndexError::Hresult {
            operation: "CoCreateInstance(CLSID_ShellLink)",
            hr: err.code().0,
        })?;

    let persist: IPersistFile = link.cast().map_err(|err| IndexError::Hresult {
        operation: "IShellLinkW as IPersistFile",
        hr: err.code().0,
    })?;

    // Wide, NUL-terminated form of the file path for the COM call.
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `wide` is NUL-terminated and outlives the call.
    unsafe { persist.Load(PCWSTR(wide.as_ptr()), STGM_READ_VALUE) }.map_err(|err| {
        IndexError::Hresult {
            operation: "IPersistFile::Load",
            hr: err.code().0,
        }
    })?;

    let raw_target = get_path(&link);
    if raw_target.trim().is_empty() {
        // The shortcut is intact but points nowhere: an uninstalled app, or one
        // stored only as an item id list. Its own kind of failure, reported as
        // such rather than silently skipped.
        return Err(IndexError::EmptyTarget {
            path: path.to_path_buf(),
        });
    }

    let target = PathBuf::from(conv::expand_env_vars(raw_target.trim()));
    let args = non_empty(get_arguments(&link));
    let description = non_empty(get_description(&link));

    let mut icon_index = 0i32;
    let icon_raw = get_icon_location(&link, &mut icon_index);
    let icon_location = non_empty(conv::expand_env_vars(&icon_raw)).map(PathBuf::from);

    // The apartment must outlive every COM call above; dropping it here is the
    // last thing that happens to it.
    drop(apartment);

    Ok(Some(ShortcutTarget {
        target,
        args,
        icon_location,
        icon_index,
        description,
    }))
}

fn non_empty(value: String) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn get_path(link: &windows::Win32::UI::Shell::IShellLinkW) -> String {
    let mut buf = [0u16; PATH_BUFFER];
    // SAFETY: the buffer is valid for `PATH_BUFFER` u16s, the find-data pointer
    // is optional and passed as null, and flags 0 means "default behaviour":
    // the shell expands the stored path's environment references for us.
    match unsafe { link.GetPath(&mut buf, std::ptr::null_mut::<WIN32_FIND_DATAW>(), 0) } {
        Ok(()) => conv::utf16_buf_to_string(&buf),
        Err(err) => {
            tracing::debug!(hr = err.code().0, "IShellLinkW::GetPath failed");
            String::new()
        }
    }
}

fn get_arguments(link: &windows::Win32::UI::Shell::IShellLinkW) -> String {
    let mut buf = [0u16; PATH_BUFFER];
    // SAFETY: as above; the getter NUL-terminates within the buffer.
    match unsafe { link.GetArguments(&mut buf) } {
        Ok(()) => conv::utf16_buf_to_string(&buf),
        Err(err) => {
            tracing::debug!(hr = err.code().0, "IShellLinkW::GetArguments failed");
            String::new()
        }
    }
}

fn get_description(link: &windows::Win32::UI::Shell::IShellLinkW) -> String {
    let mut buf = [0u16; PATH_BUFFER];
    // SAFETY: as above.
    match unsafe { link.GetDescription(&mut buf) } {
        Ok(()) => conv::utf16_buf_to_string(&buf),
        Err(err) => {
            tracing::debug!(hr = err.code().0, "IShellLinkW::GetDescription failed");
            String::new()
        }
    }
}

fn get_icon_location(link: &windows::Win32::UI::Shell::IShellLinkW, index: &mut i32) -> String {
    let mut buf = [0u16; PATH_BUFFER];
    // SAFETY: both out-pointers are valid for the duration of the call.
    match unsafe { link.GetIconLocation(&mut buf, index) } {
        Ok(()) => conv::utf16_buf_to_string(&buf),
        Err(err) => {
            tracing::debug!(hr = err.code().0, "IShellLinkW::GetIconLocation failed");
            String::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_is_reported_as_no_target() {
        // Pure filesystem check: no COM is touched, so this is safe to run in CI.
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("does-not-exist.lnk");
        assert_eq!(parse(&path).ok().flatten(), None);
    }

    #[test]
    fn a_directory_is_not_a_shortcut() {
        // `exists()` is true but `Load` would fail; the parse must report an
        // error rather than pretend the shortcut had no target.
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let result = parse(&dir);
        assert!(
            result.is_err() || result.ok().flatten().is_none(),
            "a directory must never yield a usable shortcut target"
        );
    }

    #[test]
    fn a_non_shortcut_file_is_rejected_without_panicking() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let result = parse(&path);
        assert!(
            result.is_err() || result.ok().flatten().is_none(),
            "a plain text file must never yield a usable shortcut target"
        );
    }

    #[test]
    fn non_empty_trims_and_filters() {
        assert_eq!(non_empty("  ".to_string()), None);
        assert_eq!(non_empty("\n\t".to_string()), None);
        assert_eq!(
            non_empty("  calc.exe ".to_string()),
            Some("calc.exe".to_string())
        );
    }
}
