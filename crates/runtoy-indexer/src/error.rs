//! Errors produced while building or refreshing the application index.
//!
//! The index treats every one of these as recoverable: a failing shortcut, an
//! unreadable directory or an unavailable package manager only removes entries
//! from the snapshot, it never aborts the refresh and never panics.

use std::path::PathBuf;

/// Everything that can go wrong while indexing applications.
///
/// The variants are deliberately coarse. Callers almost never need to tell them
/// apart: the index logs them through `tracing` and keeps serving the previous
/// snapshot, so the shell stays usable.
#[derive(Debug, thiserror::Error)]
pub enum IndexError {
    /// A shortcut, manifest or Start Menu directory could not be read.
    #[error("cannot read {path}: {source}")]
    Io {
        /// Path that could not be read.
        path: PathBuf,
        /// Underlying IO error.
        #[source]
        source: std::io::Error,
    },

    /// A COM or Win32 call returned a failing HRESULT.
    #[error("{operation} failed with HRESULT {hr:#010X}")]
    Hresult {
        /// The call that failed, e.g. `"IPersistFile::Load"`.
        operation: &'static str,
        /// Raw HRESULT value, kept as `i32` so it prints nicely in logs.
        hr: i32,
    },

    /// The shortcut parsed but does not point at anything launchable.
    #[error("shortcut {path} has no launchable target")]
    EmptyTarget {
        /// The shortcut file that produced no target.
        path: PathBuf,
    },

    /// A packaged application could not be activated.
    #[error("cannot activate packaged app {aumid}: {reason}")]
    Activation {
        /// Application User Model Id that failed to activate.
        aumid: String,
        /// Human readable reason, usually a formatted HRESULT.
        reason: String,
    },
}
impl IndexError {
    /// The common "could not read this file" failure.
    ///
    /// A free function rather than a `From` impl: `std::io::Error` alone does
    /// not say *which* path failed, and that is the only useful part of the
    /// message.
    pub(crate) fn io(path: impl Into<PathBuf>, source: std::io::Error) -> IndexError {
        IndexError::Io {
            path: path.into(),
            source,
        }
    }
}
