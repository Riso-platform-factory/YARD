//! Cross-platform pure adapter tests for `yard_shell/global_shortcuts` (#77 part B):
//! platform/session selection, key and modifier mapping (`global-hotkey` and X11),
//! US physical key position rules, X11 lock-variant expansion, native status mapping,
//! and native-error privacy.
//!
//! All tests run on every host OS without mutating the process environment
//! (`std::env::set_var` is never called) and without registering any real OS shortcut.
//!
//! Assumed hidden seams in `yard_shell::global_shortcuts_adapters`:
//! - Platform selection:
//!   - `SessionDescription<'a> { os: gpui::OperatingSystem, xdg_session_type: Option<&'a str>, wayland_display: Option<&'a str>, display: Option<&'a str>, x11_reachable: bool }`
//!   - `SelectedBackend::{MacOs, Windows, X11}`
//!   - `select_platform(&SessionDescription<'_>) -> Result<SelectedBackend, GlobalShortcutUnavailable>`
//! - Key and modifier mapping:
//!   - `GlobalHotkeyModifiers { ctrl: bool, alt: bool, shift: bool, super_key: bool }`
//!   - `GlobalHotkeyMapping { code: &'static str, modifiers: GlobalHotkeyModifiers }`
//!     (`code` uses W3C UI Events / `keyboard_types::Code` US-position names:
//!     `"KeyA"`..`"KeyZ"`, `"Digit0"`..`"Digit9"`, `"F1"`..`"F11"`)
//!   - `map_global_hotkey_chord(&GlobalShortcutChord, gpui::OperatingSystem) -> Result<GlobalHotkeyMapping, GlobalShortcutError>`
//!   - `X11ChordMapping { keysym: u32, modifiers: u16 }`
//!     (`ShiftMask = 0x0001`, `ControlMask = 0x0004`, `Mod1Mask = 0x0008`, `Mod4Mask = 0x0040`)
//!   - `map_x11_chord(&GlobalShortcutChord) -> Result<X11ChordMapping, GlobalShortcutError>`
//!   - `x11_lock_variant_masks(base_modifiers: u16, num_lock_mask: u16) -> Vec<u16>`
//! - Status mapping:
//!   - `NativeStatus::{Ok, AlreadyRegistered { detail: Option<String> }, ServiceLost { detail: Option<String> }, OtherFailure { detail: String }}`
//!   - `map_native_register_status(&NativeStatus, owned_by_this_app: bool) -> Result<(), GlobalShortcutError>`
//!   - `map_native_unregister_status(&NativeStatus) -> Result<(), GlobalShortcutError>`
//!   - `classify_x11_error_code(error_code: u8) -> NativeStatus`

#[path = "support/all_threads_lock.rs"]
mod all_threads_lock;

use gpui::OperatingSystem;
use std::collections::HashSet;
use yard_shell::{
    GlobalShortcutChord, GlobalShortcutError, GlobalShortcutUnavailable,
    global_shortcuts_adapters::{
        GlobalHotkeyMapping, GlobalHotkeyModifiers, NativeStatus, SelectedBackend,
        SessionDescription, X11ChordMapping, classify_x11_error_code, map_global_hotkey_chord,
        map_native_register_status, map_native_unregister_status, map_x11_chord, select_platform,
        x11_lock_variant_masks,
    },
};
use yard_test::capture_logs_on_all_threads;

const X11_SHIFT_MASK: u16 = 1 << 0; // 0x0001
const X11_LOCK_MASK: u16 = 1 << 1; // 0x0002 (Caps Lock)
const X11_CONTROL_MASK: u16 = 1 << 2; // 0x0004
const X11_MOD1_MASK: u16 = 1 << 3; // 0x0008 (Alt)
const X11_MOD2_MASK: u16 = 1 << 4; // 0x0010 (typical Num Lock)
const X11_MOD4_MASK: u16 = 1 << 6; // 0x0040 (Super)

const X11_BAD_ACCESS: u8 = 10;

fn chord(raw: &str) -> GlobalShortcutChord {
    GlobalShortcutChord::parse(raw).expect("valid test chord")
}

// ---------------------------------------------------------------------------
// 1. Platform and session selection (pure, no std::env::set_var)
// ---------------------------------------------------------------------------

