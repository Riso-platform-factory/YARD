#![cfg(feature = "dev")]

//! Chord parsing, normalization, platform-spelling equivalence, and typed-refusal
//! tests for `yard_shell/global_shortcuts` (#77 part A).
//!
//! Assumed chord seams in `yard_shell`:
//! - `GlobalShortcutChord`:
//!   - `GlobalShortcutChord::parse(&str) -> Result<Self, GlobalShortcutChordError>`
//!   - `impl std::str::FromStr for GlobalShortcutChord` (`type Err = GlobalShortcutChordError`)
//!   - `GlobalShortcutChord::unparse(&self, os: gpui::OperatingSystem) -> String`
//!     (canonical lower-case hyphenated YARD/GPUI order:
//!     `[ctrl-][alt-][<cmd|super|win>-][shift-]<key>`, using `cmd` on macOS,
//!     `win` on Windows, and `super` on Linux/FreeBSD; surrounding ASCII
//!     whitespace on a single chord is trimmed, modifier and key tokens are
//!     matched ASCII-case-insensitively, and `shift` is enabled only by an
//!     explicit `shift` modifier token)
//!   - `Clone + Debug + PartialEq + Eq + Hash`
//! - `GlobalShortcutChordError`:
//!   - `Empty` (empty or whitespace-only input)
//!   - `Sequence` (multiple whitespace-separated chords)
//!   - `ModifierOnly` (only modifier tokens, no ordinary key)
//!   - `MissingModifier` (valid key with no modifier or with `shift` alone)
//!   - `DuplicateModifier` (repeated modifier, including across `cmd`/`super`/`win`)
//!   - `UnsupportedModifier` (modifier token outside `ctrl`, `alt`, `shift`, `cmd`, `super`, `win`,
//!     such as `fn`, `secondary`, `option`, `opt`, `control`, `meta`, `hyper`)
//!   - `UnsupportedKey` (key outside ASCII `a`–`z`, `0`–`9`, and `f1`–`f11`, including `f12`+,
//!     punctuation, media keys, navigation/editing/whitespace keys, and non-ASCII keys)
//!   - `Clone + Copy + Debug + PartialEq + Eq + Display + std::error::Error`

use gpui::OperatingSystem;
use std::collections::HashSet;
use yard_shell::{GlobalShortcutChord, GlobalShortcutChordError};

