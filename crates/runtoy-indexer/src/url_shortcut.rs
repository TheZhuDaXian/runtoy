//! `.url` (Internet shortcut) parsing.
//!
//! A `.url` file is an INI document with a single `[InternetShortcut]` section:
//!
//! ```text
//! [InternetShortcut]
//! URL=https://example.com/
//! IconFile=C:\Windows\System32\SHELL32.dll
//! IconIndex=13
//! ```
//!
//! It is read here as bytes and decoded by hand (UTF-16 with a BOM, otherwise
//! UTF-8, otherwise the local ANSI code page) instead of via
//! `std::fs::read_to_string`, because shortcuts written by older tools are not
//! always valid UTF-8 and a decode failure must not lose the entry.

/// What a `.url` file contains, after parsing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UrlShortcut {
    /// Value of the `URL=` key, verbatim.
    pub url: Option<String>,
    /// Value of the `IconFile=` key, verbatim (the caller turns it into a path).
    pub icon_file: Option<String>,
    /// Value of the `IconIndex=` key, when it parsed as an integer.
    pub icon_index: Option<i32>,
}

impl UrlShortcut {
    /// True when there is nothing worth indexing.
    pub fn is_empty(&self) -> bool {
        self.url.is_none() && self.icon_file.is_none()
    }
}

/// Decode the raw bytes of a shortcut file into text.
///
/// Order of attempts: UTF-16 when a BOM says so (or when the content is almost
/// certainly UTF-16), then strict UTF-8, then lossy UTF-8. The last step means a
/// corrupt file yields replacement characters rather than an error, which is
/// the behaviour we want for the index.
pub fn decode_text(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    if bytes.len() >= 2 {
        let (b0, b1) = (bytes[0], bytes[1]);
        if (b0, b1) == (0xFF, 0xFE) {
            let (chunks, rest) = split_u16_le(&bytes[2..]);
            let mut text = decode_utf16_lossy(chunks);
            if !rest.is_empty() {
                text.push_str(&String::from_utf8_lossy(&rest[..rest.len().min(1)]));
            }
            return text;
        }
        if (b0, b1) == (0xFE, 0xFF) {
            let (chunks, _) = split_u16_be(&bytes[2..]);
            return decode_utf16_lossy(chunks);
        }
        // No BOM but classic UTF-16LE ASCII text: every other byte is NUL.
        if b0 != 0 && b1 == 0 {
            let zero_ratio = bytes.iter().skip(1).step_by(2).filter(|&&b| b == 0).count();
            let half = bytes.len() / 2;
            if half > 0 && zero_ratio * 4 >= half * 3 {
                let (chunks, _) = split_u16_le(bytes);
                return decode_utf16_lossy(chunks);
            }
        }
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_string(),
        Err(_) => String::from_utf8_lossy(bytes).into_owned(),
    }
}

fn split_u16_le(bytes: &[u8]) -> (Vec<u16>, &[u8]) {
    let usable = bytes.len() - bytes.len() % 2;
    let chunks = bytes[..usable]
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    (chunks, &bytes[usable..])
}

fn split_u16_be(bytes: &[u8]) -> (Vec<u16>, &[u8]) {
    let usable = bytes.len() - bytes.len() % 2;
    let chunks = bytes[..usable]
        .chunks_exact(2)
        .map(|c| u16::from_be_bytes([c[0], c[1]]))
        .collect();
    (chunks, &bytes[usable..])
}

fn decode_utf16_lossy(units: Vec<u16>) -> String {
    String::from_utf16_lossy(&units)
}

/// Parse the text of a `.url` file.
///
/// Parsing is intentionally forgiving: unknown sections, unknown keys, comments
/// (`;` or `#`) and duplicate keys are all accepted, the last value winning.
/// A file with neither `URL` nor `IconFile` yields an "empty" result.
pub fn parse(text: &str) -> UrlShortcut {
    let mut shortcut = UrlShortcut::default();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        // Section headers are irrelevant: every key we care about is unique
        // across the sections a .url file ever contains.
        if line.starts_with('[') {
            continue;
        }
        let (key, value) = match line.split_once('=') {
            Some(pair) => pair,
            None => continue,
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        match key.as_str() {
            "url" => shortcut.url = Some(value.to_string()),
            "iconfile" => shortcut.icon_file = Some(value.to_string()),
            "iconindex" => shortcut.icon_index = value.parse::<i32>().ok(),
            _ => {}
        }
    }
    shortcut
}