#[test]
fn platform_selection_handles_macos_windows_x11_wayland_mixed_unknown_missing_and_unreachable() {
    let _lock = all_threads_lock::lock_binary();
    // macOS and Windows select their native global-hotkey backends regardless of X11/Wayland vars.
    assert_eq!(
        select_platform(&SessionDescription {
            os: OperatingSystem::Mac,
            xdg_session_type: None,
            wayland_display: None,
            display: None,
            x11_reachable: false,
        }),
        Ok(SelectedBackend::MacOs),
    );
    assert_eq!(
        select_platform(&SessionDescription {
            os: OperatingSystem::Mac,
            xdg_session_type: Some("wayland"),
            wayland_display: Some("wayland-0"),
            display: Some(":0"),
            x11_reachable: false,
        }),
        Ok(SelectedBackend::MacOs),
        "macOS selection must ignore Linux session variables"
    );
    assert_eq!(
        select_platform(&SessionDescription {
            os: OperatingSystem::Windows,
            xdg_session_type: None,
            wayland_display: None,
            display: None,
            x11_reachable: false,
        }),
        Ok(SelectedBackend::Windows),
    );

    // Unsupported OS targets return UnsupportedPlatform even if DISPLAY is present.
    assert_eq!(
        select_platform(&SessionDescription {
            os: OperatingSystem::FreeBsd,
            xdg_session_type: Some("x11"),
            wayland_display: None,
            display: Some(":0"),
            x11_reachable: true,
        }),
        Err(GlobalShortcutUnavailable::UnsupportedPlatform),
        "FreeBSD is not a supported global-shortcut target in this slice"
    );

    // Pure X11 session with a reachable server selects X11.
    for session_type in [Some("x11"), Some("X11"), Some("  x11  "), None, Some("")] {
        assert_eq!(
            select_platform(&SessionDescription {
                os: OperatingSystem::Linux,
                xdg_session_type: session_type,
                wayland_display: None,
                display: Some(":0"),
                x11_reachable: true,
            }),
            Ok(SelectedBackend::X11),
            "reachable X11 with xdg_session_type={session_type:?} must select X11"
        );
    }

    // Wayland and mixed Wayland+XWayland sessions are ALWAYS unavailable with Wayland,
    // even when DISPLAY is set and an XWayland server is reachable.
    let wayland_cases = [
        (Some("wayland"), Some("wayland-0"), Some(":0"), true),
        (Some("wayland"), None, Some(":0"), true),
        (Some("WAYLAND"), None, Some(":0"), true),
        (Some("wayland"), Some("wayland-0"), None, false),
        (None, Some("wayland-0"), Some(":0"), true),
        (Some("x11"), Some("wayland-0"), Some(":0"), true),
        (Some("x11"), Some("wayland-1"), Some(":1"), false),
        (Some("tty"), Some("wayland-0"), Some(":0"), true),
    ];
    for (xdg_session_type, wayland_display, display, x11_reachable) in wayland_cases {
        assert_eq!(
            select_platform(&SessionDescription {
                os: OperatingSystem::Linux,
                xdg_session_type,
                wayland_display,
                display,
                x11_reachable,
            }),
            Err(GlobalShortcutUnavailable::Wayland),
            "Wayland/mixed session ({xdg_session_type:?}, {wayland_display:?}, {display:?}, {x11_reachable}) must return Wayland"
        );
    }

    // Empty WAYLAND_DISPLAY is treated as unset (not a Wayland session).
    assert_eq!(
        select_platform(&SessionDescription {
            os: OperatingSystem::Linux,
            xdg_session_type: Some("x11"),
            wayland_display: Some(""),
            display: Some(":0"),
            x11_reachable: true,
        }),
        Ok(SelectedBackend::X11),
        "empty WAYLAND_DISPLAY must not falsely trigger Wayland"
    );

    // Unknown or missing session returns UnknownSession.
    let unknown_or_missing_cases = [
        (None, None, None, false),
        (Some(""), None, None, false),
        (Some(""), Some(""), Some(""), false),
        (Some("tty"), None, None, false),
        (Some("tty"), None, Some(":0"), true),
        (Some("mir"), None, Some(":0"), true),
        (Some("unspecified"), None, None, false),
        (Some("unknown-compositor"), None, Some(":0"), false),
    ];
    for (xdg_session_type, wayland_display, display, x11_reachable) in unknown_or_missing_cases {
        assert_eq!(
            select_platform(&SessionDescription {
                os: OperatingSystem::Linux,
                xdg_session_type,
                wayland_display,
                display,
                x11_reachable,
            }),
            Err(GlobalShortcutUnavailable::UnknownSession),
            "unknown/missing session ({xdg_session_type:?}, {wayland_display:?}, {display:?}) must return UnknownSession"
        );
    }

    // X11 with no reachable server (or missing/empty DISPLAY under XDG_SESSION_TYPE=x11) -> NoService.
    let unreachable_x11_cases = [
        (Some("x11"), Some(":99"), false),
        (Some("x11"), None, false),
        (Some("x11"), Some(""), false),
        (Some("x11"), Some("   "), false),
        (None, Some(":99"), false),
    ];
    for (xdg_session_type, display, x11_reachable) in unreachable_x11_cases {
        assert_eq!(
            select_platform(&SessionDescription {
                os: OperatingSystem::Linux,
                xdg_session_type,
                wayland_display: None,
                display,
                x11_reachable,
            }),
            Err(GlobalShortcutUnavailable::NoService),
            "unreachable X11 ({xdg_session_type:?}, {display:?}) must return NoService"
        );
    }
}

