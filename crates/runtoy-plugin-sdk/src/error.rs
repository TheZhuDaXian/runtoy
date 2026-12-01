//! The one error type the SDK surfaces.

/// Anything that can go wrong while reading or writing the protocol channel.
///
/// A plugin normally only has to *log* these: the host treats a closed channel as
/// "the plugin exited" and applies its own crash policy.
#[derive(Debug, thiserror::Error)]
pub enum SdkError {
    /// The underlying stdin/stdout pipe failed.
    #[error("i/o error on the protocol channel: {0}")]
    Io(#[from] std::io::Error),

    /// A message could not be encoded to, or decoded from, JSON.
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),

    /// A single line was longer than the configured limit; it was dropped
    /// without being parsed.
    #[error("protocol line exceeded the {limit} byte limit and was dropped")]
    LineTooLong {
        /// Configured maximum line length in bytes.
        limit: usize,
    },
}
