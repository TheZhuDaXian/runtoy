//! Human-friendly hotkey strings such as "Win+Alt+Space".
//!
//! This module is Windows-dependent only for its VK_* constants; there are no
//! window or thread calls here, so the parser is unit tested without a desktop.

use std::fmt;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VK_BACK, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_INSERT, VK_LEFT, VK_NEXT, VK_OEM_1,
    VK_OEM_2, VK_OEM_3, VK_OEM_5, VK_OEM_COMMA, VK_OEM_MINUS, VK_OEM_PERIOD, VK_OEM_PLUS, VK_PRIOR,
    VK_RETURN, VK_RIGHT, VK_SPACE, VK_TAB, VK_UP,
};

/// Anything that can go wrong while reading a hotkey string.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HotkeyParseError {
    /// The string was empty or made only of separators.
    #[error("hotkey string is empty")]
    Empty,

    /// A '+'-separated component was not recognised.
    #[error(
        "unknown hotkey key {0:?}; expected A-Z, 0-9, F1-F24, Space, Enter, Esc, Tab, arrows, ..."
    )]
    UnknownKey(String),

    /// Two spellings of the same modifier appeared, e.g. "Ctrl+Control".
    #[error("modifier {0:?} was specified more than once")]
    DuplicateModifier(String),

    /// Only modifiers were given, no actual key.
    #[error("hotkey has modifiers but no key, e.g. 'Win+Alt+Space'")]
    MissingKey,

    /// One spec contained two different keys, e.g. "Ctrl+A+B".
    #[error("key {0:?} was specified more than once")]
    DuplicateKey(String),
}

impl HotkeyParseError {
    /// Stable machine-readable code, useful for logs and config diagnostics.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Empty => "hotkey.empty",
            Self::UnknownKey(_) => "hotkey.unknown_key",
            Self::DuplicateModifier(_) => "hotkey.duplicate_modifier",
            Self::MissingKey => "hotkey.missing_key",
            Self::DuplicateKey(_) => "hotkey.duplicate_key",
        }
    }
}

/// A parsed global hotkey: the MOD_* modifiers plus a virtual-key code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HotkeySpec {
    /// Bitmask of MOD_* values, ready to hand to RegisterHotKey.
    pub modifiers: u32,
    /// A VK_* virtual-key code.
    pub vk: u32,
}

impl HotkeySpec {
    /// Parse a spec written the way a user would write it in config.toml.
    ///
    /// Spellings are case-insensitive and tolerate surrounding spaces, so
    /// "Win+Alt+Space", "ctrl + shift + space" and "Ctrl+Alt+K" all work.
    /// Recognised keys: A-Z, 0-9, F1-F24, Space, Enter, Esc, Tab, Backspace,
    /// Delete, Insert, Home, End, PageUp, PageDown and the four arrow keys.
    ///
    /// # Errors
    ///
    /// Returns HotkeyParseError when a component is unknown, repeated, or when
    /// the spec contains nothing but modifiers.
    pub fn parse(text: &str) -> Result<Self, HotkeyParseError> {
        let mut modifiers: u32 = 0;
        let mut vk: Option<u32> = None;
        let mut any_component = false;

        for raw in text.split('+') {
            let component = raw.trim();
            if component.is_empty() {
                // Tolerate a trailing '+' such as "Win+Alt+", but a string of
                // nothing but separators is still an error.
                continue;
            }
            any_component = true;
            let lower = component.to_ascii_lowercase();

            if let Some(flag) = modifier_flag(&lower) {
                if modifiers & flag != 0 {
                    return Err(HotkeyParseError::DuplicateModifier(component.to_string()));
                }
                modifiers |= flag;
                continue;
            }

            let code = Self::virtual_key_for(&lower)
                .ok_or_else(|| HotkeyParseError::UnknownKey(component.to_string()))?;
            if vk.is_some() {
                return Err(HotkeyParseError::DuplicateKey(component.to_string()));
            }
            vk = Some(code);
        }

        if !any_component {
            return Err(HotkeyParseError::Empty);
        }
        let vk = vk.ok_or(HotkeyParseError::MissingKey)?;
        Ok(Self { modifiers, vk })
    }

    /// The virtual-key code for a single already-lowercased key name.
    ///
    /// Modifier words are handled by modifier_flag and are not accepted here.
    pub fn virtual_key_for(lower: &str) -> Option<u32> {
        // Single character: A-Z and 0-9 map onto their ASCII code points.
        let mut chars = lower.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            if c.is_ascii_lowercase() {
                return Some(c.to_ascii_uppercase() as u32);
            }
            if c.is_ascii_digit() {
                return Some(c as u32);
            }
        }