// ---------------------------------------------------------------------------
// 2. Key and modifier mapping (`global-hotkey` on macOS/Windows and X11)
// ---------------------------------------------------------------------------

#[test]
fn maps_every_allowed_key_to_global_hotkey_code_and_x11_keysym() {
    let _lock = all_threads_lock::lock_binary();
    let mut global_hotkey_codes = HashSet::new();
    let mut x11_keysyms = HashSet::new();

    // All 26 ASCII letters a..=z -> KeyA..KeyZ and XK_a (0x0061)..XK_z (0x007a).
    for letter in b'a'..=b'z' {
        let ch = letter as char;
        let expected_code = format!("Key{}", ch.to_ascii_uppercase());
        let expected_keysym = u32::from(letter);
        let parsed = chord(&format!("ctrl-{ch}"));

        for os in [OperatingSystem::Mac, OperatingSystem::Windows] {
            let mapped = map_global_hotkey_chord(&parsed, os)
                .unwrap_or_else(|err| panic!("letter {ch} must map on {os:?}: {err:?}"));
            assert_eq!(mapped.code, expected_code, "letter {ch} on {os:?}");
            assert_eq!(
                mapped.modifiers,
                GlobalHotkeyModifiers {
                    ctrl: true,
                    alt: false,
                    shift: false,
                    super_key: false,
                }
            );
            global_hotkey_codes.insert(mapped.code);
        }

        let x11 = map_x11_chord(&parsed)
            .unwrap_or_else(|err| panic!("letter {ch} must map on X11: {err:?}"));
        assert_eq!(
            x11,
            X11ChordMapping {
                keysym: expected_keysym,
                modifiers: X11_CONTROL_MASK,
            },
            "letter {ch} on X11"
        );
        x11_keysyms.insert(x11.keysym);
    }

    // All 10 ASCII digits 0..=9 -> Digit0..Digit9 (never Numpad) and XK_0 (0x0030)..XK_9 (0x0039).
    for digit in b'0'..=b'9' {
        let ch = digit as char;
        let expected_code = format!("Digit{ch}");
        let expected_keysym = u32::from(digit);
        let parsed = chord(&format!("alt-{ch}"));

        for os in [OperatingSystem::Mac, OperatingSystem::Windows] {
            let mapped = map_global_hotkey_chord(&parsed, os)
                .unwrap_or_else(|err| panic!("digit {ch} must map on {os:?}: {err:?}"));
            assert_eq!(mapped.code, expected_code, "digit {ch} on {os:?}");
            assert_eq!(
                mapped.modifiers,
                GlobalHotkeyModifiers {
                    ctrl: false,
                    alt: true,
                    shift: false,
                    super_key: false,
                }
            );
            global_hotkey_codes.insert(mapped.code);
        }

        let x11 = map_x11_chord(&parsed)
            .unwrap_or_else(|err| panic!("digit {ch} must map on X11: {err:?}"));
        assert_eq!(
            x11,
            X11ChordMapping {
                keysym: expected_keysym,
                modifiers: X11_MOD1_MASK,
            },
            "digit {ch} on X11"
        );
        x11_keysyms.insert(x11.keysym);
    }

    // All 11 function keys F1..=F11 -> F1..F11 and XK_F1 (0xffbe)..XK_F11 (0xffc8).
    for number in 1u32..=11 {
        let expected_code = format!("F{number}");
        let expected_keysym = 0xffbe + (number - 1);
        let parsed = chord(&format!("ctrl-alt-f{number}"));

        for os in [OperatingSystem::Mac, OperatingSystem::Windows] {
            let mapped = map_global_hotkey_chord(&parsed, os)
                .unwrap_or_else(|err| panic!("F{number} must map on {os:?}: {err:?}"));
            assert_eq!(mapped.code, expected_code, "F{number} on {os:?}");
            assert_eq!(
                mapped.modifiers,
                GlobalHotkeyModifiers {
                    ctrl: true,
                    alt: true,
                    shift: false,
                    super_key: false,
                }
            );
            global_hotkey_codes.insert(mapped.code);
        }

        let parsed = chord(&format!("ctrl-alt-shift-f{number}"));
        let x11 = map_x11_chord(&parsed)
            .unwrap_or_else(|err| panic!("F{number} must map on X11: {err:?}"));
        assert_eq!(
            x11,
            X11ChordMapping {
                keysym: expected_keysym,
                modifiers: X11_CONTROL_MASK | X11_MOD1_MASK | X11_SHIFT_MASK,
            },
            "F{number} on X11"
        );
        x11_keysyms.insert(x11.keysym);
    }

    // All 47 allowed keys map to distinct native codes and keysyms.
    assert_eq!(global_hotkey_codes.len(), 26 + 10 + 11);
    assert_eq!(x11_keysyms.len(), 26 + 10 + 11);
}