#[test]
fn parses_and_normalizes_allowed_modifiers_keys_and_platform_spellings() {
    // Every allowed non-Shift modifier alone and combined with Shift or other modifiers.
    let modifier_cases = [
        ("ctrl-a", "ctrl-a", "ctrl-a", "ctrl-a"),
        ("alt-z", "alt-z", "alt-z", "alt-z"),
        ("cmd-m", "cmd-m", "win-m", "super-m"),
        ("super-m", "cmd-m", "win-m", "super-m"),
        ("win-m", "cmd-m", "win-m", "super-m"),
        (
            "ctrl-shift-a",
            "ctrl-shift-a",
            "ctrl-shift-a",
            "ctrl-shift-a",
        ),
        ("alt-shift-0", "alt-shift-0", "alt-shift-0", "alt-shift-0"),
        (
            "cmd-shift-f1",
            "cmd-shift-f1",
            "win-shift-f1",
            "super-shift-f1",
        ),
        ("ctrl-alt-9", "ctrl-alt-9", "ctrl-alt-9", "ctrl-alt-9"),
        ("ctrl-cmd-f8", "ctrl-cmd-f8", "ctrl-win-f8", "ctrl-super-f8"),
        (
            "alt-super-f10",
            "alt-cmd-f10",
            "alt-win-f10",
            "alt-super-f10",
        ),
        (
            "ctrl-alt-shift-f9",
            "ctrl-alt-shift-f9",
            "ctrl-alt-shift-f9",
            "ctrl-alt-shift-f9",
        ),
        (
            "ctrl-alt-cmd-shift-f11",
            "ctrl-alt-cmd-shift-f11",
            "ctrl-alt-win-shift-f11",
            "ctrl-alt-super-shift-f11",
        ),
    ];

    for (raw, expected_mac, expected_win, expected_linux) in modifier_cases {
        let parsed = GlobalShortcutChord::parse(raw)
            .unwrap_or_else(|err| panic!("expected {raw:?} to parse cleanly, got {err:?}"));
        let via_from_str: GlobalShortcutChord = raw
            .parse()
            .unwrap_or_else(|err| panic!("FromStr must match parse for {raw:?}: {err:?}"));
        assert_eq!(parsed, via_from_str);
        assert_eq!(parsed.unparse(OperatingSystem::Mac), expected_mac, "{raw}");
        assert_eq!(
            parsed.unparse(OperatingSystem::Windows),
            expected_win,
            "{raw}"
        );
        assert_eq!(
            parsed.unparse(OperatingSystem::Linux),
            expected_linux,
            "{raw}"
        );
    }

    // Reordered and mixed-case spellings normalize to the same canonical output.
    let normalization_cases = [
        (
            "shift-alt-ctrl-f9",
            "ctrl-alt-shift-f9",
            "ctrl-alt-shift-f9",
            "ctrl-alt-shift-f9",
        ),
        (
            "Ctrl-Alt-Shift-F9",
            "ctrl-alt-shift-f9",
            "ctrl-alt-shift-f9",
            "ctrl-alt-shift-f9",
        ),
        ("CTRL-ALT-K", "ctrl-alt-k", "ctrl-alt-k", "ctrl-alt-k"),
        (
            "Ctrl-Shift-K",
            "ctrl-shift-k",
            "ctrl-shift-k",
            "ctrl-shift-k",
        ),
        (
            "SHIFT-WIN-ALT-CTRL-F11",
            "ctrl-alt-cmd-shift-f11",
            "ctrl-alt-win-shift-f11",
            "ctrl-alt-super-shift-f11",
        ),
        (
            "Shift-Super-7",
            "cmd-shift-7",
            "win-shift-7",
            "super-shift-7",
        ),
        (
            "  ctrl-alt-shift-f9  ",
            "ctrl-alt-shift-f9",
            "ctrl-alt-shift-f9",
            "ctrl-alt-shift-f9",
        ),
        ("\tcmd-k\n", "cmd-k", "win-k", "super-k"),
    ];

    for (raw, expected_mac, expected_win, expected_linux) in normalization_cases {
        let parsed = GlobalShortcutChord::parse(raw)
            .unwrap_or_else(|err| panic!("expected {raw:?} to normalize cleanly, got {err:?}"));
        assert_eq!(parsed.unparse(OperatingSystem::Mac), expected_mac, "{raw}");
        assert_eq!(
            parsed.unparse(OperatingSystem::Windows),
            expected_win,
            "{raw}"
        );
        assert_eq!(
            parsed.unparse(OperatingSystem::Linux),
            expected_linux,
            "{raw}"
        );
    }

    // All 26 ASCII letters (a..=z), all 10 ASCII digits (0..=9), and F1..=F11 are accepted.
    for letter in 'a'..='z' {
        let lower = format!("ctrl-{letter}");
        let upper = format!("CTRL-{}", letter.to_ascii_uppercase());
        let chord_lower = GlobalShortcutChord::parse(&lower).expect("ASCII letter must parse");
        let chord_upper = GlobalShortcutChord::parse(&upper).expect("uppercase letter must parse");
        assert_eq!(chord_lower, chord_upper, "letter {letter}");
        assert_eq!(chord_lower.unparse(OperatingSystem::Linux), lower);
    }

    for digit in '0'..='9' {
        let raw = format!("alt-{digit}");
        let chord = GlobalShortcutChord::parse(&raw).expect("ASCII digit must parse");
        assert_eq!(chord.unparse(OperatingSystem::Linux), raw);
    }

    for number in 1..=11 {
        let lower = format!("ctrl-alt-f{number}");
        let upper = format!("Ctrl-Alt-F{number}");
        let chord_lower = GlobalShortcutChord::parse(&lower).expect("F1..=F11 must parse");
        let chord_upper =
            GlobalShortcutChord::parse(&upper).expect("uppercase F1..=F11 must parse");
        assert_eq!(chord_lower, chord_upper, "F{number}");
        assert_eq!(chord_lower.unparse(OperatingSystem::Linux), lower);
    }
}

