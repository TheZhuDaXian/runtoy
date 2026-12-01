//! "Start Runtoy with Windows" via the per-user Run key.
//!
//! Uses HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run,
//! which needs no elevation. Everything here is a handful of RegSetValueExW /
//! RegDeleteValueW calls, which is why this crate does not depend on a
//! third-party autostart helper.

use std::path::Path;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SAM_FLAGS, REG_SZ,
};

/// The Run key that Windows consults for every interactive logon.
///
/// Stored as raw UTF-16 so this crate does not depend on a particular
/// windows-rs wide-string macro generation.
const RUN_KEY: PCWSTR = PCWSTR(RUN_KEY_WIDE.as_ptr());

/// Encode an ASCII string as NUL-terminated UTF-16 at compile time.
///
/// The Win32 registry calls want a wide string; spelling the array out by hand
/// is unreadable, and a runtime `encode_utf16().collect()` cannot live in a
/// `const`. Only ASCII is accepted, which is all these fixed names need.
const fn wide(s: &str) -> [u16; 46] {
    let bytes = s.as_bytes();
    let mut out = [0u16; 46];
    let mut i = 0;
    while i < bytes.len() {
        out[i] = bytes[i] as u16;
        i += 1;
    }
    out
}

/// The Run key path as UTF-16, NUL terminated.
const RUN_KEY_WIDE: [u16; 46] = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Run");

/// The value name Runtoy writes under the Run key.
const VALUE_NAME: PCWSTR = PCWSTR(VALUE_NAME_WIDE.as_ptr());

/// "Runtoy" as UTF-16, NUL terminated.
const VALUE_NAME_WIDE: [u16; 7] = [82, 117, 110, 116, 111, 121, 0];

/// Why an autostart operation failed.
#[derive(Debug, thiserror::Error)]
pub enum AutostartError {
    /// The Run key could not be opened with the requested access.
    #[error("could not open the per-user Run key")]
    OpenKey,

    /// Writing the value failed.
    #[error("could not write the autostart entry")]
    WriteValue,

    /// Removing the value failed for a reason other than "not there".
    #[error("could not remove the autostart entry")]
    DeleteValue,

    /// The current executable path is not valid UTF-8 or could not be read.
    #[error("could not determine the current executable path")]
    CurrentExe,
}

/// Build the quoted command line Windows should run at logon.
///
/// Quoting matters: an unquoted path under "Program Files" is the classic
/// Run-key bug, where Windows tries to execute C:\Program.exe.
pub fn command_line_for(exe_path: &Path) -> Result<String, AutostartError> {
    let exe = exe_path.to_str().ok_or(AutostartError::CurrentExe)?;
    // Note: the quote is a named argument, not literal braces.
    Ok(format!("\"{exe}\""))
}

/// Open the Run key with the given access rights.
fn open_run_key(access: REG_SAM_FLAGS) -> Result<HKEY, AutostartError> {
    let mut key = HKEY::default();
    // SAFETY: key is a valid out-parameter and RUN_KEY is a static,
    // NUL-terminated UTF-16 buffer.
    let status = unsafe {
        RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, Some(0), access, &mut key)
    };
    if status == ERROR_SUCCESS {
        Ok(key)
    } else {
        Err(AutostartError::OpenKey)
    }
}