#[test]
fn maps_every_allowed_modifier_combination_and_enforces_us_position_rule() {
    let _lock = all_threads_lock::lock_binary();
    // Exhaustively check all 14 valid non-Shift-only combinations of {ctrl, alt, platform, shift}.
    let modifier_cases = [
        ("ctrl-k", true, false, false, false, X11_CONTROL_MASK),
        ("alt-k", false, true, false, false, X11_MOD1_MASK),
        ("cmd-k", false, false, false, true, X11_MOD4_MASK),
        (
            "ctrl-shift-k",
            true,
            false,
            true,
            false,
            X11_CONTROL_MASK | X11_SHIFT_MASK,
        ),
        (
            "alt-shift-k",
            false,
            true,
            true,
            false,
            X11_MOD1_MASK | X11_SHIFT_MASK,
        ),
        (
            "cmd-shift-k",
            false,
            false,
            true,
            true,
            X11_MOD4_MASK | X11_SHIFT_MASK,
        ),
        (
            "ctrl-alt-k",
            true,
            true,
            false,
            false,
            X11_CONTROL_MASK | X11_MOD1_MASK,
        ),
        (
            "ctrl-cmd-k",
            true,
            false,
            false,
            true,
            X11_CONTROL_MASK | X11_MOD4_MASK,
        ),
        (
            "alt-cmd-k",
            false,
            true,
            false,
            true,
            X11_MOD1_MASK | X11_MOD4_MASK,
        ),
        (
            "ctrl-alt-shift-k",
            true,
            true,
            true,
            false,
            X11_CONTROL_MASK | X11_MOD1_MASK | X11_SHIFT_MASK,
        ),
        (
            "ctrl-cmd-shift-k",
            true,
            false,
            true,
            true,
            X11_CONTROL_MASK | X11_MOD4_MASK | X11_SHIFT_MASK,
        ),
        (
            "alt-cmd-shift-k",
            false,
            true,
            true,
            true,
            X11_MOD1_MASK | X11_MOD4_MASK | X11_SHIFT_MASK,
        ),
        (
            "ctrl-alt-cmd-k",
            true,
            true,
            false,
            true,
            X11_CONTROL_MASK | X11_MOD1_MASK | X11_MOD4_MASK,
        ),
        (
            "ctrl-alt-cmd-shift-k",
            true,
            true,
            true,
            true,
            X11_CONTROL_MASK | X11_MOD1_MASK | X11_MOD4_MASK | X11_SHIFT_MASK,
        ),
    ];

    for (raw, ctrl, alt, shift, super_key, x11_mask) in modifier_cases {
        let parsed = chord(raw);
        let expected_gh = GlobalHotkeyMapping {
            code: "KeyK",
            modifiers: GlobalHotkeyModifiers {
                ctrl,
                alt,
                shift,
                super_key,
            },
        };
        assert_eq!(
            map_global_hotkey_chord(&parsed, OperatingSystem::Mac),
            Ok(expected_gh),
            "macOS mapping for {raw}"
        );
        assert_eq!(
            map_global_hotkey_chord(&parsed, OperatingSystem::Windows),
            if super_key {
                Err(GlobalShortcutError::InvalidChord)
            } else {
                Ok(expected_gh)
            },
            "Windows mapping for {raw}"
        );
        assert_eq!(
            map_x11_chord(&parsed),
            Ok(X11ChordMapping {
                keysym: u32::from(b'k'),
                modifiers: x11_mask,
            }),
            "X11 mapping for {raw}"
        );
    }

    // Platform modifier aliases (cmd / win / super) produce identical native mappings.
    for os in [OperatingSystem::Mac, OperatingSystem::Windows] {
        assert_eq!(
            map_global_hotkey_chord(&chord("cmd-f9"), os),
            map_global_hotkey_chord(&chord("win-f9"), os),
        );
        assert_eq!(
            map_global_hotkey_chord(&chord("cmd-f9"), os),
            map_global_hotkey_chord(&chord("super-f9"), os),
        );
    }
    assert_eq!(
        map_x11_chord(&chord("cmd-f9")),
        map_x11_chord(&chord("super-f9")),
    );

    // US position rule:
    // 1. Shift is purely a modifier bit and never transforms the base key code or X11 keysym
    //    (e.g. ctrl-shift-a still maps to KeyA / XK_a 0x61, never XK_A 0x41; ctrl-shift-1 still
    //    maps to Digit1 / XK_1 0x31, never '!' 0x21 or Numpad1).
    let unshifted_a = chord("ctrl-a");
    let shifted_a = chord("ctrl-shift-a");
    assert_eq!(
        map_global_hotkey_chord(&unshifted_a, OperatingSystem::Mac)
            .unwrap()
            .code,
        map_global_hotkey_chord(&shifted_a, OperatingSystem::Mac)
            .unwrap()
            .code,
        "Shift must not change the US physical key code for letters"
    );
    assert_eq!(
        map_x11_chord(&unshifted_a).unwrap().keysym,
        map_x11_chord(&shifted_a).unwrap().keysym,
        "Shift must not turn XK_a (0x61) into XK_A (0x41)"
    );
    assert_eq!(
        map_x11_chord(&shifted_a).unwrap().modifiers,
        X11_CONTROL_MASK | X11_SHIFT_MASK,
    );

    let shifted_one = chord("ctrl-shift-1");
    assert_eq!(
        map_global_hotkey_chord(&shifted_one, OperatingSystem::Windows).unwrap(),
        GlobalHotkeyMapping {
            code: "Digit1",
            modifiers: GlobalHotkeyModifiers {
                ctrl: true,
                alt: false,
                shift: true,
                super_key: false,
            },
        },
        "ctrl-shift-1 must map to top-row US Digit1 + CONTROL|SHIFT"
    );
    assert_eq!(
        map_x11_chord(&shifted_one).unwrap(),
        X11ChordMapping {
            keysym: u32::from(b'1'),
            modifiers: X11_CONTROL_MASK | X11_SHIFT_MASK,
        },
        "ctrl-shift-1 on X11 must map to XK_1 (0x31) + ControlMask|ShiftMask"
    );

    // 2. Uppercase chord tokens never imply Shift and map to the same US key position.
    let upper = chord("CTRL-ALT-Z");
    let lower = chord("ctrl-alt-z");
    assert_eq!(
        map_global_hotkey_chord(&upper, OperatingSystem::Mac),
        map_global_hotkey_chord(&lower, OperatingSystem::Mac),
    );
    assert!(
        !map_global_hotkey_chord(&upper, OperatingSystem::Mac)
            .unwrap()
            .modifiers
            .shift
    );
    assert_eq!(map_x11_chord(&upper), map_x11_chord(&lower));
    assert_eq!(map_x11_chord(&upper).unwrap().keysym, u32::from(b'z'));

    // 3. Layout-swapped US positions (A/Q, Z/Y, W/Z, M) keep their US physical code names.
    for (raw, expected_code, expected_keysym) in [
        ("ctrl-alt-q", "KeyQ", u32::from(b'q')),
        ("ctrl-alt-w", "KeyW", u32::from(b'w')),
        ("ctrl-alt-y", "KeyY", u32::from(b'y')),
        ("ctrl-alt-z", "KeyZ", u32::from(b'z')),
    ] {
        assert_eq!(
            map_global_hotkey_chord(&chord(raw), OperatingSystem::Mac)
                .unwrap()
                .code,
            expected_code
        );
        assert_eq!(map_x11_chord(&chord(raw)).unwrap().keysym, expected_keysym);
    }

    // X11 lock-variant expansion covers base, Caps Lock, Num Lock, and both, without duplicates.
    let base = X11_CONTROL_MASK | X11_MOD1_MASK;
    assert_eq!(
        x11_lock_variant_masks(base, X11_MOD2_MASK),
        vec![
            base,
            base | X11_LOCK_MASK,
            base | X11_MOD2_MASK,
            base | X11_LOCK_MASK | X11_MOD2_MASK,
        ],
        "X11 must expand base mask with Caps Lock and Num Lock variants"
    );
    assert_eq!(
        x11_lock_variant_masks(base, 0),
        vec![base, base | X11_LOCK_MASK],
        "missing Num Lock modifier must deduplicate to 2 variants"
    );
    assert_eq!(
        x11_lock_variant_masks(base, X11_LOCK_MASK),
        vec![base, base | X11_LOCK_MASK],
        "Num Lock aliasing LockMask must deduplicate cleanly"
    );
}