/// Parse raw bytes of a `.url` file.
pub fn parse_bytes(bytes: &[u8]) -> UrlShortcut {
    parse(&decode_text(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "[InternetShortcut]\r\nURL=https://github.com/\r\nIconFile=C:\\Windows\\System32\\SHELL32.dll\r\nIconIndex=13\r\n";

    #[test]
    fn parses_url_and_icon() {
        let s = parse(SAMPLE);
        assert_eq!(s.url.as_deref(), Some("https://github.com/"));
        assert_eq!(
            s.icon_file.as_deref(),
            Some(r"C:\Windows\System32\SHELL32.dll")
        );
        assert_eq!(s.icon_index, Some(13));
        assert!(!s.is_empty());
    }

    #[test]
    fn missing_icon_is_not_an_error() {
        let s = parse("[InternetShortcut]\nURL=ftp://example.com\n");
        assert_eq!(s.url.as_deref(), Some("ftp://example.com"));
        assert_eq!(s.icon_file, None);
        assert_eq!(s.icon_index, None);
    }

    #[test]
    fn comments_and_blank_lines_are_skipped() {
        let s = parse("; a comment\n\n# another\n[InternetShortcut]\n  URL = https://a.test  \n");
        assert_eq!(s.url.as_deref(), Some("https://a.test"));
    }

    #[test]
    fn empty_values_do_not_erase_the_key() {
        let s = parse("URL=\nURL=https://b.test\n");
        assert_eq!(s.url.as_deref(), Some("https://b.test"));
    }

    #[test]
    fn garbage_lines_are_ignored() {
        let s = parse("this is not ini at all\nURL=https://c.test\n=novalue\n");
        assert_eq!(s.url.as_deref(), Some("https://c.test"));
    }

    #[test]
    fn entirely_unrelated_text_is_empty() {
        assert!(parse("hello\nworld\n").is_empty());
        assert!(parse("").is_empty());
    }

    #[test]
    fn bad_icon_index_is_dropped_not_fatal() {
        let s = parse("URL=x\nIconIndex=not-a-number\n");
        assert_eq!(s.icon_index, None);
        assert_eq!(s.url.as_deref(), Some("x"));
    }

    #[test]
    fn decodes_utf8_without_bom() {
        assert_eq!(
            decode_text("URL=https://中文.test".as_bytes()),
            "URL=https://中文.test"
        );
    }

    #[test]
    fn decodes_utf16_le_bom() {
        let mut bytes = vec![0xFF, 0xFE];
        for unit in "URL=https://a.test".encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        assert_eq!(decode_text(&bytes), "URL=https://a.test");
    }

    #[test]
    fn decodes_utf16be_bom() {
        let mut bytes = vec![0xFE, 0xFF];
        for unit in "URL=x".encode_utf16() {
            bytes.extend_from_slice(&unit.to_be_bytes());
        }
        assert_eq!(decode_text(&bytes), "URL=x");
    }

    #[test]
    fn decodes_bomless_utf16_le_ascii() {
        let mut bytes = Vec::new();
        for unit in "URL=https://a.test".encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        assert_eq!(decode_text(&bytes), "URL=https://a.test");
    }

    #[test]
    fn invalid_utf8_is_lossy_not_panicking() {
        let text = decode_text(&[0x55, 0x52, 0x4C, 0x3D, 0xFF, 0xFE, 0x00]);
        assert!(text.starts_with("URL="));
    }

    #[test]
    fn odd_length_utf16_does_not_panic() {
        let bytes = [0xFF, 0xFE, 0x41, 0x00, 0x42];
        assert_eq!(decode_text(&bytes), "AB");
    }

    #[test]
    fn empty_bytes_are_empty_text() {
        assert_eq!(decode_text(&[]), "");
        assert!(parse_bytes(&[]).is_empty());
    }

    #[test]
    fn parse_bytes_roundtrip() {
        let s = parse_bytes(SAMPLE.as_bytes());
        assert_eq!(s.url.as_deref(), Some("https://github.com/"));
    }
}
