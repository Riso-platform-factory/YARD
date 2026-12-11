use gpui::OperatingSystem;
use std::{fmt, str::FromStr};

pub(super) const CTRL: u8 = 1;
pub(super) const ALT: u8 = 2;
pub(super) const PLATFORM: u8 = 4;
pub(super) const SHIFT: u8 = 8;

/// A single system-wide shortcut in YARD's keymap spelling.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct GlobalShortcutChord {
    modifiers: u8,
    key: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlobalShortcutChordError {
    Empty,
    Sequence,
    ModifierOnly,
    MissingModifier,
    DuplicateModifier,
    UnsupportedModifier,
    UnsupportedKey,
}

impl fmt::Display for GlobalShortcutChordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Empty => "shortcut chord is empty",
            Self::Sequence => "shortcut sequences are unsupported",
            Self::ModifierOnly => "shortcut chord needs a key",
            Self::MissingModifier => "shortcut chord needs a modifier other than Shift",
            Self::DuplicateModifier => "shortcut chord repeats a modifier",
            Self::UnsupportedModifier => "shortcut modifier is unsupported",
            Self::UnsupportedKey => "shortcut key is unsupported",
        })
    }
}

impl std::error::Error for GlobalShortcutChordError {}

impl fmt::Debug for GlobalShortcutChord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("GlobalShortcutChord { .. }")
    }
}

impl GlobalShortcutChord {
    pub(super) fn has(&self, modifier: u8) -> bool {
        self.modifiers & modifier != 0
    }

    pub(super) fn key(&self) -> &str {
        &self.key
    }

    pub fn parse(input: &str) -> Result<Self, GlobalShortcutChordError> {
        use GlobalShortcutChordError::*;

        let input = input.trim_ascii();
        if input.is_empty() {
            return Err(Empty);
        }
        if input.bytes().any(|byte| byte.is_ascii_whitespace()) {
            return Err(Sequence);
        }

        let input = input.to_ascii_lowercase();
        let (prefix, key) = input.rsplit_once('-').unwrap_or(("", &input));
        let mut modifiers = 0;
        if modifier(key).is_some() && input.split('-').all(|token| modifier(token).is_some()) {
            return Err(ModifierOnly);
        }
        // A trailing hyphen is an unsupported key, including GPUI's spelling for the minus key.
        if !matches!(key.as_bytes(), [b'a'..=b'z' | b'0'..=b'9'] | [b'f', b'1'..=b'9'] | b"f10" | b"f11")
        {
            return Err(UnsupportedKey);
        }
        if input.contains('-') {
            for token in prefix.split('-') {
                let flag = modifier(token).ok_or(UnsupportedModifier)?;
                if modifiers & flag != 0 {
                    return Err(DuplicateModifier);
                }
                modifiers |= flag;
            }
        }
        if modifiers & !SHIFT == 0 {
            return Err(MissingModifier);
        }

        Ok(Self {
            modifiers,
            key: key.to_owned(),
        })
    }

    /// Formats the chord with the platform name for the Command, Windows, or Super modifier.
    pub fn unparse(&self, os: OperatingSystem) -> String {
        let platform = match os {
            OperatingSystem::Mac => "cmd-",
            OperatingSystem::Windows => "win-",
            _ => "super-",
        };
        let mut result = String::new();
        for (flag, token) in [
            (CTRL, "ctrl-"),
            (ALT, "alt-"),
            (PLATFORM, platform),
            (SHIFT, "shift-"),
        ] {
            if self.modifiers & flag != 0 {
                result.push_str(token);
            }
        }
        result.push_str(&self.key);
        result
    }
}

impl FromStr for GlobalShortcutChord {
    type Err = GlobalShortcutChordError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        Self::parse(input)
    }
}

fn modifier(token: &str) -> Option<u8> {
    match token {
        "ctrl" => Some(CTRL),
        "alt" => Some(ALT),
        "cmd" | "win" | "super" => Some(PLATFORM),
        "shift" => Some(SHIFT),
        _ => None,
    }
}