// ---------------------------------------------------------------------------
// 3. Status mapping and native-error privacy
// ---------------------------------------------------------------------------

#[test]
fn maps_native_statuses_and_never_leaks_native_error_text_in_display_or_logs() {
    let _lock = all_threads_lock::lock_binary();
    const CANARY_CARBON: &str = "OSStatus(-9878): CANARY_CARBON_ALREADY_REG_9911";
    const CANARY_WIN32: &str = "Win32(1409): CANARY_WIN32_HOTKEY_CONFLICT_8822";
    const CANARY_OTHER: &str = "HIToolboxRegisterFail: CANARY_OS_SECRET_7733";
    const CANARY_LOST: &str = "X11 broken pipe /tmp/.X11-unix/X99 CANARY_SOCK_6644";
    const CANARY_UNREG: &str = "UnregisterHotKey err=1419 CANARY_UNREG_5555";
    const ALL_CANARIES: [&str; 5] = [
        CANARY_CARBON,
        CANARY_WIN32,
        CANARY_OTHER,
        CANARY_LOST,
        CANARY_UNREG,
    ];

    capture_logs_on_all_threads(|trace| {
        assert_eq!(map_native_register_status(&NativeStatus::Ok, false), Ok(()));
        assert_eq!(map_native_register_status(&NativeStatus::Ok, true), Ok(()));
        assert_eq!(map_native_unregister_status(&NativeStatus::Ok), Ok(()));

        // Native "already registered" maps to Conflict when another app holds it,
        // and AlreadyRegistered when this app already holds it.
        let conflict = map_native_register_status(
            &NativeStatus::AlreadyRegistered {
                detail: Some(CANARY_WIN32.to_owned()),
            },
            false,
        )
        .expect_err("another app holding chord must map to Conflict");
        assert_eq!(conflict, GlobalShortcutError::Conflict);

        let own_duplicate = map_native_register_status(
            &NativeStatus::AlreadyRegistered {
                detail: Some(CANARY_CARBON.to_owned()),
            },
            true,
        )
        .expect_err("this app already holding chord must map to AlreadyRegistered");
        assert_eq!(own_duplicate, GlobalShortcutError::AlreadyRegistered);

        // X11 BadAccess (10) classifies as AlreadyRegistered; other X11 codes classify as OtherFailure.
        let x11_access = classify_x11_error_code(X11_BAD_ACCESS);
        assert_eq!(
            map_native_register_status(&x11_access, false),
            Err(GlobalShortcutError::Conflict)
        );
        assert_eq!(
            map_native_register_status(&x11_access, true),
            Err(GlobalShortcutError::AlreadyRegistered)
        );
        for other_x11_code in [2u8, 3, 11, 16] {
            let status = classify_x11_error_code(other_x11_code);
            assert_eq!(
                map_native_register_status(&status, false),
                Err(GlobalShortcutError::Failed),
                "X11 error code {other_x11_code} must map to Failed"
            );
        }

        // Lost native service maps to Unavailable(NoService).
        let lost = map_native_register_status(
            &NativeStatus::ServiceLost {
                detail: Some(CANARY_LOST.to_owned()),
            },
            false,
        )
        .expect_err("lost service must map to Unavailable(NoService)");
        assert_eq!(
            lost,
            GlobalShortcutError::Unavailable(GlobalShortcutUnavailable::NoService)
        );

        // Any other native failure maps to Failed.
        let failed = map_native_register_status(
            &NativeStatus::OtherFailure {
                detail: CANARY_OTHER.to_owned(),
            },
            false,
        )
        .expect_err("other native failure must map to Failed");
        assert_eq!(failed, GlobalShortcutError::Failed);

        let unreg_failed = map_native_unregister_status(&NativeStatus::OtherFailure {
            detail: CANARY_UNREG.to_owned(),
        })
        .expect_err("native unregister failure must map to Failed");
        assert_eq!(unreg_failed, GlobalShortcutError::Failed);

        // No native error text may leak into Display or Debug of any returned error.
        for err in [conflict, own_duplicate, lost, failed, unreg_failed] {
            let rendered = format!("{err} | {err:?}");
            for canary in ALL_CANARIES {
                assert!(
                    !rendered.contains(canary),
                    "GlobalShortcutError leaked native error text {canary:?}: {rendered}"
                );
            }
        }

        // No native error text may leak into any lifecycle trace line or diagnostic log record.
        for line in trace.lines() {
            let rendered = format!("{} {:?} {:?}", line.target, line.message, line.fields);
            for canary in ALL_CANARIES {
                assert!(
                    !rendered.contains(canary),
                    "lifecycle trace leaked native error text {canary:?}: {rendered}"
                );
            }
        }
        for record in trace.records() {
            let rendered = format!("{} {}", record.target, record.message);
            for canary in ALL_CANARIES {
                assert!(
                    !rendered.contains(canary),
                    "diagnostic log leaked native error text {canary:?}: {rendered}"
                );
            }
        }
    });
}