#[test]
fn platform_spellings_and_reordered_modifiers_are_equal_and_hash_identically() {
    let equivalent_platform_group = [
        "cmd-alt-shift-k",
        "super-alt-shift-k",
        "win-alt-shift-k",
        "shift-cmd-alt-k",
        "alt-shift-super-k",
        "SHIFT-WIN-ALT-K",
        "Alt-Cmd-Shift-K",
    ];

    let mut set = HashSet::new();
    let canonical = GlobalShortcutChord::parse(equivalent_platform_group[0]).unwrap();
    for spelling in equivalent_platform_group {
        let parsed = GlobalShortcutChord::parse(spelling)
            .unwrap_or_else(|err| panic!("expected {spelling:?} to parse, got {err:?}"));
        assert_eq!(parsed, canonical, "{spelling:?} must equal canonical chord");
        set.insert(parsed);
    }
    assert_eq!(
        set.len(),
        1,
        "equivalent spellings must hash identically in a HashSet"
    );

    // Unparsing for each target OS and re-parsing round-trips to the exact same chord.
    for os in [
        OperatingSystem::Mac,
        OperatingSystem::Windows,
        OperatingSystem::Linux,
        OperatingSystem::FreeBsd,
    ] {
        let formatted = canonical.unparse(os);
        let reparsed = GlobalShortcutChord::parse(&formatted).unwrap();
        assert_eq!(reparsed, canonical, "round-trip failed for {os:?}");
    }

    // Distinct modifiers or keys never compare equal.
    let distinct = [
        "ctrl-alt-f8",
        "ctrl-alt-f9",
        "ctrl-alt-shift-f8",
        "cmd-alt-f8",
        "ctrl-f8",
        "alt-f8",
        "ctrl-k",
        "ctrl-shift-k",
        "cmd-k",
        "alt-0",
        "alt-1",
    ];
    let parsed_distinct: Vec<GlobalShortcutChord> = distinct
        .iter()
        .map(|s| GlobalShortcutChord::parse(s).unwrap())
        .collect();
    let unique_set: HashSet<GlobalShortcutChord> = parsed_distinct.iter().cloned().collect();
    assert_eq!(unique_set.len(), distinct.len());
    for (i, lhs) in parsed_distinct.iter().enumerate() {
        for (j, rhs) in parsed_distinct.iter().enumerate() {
            if i != j {
                assert_ne!(lhs, rhs, "{} vs {}", distinct[i], distinct[j]);
            }
        }
    }
}

