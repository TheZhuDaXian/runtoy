//! JSON Lines framing: one JSON value per line, UTF-8, terminated by a newline.
//!
//! This is the only framing the Runtoy plugin protocol uses. Both directions
//! (host -> plugin and plugin -> host) use the same code, which is why it lives
//! in the SDK rather than on either side alone.

use std::io::{BufRead, Write};

use serde::Serialize;

use crate::error::SdkError;

/// Default maximum length of a single protocol line (8 MiB).
///
/// A line longer than this is dropped with `SdkError::LineTooLong` instead of
/// being parsed; the connection stays usable.
pub const DEFAULT_MAX_LINE: usize = 8 * 1024 * 1024;

/// Reads newline-delimited JSON messages from a byte stream.
///
/// A trailing carriage return (CRLF senders) is removed and the UTF-8 BOM on the
/// very first line is stripped. Blank lines are returned as empty strings; the
/// caller decides to skip them.
pub struct JsonLineReader<R> {
    inner: R,
    max_len: usize,
    first_line: bool,
}

impl<R: BufRead> JsonLineReader<R> {
    /// Wrap a buffered reader.
    pub fn new(inner: R) -> Self {
        Self {
            inner,
            max_len: DEFAULT_MAX_LINE,
            first_line: true,
        }
    }

    /// Change the maximum accepted line length in bytes.
    pub fn with_max_len(mut self, max_len: usize) -> Self {
        self.max_len = max_len;
        self
    }

    /// Read the next line.
    ///
    /// Returns `Ok(None)` at end of stream. The returned text may be empty or
    /// whitespace only; callers must ignore such lines.
    pub fn next_line(&mut self) -> Result<Option<String>, SdkError> {
        let mut buf = String::new();
        let read = self.inner.read_line(&mut buf)?;
        if read == 0 {
            return Ok(None);
        }
        if self.first_line {
            self.first_line = false;
            if let Some(stripped) = buf.strip_prefix('\u{feff}') {
                buf = stripped.to_string();
            }
        }
        if buf.len() > self.max_len {
            return Err(SdkError::LineTooLong {
                limit: self.max_len,
            });
        }
        let trimmed = buf
            .trim_end_matches(|c: char| c == '\n' || c == '\r')
            .to_string();
        Ok(Some(trimmed))
    }

    /// Give the underlying reader back.
    pub fn into_inner(self) -> R {
        self.inner
    }
}

/// Writes newline-delimited JSON messages to a byte stream.
///
/// Every message is flushed immediately: both sides talk through pipes and a
/// buffered reply would look like a timeout.
pub struct JsonLineWriter<W> {
    inner: W,
}

impl<W: Write> JsonLineWriter<W> {
    /// Wrap a writer.
    pub fn new(inner: W) -> Self {
        Self { inner }
    }

    /// Encode `value` as one line and flush it.
    ///
    /// `serde_json` escapes line breaks inside string values, so the encoded text
    /// never contains a raw newline.
    pub fn write<T: Serialize>(&mut self, value: &T) -> Result<(), SdkError> {
        let line = serde_json::to_string(value)?;
        self.write_str(&line)
    }

    /// Write an already encoded line, then flush.
    pub fn write_str(&mut self, line: &str) -> Result<(), SdkError> {
        self.inner.write_all(line.as_bytes())?;
        self.inner.write_all(b"\n")?;
        self.inner.flush()?;
        Ok(())
    }

    /// Give the underlying writer back.
    pub fn into_inner(self) -> W {
        self.inner
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn reads_lines_and_strips_crlf() {
        let mut reader = JsonLineReader::new(Cursor::new(b"{\"a\":1}\r\n\n{\"a\":2}\n".to_vec()));
        assert_eq!(
            reader.next_line().ok().flatten().as_deref(),
            Some("{\"a\":1}")
        );
        assert_eq!(reader.next_line().ok().flatten().as_deref(), Some(""));
        assert_eq!(
            reader.next_line().ok().flatten().as_deref(),
            Some("{\"a\":2}")
        );
        assert!(matches!(reader.next_line(), Ok(None)));
    }

    #[test]
    fn strips_utf8_bom_on_first_line_only() {
        let bytes = b"\xef\xbb\xbf{\"a\":1}\n\xef\xbb\xbf\n".to_vec();
        let mut reader = JsonLineReader::new(Cursor::new(bytes));
        assert_eq!(
            reader.next_line().ok().flatten().as_deref(),
            Some("{\"a\":1}")
        );
        // The BOM on the second line is content, not a byte order mark.
        assert_eq!(
            reader.next_line().ok().flatten().as_deref(),
            Some("\u{feff}")
        );
    }

    #[test]
    fn rejects_overlong_lines() {
        let mut reader =
            JsonLineReader::new(Cursor::new(b"0123456789\n".to_vec())).with_max_len(4);
        assert!(matches!(
            reader.next_line(),
            Err(SdkError::LineTooLong { limit: 4 })
        ));
    }

    #[test]
    fn writer_appends_exactly_one_newline() {
        let mut buffer: Vec<u8> = Vec::new();
        {
            let mut writer = JsonLineWriter::new(&mut buffer);
            assert!(writer.write(&serde_json::json!({"a": 1})).is_ok());
            assert!(writer.write_str("{\"b\":2}").is_ok());
        }
        assert_eq!(String::from_utf8_lossy(&buffer), "{\"a\":1}\n{\"b\":2}\n");
    }

    #[test]
    fn encoded_values_never_contain_a_raw_newline() {
        let mut buffer: Vec<u8> = Vec::new();
        {
            let mut writer = JsonLineWriter::new(&mut buffer);
            let _ = writer.write(&serde_json::json!({"text": "中文\n换行"}));
        }
        assert_eq!(buffer.iter().filter(|b| **b == b'\n').count(), 1);
    }
}