// The X11 adapter must reject server SwitchScreen chords even without a server.
#[test]
fn x11_switch_vt_f1_is_a_conflict() {
    let _lock = all_threads_lock::lock_binary();
    assert_eq!(
        map_x11_chord(&chord("ctrl-alt-f1")),
        Err(GlobalShortcutError::Conflict)
    );
}

#[test]
fn x11_switch_vt_f9_is_a_conflict() {
    let _lock = all_threads_lock::lock_binary();
    assert_eq!(
        map_x11_chord(&chord("ctrl-alt-f9")),
        Err(GlobalShortcutError::Conflict)
    );
}

#[test]
fn x11_switch_vt_f12_remains_an_invalid_chord() {
    let _lock = all_threads_lock::lock_binary();
    assert_eq!(
        GlobalShortcutChord::parse("ctrl-alt-f12")
            .map_err(|_| GlobalShortcutError::InvalidChord)
            .and_then(|parsed| map_x11_chord(&parsed)),
        Err(GlobalShortcutError::InvalidChord)
    );
}

#[test]
fn switch_vt_exception_is_x11_only_and_requires_both_modifiers_without_shift() {
    let _lock = all_threads_lock::lock_binary();
    for raw in ["ctrl-alt-shift-f9", "ctrl-f9", "alt-f9"] {
        assert!(map_x11_chord(&chord(raw)).is_ok(), "{raw}");
    }
    for os in [OperatingSystem::Mac, OperatingSystem::Windows] {
        for raw in ["ctrl-alt-f1", "ctrl-alt-f9"] {
            assert!(
                map_global_hotkey_chord(&chord(raw), os).is_ok(),
                "{os:?}: {raw}"
            );
        }
    }
}