#[test]
fn refuses_disallowed_chords_with_typed_errors_and_redacted_messages() {
    let empty_cases = ["", "   ", "\t", "\n", " \t\r\n "];
    for raw in empty_cases {
        assert_eq!(
            GlobalShortcutChord::parse(raw),
            Err(GlobalShortcutChordError::Empty),
            "expected Empty for {raw:?}"
        );
    }

    let sequence_cases = [
        "ctrl-k ctrl-l",
        "cmd-k cmd-left",
        "ctrl-alt-f8\tctrl-alt-f9",
        "ctrl-a\nctrl-b",
        "ctrl-a ctrl-b ctrl-c",
    ];
    for raw in sequence_cases {
        assert_eq!(
            GlobalShortcutChord::parse(raw),
            Err(GlobalShortcutChordError::Sequence),
            "expected Sequence for {raw:?}"
        );
    }

    let modifier_only_cases = [
        "ctrl",
        "alt",
        "shift",
        "cmd",
        "super",
        "win",
        "ctrl-alt",
        "ctrl-shift",
        "alt-shift",
        "cmd-shift",
        "ctrl-alt-shift",
        "ctrl-alt-cmd-shift",
    ];
    for raw in modifier_only_cases {
        assert_eq!(
            GlobalShortcutChord::parse(raw),
            Err(GlobalShortcutChordError::ModifierOnly),
            "expected ModifierOnly for {raw:?}"
        );
    }

    let missing_modifier_cases = [
        "a",
        "z",
        "0",
        "9",
        "f1",
        "f9",
        "f11",
        "shift-a",
        "shift-z",
        "shift-0",
        "shift-9",
        "shift-f1",
        "shift-f9",
        "shift-f11",
        "SHIFT-F8",
    ];
    for raw in missing_modifier_cases {
        assert_eq!(
            GlobalShortcutChord::parse(raw),
            Err(GlobalShortcutChordError::MissingModifier),
            "expected MissingModifier for {raw:?}"
        );
    }

    let duplicate_modifier_cases = [
        "ctrl-ctrl-a",
        "alt-ctrl-alt-9",
        "ctrl-shift-shift-f9",
        "cmd-cmd-k",
        "super-super-k",
        "win-win-k",
        "cmd-super-k",
        "cmd-win-k",
        "super-win-k",
        "cmd-alt-win-f9",
    ];
    for raw in duplicate_modifier_cases {
        assert_eq!(
            GlobalShortcutChord::parse(raw),
            Err(GlobalShortcutChordError::DuplicateModifier),
            "expected DuplicateModifier for {raw:?}"
        );
    }

    let unsupported_modifier_cases = [
        "fn-a",
        "ctrl-fn-a",
        "fn-f9",
        "secondary-a",
        "option-a",
        "opt-a",
        "control-a",
        "meta-a",
        "hyper-a",
    ];
    for raw in unsupported_modifier_cases {
        assert_eq!(
            GlobalShortcutChord::parse(raw),
            Err(GlobalShortcutChordError::UnsupportedModifier),
            "expected UnsupportedModifier for {raw:?}"
        );
    }

    let unsupported_key_cases = [
        // Function key boundaries outside canonical F1..=F11 (including Win32 debugger-reserved F12).
        "ctrl-f0",
        "ctrl-f01",
        "ctrl-f09",
        "ctrl-f+9",
        "ctrl-f12",
        "ctrl-alt-shift-f12",
        "ctrl-f13",
        "ctrl-f19",
        "ctrl-f20",
        "ctrl-f24",
        "ctrl-f35",
        // Punctuation and symbols.
        "ctrl-/",
        "ctrl-.",
        "ctrl-,",
        "ctrl-;",
        "ctrl-'",
        "ctrl-[",
        "ctrl-]",
        "ctrl-\\",
        "ctrl-=",
        "ctrl--",
        "ctrl-`",
        "ctrl-!",
        "ctrl-@",
        "ctrl-#",
        // Media keys.
        "ctrl-mediaplaypause",
        "ctrl-audiovolumeup",
        "ctrl-audiovolumedown",
        "ctrl-audiovolumemute",
        "ctrl-mediastop",
        "ctrl-medianexttrack",
        "ctrl-mediaprevioustrack",
        "ctrl-play",
        "ctrl-volumeup",
        // Navigation, editing, lock, and whitespace keys.
        "ctrl-space",
        "ctrl-tab",
        "ctrl-enter",
        "ctrl-return",
        "ctrl-escape",
        "ctrl-esc",
        "ctrl-backspace",
        "ctrl-delete",
        "ctrl-insert",
        "ctrl-home",
        "ctrl-end",
        "ctrl-pageup",
        "ctrl-pagedown",
        "ctrl-up",
        "ctrl-down",
        "ctrl-left",
        "ctrl-right",
        "ctrl-capslock",
        "ctrl-numlock",
        "ctrl-printscreen",
        // Non-ASCII letters/characters.
        "ctrl-é",
        "ctrl-ü",
        "ctrl-あ",
    ];
    for raw in unsupported_key_cases {
        assert_eq!(
            GlobalShortcutChord::parse(raw),
            Err(GlobalShortcutChordError::UnsupportedKey),
            "expected UnsupportedKey for {raw:?}"
        );
    }

    // Malformed hyphen and GPUI test-IME suffix forms must also fail without echoing input.
    for malformed in [
        "-",
        "ctrl-",
        "-a",
        "ctrl--a",
        "ctrl-f-9",
        "ctrl-a->b",
        "ctrl-canary_key_7193",
    ] {
        let err =
            GlobalShortcutChord::parse(malformed).expect_err("malformed chord must be refused");
        let rendered = format!("{err:?} {err}");
        assert!(
            !rendered.contains("canary_key_7193"),
            "GlobalShortcutChordError must never echo input text: {rendered}"
        );
    }
}