/// Read the command line currently registered for Runtoy, if any.
pub fn registered_command() -> Result<Option<String>, AutostartError> {
    let key = open_run_key(KEY_QUERY_VALUE)?;
    let mut kind = REG_SZ;
    let mut size: u32 = 0;
    // SAFETY: a null data pointer with a zero size is the documented way to ask
    // only for the required buffer length.
    let status = unsafe {
        RegQueryValueExW(
            key,
            VALUE_NAME,
            None,
            Some(&mut kind as *mut _),
            None,
            Some(&mut size),
        )
    };
    if status != ERROR_SUCCESS || size == 0 {
        // SAFETY: key came from open_run_key and is owned here, closed once.
        unsafe {
            let _ = RegCloseKey(key);
        }
        return if status == ERROR_FILE_NOT_FOUND {
            Ok(None)
        } else if status == ERROR_SUCCESS {
            // Present but empty: treat as not set rather than returning "".
            Ok(None)
        } else {
            Ok(None)
        };
    }

    // Round the byte count up to a whole number of u16 units, then read.
    let units_len = (size as usize + 1) / 2;
    let mut buffer = vec![0u16; units_len];
    // SAFETY: the buffer holds exactly units_len u16 values, which is at least
    // the size bytes reported above; size is updated to the bytes actually
    // written.
    let status = unsafe {
        RegQueryValueExW(
            key,
            VALUE_NAME,
            None,
            Some(&mut kind as *mut _),
            Some(buffer.as_mut_ptr() as *mut u8),
            Some(&mut size),
        )
    };
    // SAFETY: same handle, closed exactly once.
    unsafe {
        let _ = RegCloseKey(key);
    }
    if status != ERROR_SUCCESS {
        return Ok(None);
    }

    // REG_SZ is UTF-16LE; stop at the first NUL.
    let text: String = String::from_utf16_lossy(&buffer);
    let trimmed = text.split('\u{0}').next().unwrap_or("").to_string();
    if trimmed.is_empty() {
        Ok(None)
    } else {
        Ok(Some(trimmed))
    }
}

/// Register exe_path as a logon autostart entry.
pub fn enable(exe_path: &Path) -> Result<(), AutostartError> {
    let command = command_line_for(exe_path)?;
    // UTF-16 with the terminating NUL; REG_SZ stores the NUL in the data size.
    let wide: Vec<u16> = command.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = (wide.len() * std::mem::size_of::<u16>()) as u32;

    let key = open_run_key(KEY_SET_VALUE)?;
    // SAFETY: the slice covers exactly wide.len() u16 values, and byte_len
    // reports exactly that many bytes.
    let status = unsafe {
        RegSetValueExW(
            key,
            VALUE_NAME,
            Some(0),
            REG_SZ,
            Some(std::slice::from_raw_parts(
                wide.as_ptr() as *const u8,
                byte_len as usize,
            )),
        )
    };
    // SAFETY: same handle, closed exactly once.
    unsafe {
        let _ = RegCloseKey(key);
    }
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(AutostartError::WriteValue)
    }
}

/// Register the currently running executable for autostart.
pub fn enable_current_exe() -> Result<(), AutostartError> {
    let exe = std::env::current_exe().map_err(|_e| AutostartError::CurrentExe)?;
    enable(&exe)
}

/// Remove the autostart entry. A missing value counts as success.
pub fn disable() -> Result<(), AutostartError> {
    let key = open_run_key(KEY_SET_VALUE)?;
    // SAFETY: key came from open_run_key and is owned here.
    let status = unsafe { RegDeleteValueW(key, VALUE_NAME) };
    // SAFETY: same handle, closed exactly once.
    unsafe {
        let _ = RegCloseKey(key);
    }
    if status == ERROR_SUCCESS || status == ERROR_FILE_NOT_FOUND {
        Ok(())
    } else {
        Err(AutostartError::DeleteValue)
    }
}

/// True when an autostart entry exists.
pub fn is_enabled() -> bool {
    matches!(registered_command(), Ok(Some(_)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_line_is_quoted() {
        let command = command_line_for(Path::new("C:/Apps/Runtoy/runtoy.exe")).expect("valid path");
        assert_eq!(command, "\"C:/Apps/Runtoy/runtoy.exe\"");
    }

    #[test]
    fn command_line_quotes_paths_with_spaces() {
        // The whole point of quoting: spaces must not split the command.
        let command =
            command_line_for(Path::new("C:/Program Files/Runtoy/runtoy.exe")).expect("valid path");
        assert!(command.starts_with('"'));
        assert!(command.ends_with('"'));
        assert!(command.contains("Program Files"));
    }

    #[test]
    fn wide_constants_are_nul_terminated() {
        assert_eq!(RUN_KEY_WIDE.last(), Some(&0));
        assert_eq!(VALUE_NAME_WIDE.last(), Some(&0));
        // Must actually spell the registry path we document.
        let path: String = String::from_utf16_lossy(&RUN_KEY_WIDE[..RUN_KEY_WIDE.len() - 1]);
        assert_eq!(path, "Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    }
}