        // Function keys F1..=F24 (VK_F1 is 0x70).
        if let Some(rest) = lower.strip_prefix('f') {
            if let Ok(n) = rest.parse::<u32>() {
                if (1..=24).contains(&n) {
                    return Some(0x70 + n - 1);
                }
            }
        }

        let code = match lower {
            "space" | "spacebar" => VK_SPACE.0 as u32,
            "enter" | "return" => VK_RETURN.0 as u32,
            "esc" | "escape" => VK_ESCAPE.0 as u32,
            "tab" => VK_TAB.0 as u32,
            "backspace" => VK_BACK.0 as u32,
            "delete" | "del" => VK_DELETE.0 as u32,
            "insert" | "ins" => VK_INSERT.0 as u32,
            "home" => VK_HOME.0 as u32,
            "end" => VK_END.0 as u32,
            "pageup" | "pgup" => VK_PRIOR.0 as u32,
            "pagedown" | "pgdn" => VK_NEXT.0 as u32,
            "up" | "arrowup" => VK_UP.0 as u32,
            "down" | "arrowdown" => VK_DOWN.0 as u32,
            "left" | "arrowleft" => VK_LEFT.0 as u32,
            "right" | "arrowright" => VK_RIGHT.0 as u32,
            "-" | "minus" => VK_OEM_MINUS.0 as u32,
            "=" | "plus" | "equals" => VK_OEM_PLUS.0 as u32,
            "," | "comma" => VK_OEM_COMMA.0 as u32,
            "." | "period" | "dot" => VK_OEM_PERIOD.0 as u32,
            "/" | "slash" => VK_OEM_2.0 as u32,
            ";" | "semicolon" => VK_OEM_1.0 as u32,
            "backslash" => VK_OEM_5.0 as u32,
            "backtick" | "grave" => VK_OEM_3.0 as u32,
            _ => return None,
        };
        Some(code)
    }

    /// Human-readable form that round-trips through HotkeySpec::parse.
    pub fn to_string_canonical(&self) -> String {
        let mut parts: Vec<String> = Vec::with_capacity(4);
        if self.modifiers & MOD_WIN != 0 {
            parts.push("Win".to_string());
        }
        if self.modifiers & MOD_CONTROL != 0 {
            parts.push("Ctrl".to_string());
        }
        if self.modifiers & MOD_ALT != 0 {
            parts.push("Alt".to_string());
        }
        if self.modifiers & MOD_SHIFT != 0 {
            parts.push("Shift".to_string());
        }
        parts.push(key_name(self.vk).unwrap_or_else(|| format!("VK{:#04X}", self.vk)));
        parts.join("+")
    }
}

impl fmt::Display for HotkeySpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_string_canonical())
    }
}

/// Maps a lowercased modifier word onto its MOD_* bit.
fn modifier_flag(lower: &str) -> Option<u32> {
    let flag = match lower {
        "win" | "windows" | "super" | "meta" => MOD_WIN,
        "ctrl" | "control" => MOD_CONTROL,
        "alt" => MOD_ALT,
        "shift" => MOD_SHIFT,
        _ => return None,
    };
    Some(flag)
}

/// Reverse of HotkeySpec::virtual_key_for for the names we can print back.
fn key_name(vk: u32) -> Option<String> {
    // VK codes 0x41..=0x5A are exactly 'A'..='Z', and 0x30..=0x39 '0'..='9'.
    if (0x41..=0x5A).contains(&vk) || (0x30..=0x39).contains(&vk) {
        return char::from_u32(vk).map(|c| c.to_string());
    }
    if (0x70..=0x87).contains(&vk) {
        return Some(format!("F{}", vk - 0x70 + 1));
    }
    let name = match vk {
        v if v == VK_SPACE.0 as u32 => "Space",
        v if v == VK_RETURN.0 as u32 => "Enter",
        v if v == VK_ESCAPE.0 as u32 => "Esc",
        v if v == VK_TAB.0 as u32 => "Tab",
        v if v == VK_BACK.0 as u32 => "Backspace",
        v if v == VK_DELETE.0 as u32 => "Delete",
        v if v == VK_INSERT.0 as u32 => "Insert",
        v if v == VK_HOME.0 as u32 => "Home",
        v if v == VK_END.0 as u32 => "End",
        v if v == VK_PRIOR.0 as u32 => "PageUp",
        v if v == VK_NEXT.0 as u32 => "PageDown",
        v if v == VK_UP.0 as u32 => "Up",
        v if v == VK_DOWN.0 as u32 => "Down",
        v if v == VK_LEFT.0 as u32 => "Left",
        v if v == VK_RIGHT.0 as u32 => "Right",
        _ => return None,
    };
    Some(name.to_string())
}

/// MOD_ALT: held-down Alt.
pub const MOD_ALT: u32 = 0x0001;
/// MOD_CONTROL: held-down Ctrl.
pub const MOD_CONTROL: u32 = 0x0002;
/// MOD_SHIFT: held-down Shift.
pub const MOD_SHIFT: u32 = 0x0004;
/// MOD_WIN: held-down Windows key.
pub const MOD_WIN: u32 = 0x0008;
/// MOD_NOREPEAT: do not auto-repeat while the combo is held down.
///
/// Runtoy always sets this; a palette that re-fires on key repeat is unusable.
pub const MOD_NOREPEAT: u32 = 0x4000;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_default_combo() {
        let spec = HotkeySpec::parse("Win+Alt+Space").expect("default combo must parse");
        assert_eq!(spec.modifiers, MOD_WIN | MOD_ALT);
        assert_eq!(spec.vk, VK_SPACE.0 as u32);
    }

    #[test]
    fn is_case_insensitive_and_space_tolerant() {
        let a = HotkeySpec::parse("Win+Alt+Space").expect("a parses");
        let b = HotkeySpec::parse("  win + ALT +   space ").expect("b parses");
        assert_eq!(a, b);
    }

    #[test]
    fn parses_letters_with_modifiers() {
        let spec = HotkeySpec::parse("Ctrl+Alt+K").expect("letter combo parses");
        assert_eq!(spec.modifiers, MOD_CONTROL | MOD_ALT);
        assert_eq!(spec.vk, 'K' as u32);
    }

    #[test]
    fn parses_function_keys_and_digits() {
        let f24 = HotkeySpec::parse("F24").expect("F24 parses");
        assert_eq!(f24.vk, 0x70 + 23);
        assert_eq!(f24.modifiers, 0);
        let digit = HotkeySpec::parse("Ctrl+Shift+9").expect("digit parses");
        assert_eq!(digit.vk, '9' as u32);
    }

    #[test]
    fn accepts_named_keys() {
        for name in [
            "Enter", "Esc", "Tab", "Space", "Up", "Down", "Left", "Right", "PageUp",
        ] {
            let spec =
                HotkeySpec::parse(name).unwrap_or_else(|e| panic!("{name} should parse: {e}"));
            assert_eq!(spec.modifiers, 0);
        }
    }

    #[test]
    fn rejects_nonsense_with_a_specific_error() {
        assert_eq!(HotkeySpec::parse(""), Err(HotkeyParseError::Empty));
        assert_eq!(HotkeySpec::parse("   "), Err(HotkeyParseError::Empty));
        assert!(matches!(
            HotkeySpec::parse("Ctrl+Nope"),
            Err(HotkeyParseError::UnknownKey(_))
        ));
        assert_eq!(
            HotkeySpec::parse("Ctrl+Shift"),
            Err(HotkeyParseError::MissingKey)
        );
        assert!(matches!(
            HotkeySpec::parse("Ctrl+Control+A"),
            Err(HotkeyParseError::DuplicateModifier(_))
        ));
        assert!(matches!(
            HotkeySpec::parse("Ctrl+A+B"),
            Err(HotkeyParseError::DuplicateKey(_))
        ));
        // F25 and F0 are outside 1..=24.
        assert!(matches!(
            HotkeySpec::parse("F25"),
            Err(HotkeyParseError::UnknownKey(_))
        ));
    }

    #[test]
    fn error_codes_are_stable() {
        assert_eq!(HotkeyParseError::Empty.code(), "hotkey.empty");
        assert_eq!(HotkeyParseError::MissingKey.code(), "hotkey.missing_key");
    }

    #[test]
    fn canonical_form_round_trips() {
        for original in [
            "Win+Alt+Space",
            "Ctrl+Shift+Space",
            "Ctrl+Alt+K",
            "F5",
            "Win+Shift+S",
        ] {
            let spec = HotkeySpec::parse(original).expect("original parses");
            let printed = spec.to_string_canonical();
            let reparsed = HotkeySpec::parse(&printed)
                .unwrap_or_else(|e| panic!("canonical form {printed:?} must reparse: {e}"));
            assert_eq!(spec, reparsed, "round trip failed for {original}");
        }
    }

    #[test]
    fn display_is_canonicalised_order() {
        let spec = HotkeySpec::parse("alt+win+space").expect("parses");
        assert_eq!(spec.to_string(), "Win+Alt+Space");
    }

    #[test]
    fn trailing_separator_is_tolerated_but_separator_only_is_not() {
        assert!(HotkeySpec::parse("Ctrl+A+").is_ok());
        assert_eq!(HotkeySpec::parse("+++"), Err(HotkeyParseError::Empty));
    }
}
