#![cfg(feature = "dev")]

//! Entry-by-entry Windows and macOS key-table tests for `yard_shell/global_shortcuts` (#77 part B).
//!
//! Verifies every allowed chord key (26 ASCII letters `a`..=`z`, 10 digits `0`..=`9`,
//! and 11 function keys `f1`..=`f11`) for both macOS and Windows against `global-hotkey`
//! 0.11's key code names (and directly against `global_hotkey::hotkey::Code` on macOS
//! and Windows targets), plus every Windows US Set 1 scan code and `MapVirtualKeyW`
//! `VK_*` / `VK_OEM_*` mapping entry.
//!
//! Assumed hidden seams in `yard_shell::global_shortcuts_adapters`:
//! - Existing: `map_global_hotkey_chord(&GlobalShortcutChord, gpui::OperatingSystem) -> Result<GlobalHotkeyMapping, GlobalShortcutError>`
//! - New: `pub fn windows_us_scan_code(chord: &GlobalShortcutChord) -> Option<u32>`
//!   Returns the IBM PC/AT Set 1 US scan code for letters (`a`..=`z`) and digits (`0`..=`9`),
//!   and `None` for `f1`..=`f11` (which pass directly as `Code::F1`..`Code::F11`).
//! - New: `pub fn windows_vk_to_global_hotkey_code(virtual_key: u32) -> Option<&'static str>`
//!   Maps a Win32 virtual key returned by `MapVirtualKeyW` (`VK_A`..`VK_Z`, `VK_0`..`VK_9`,
//!   and the 12 `VK_OEM_*` layout-remapped keys) to its `global-hotkey` 0.11 `Code` name.

use gpui::OperatingSystem;
use std::collections::HashSet;
use yard_shell::{
    GlobalShortcutChord,
    global_shortcuts_adapters::{
        map_global_hotkey_chord, windows_us_scan_code, windows_vk_to_global_hotkey_code,
    },
};

#[cfg(any(target_os = "macos", windows))]
use global_hotkey::hotkey::{Code, HotKey, Modifiers};

struct KeyEntry {
    chord_key: &'static str,
    gh_code_name: &'static str,
    windows_scan: Option<u32>,
    windows_vk: Option<u32>,
    #[cfg(any(target_os = "macos", windows))]
    gh_code: Code,
}

macro_rules! entry {
    ($chord_key:expr, $gh_code_name:expr, $scan:expr, $vk:expr, $variant:ident) => {
        KeyEntry {
            chord_key: $chord_key,
            gh_code_name: $gh_code_name,
            windows_scan: $scan,
            windows_vk: $vk,
            #[cfg(any(target_os = "macos", windows))]
            gh_code: Code::$variant,
        }
    };
}

const ALL_KEY_ENTRIES: [KeyEntry; 47] = [
    // 26 ASCII letters (a..=z) with IBM PC/AT Set 1 US scan codes and Win32 VK_A..VK_Z.
    entry!("a", "KeyA", Some(0x1e), Some(0x41), KeyA),
    entry!("b", "KeyB", Some(0x30), Some(0x42), KeyB),
    entry!("c", "KeyC", Some(0x2e), Some(0x43), KeyC),
    entry!("d", "KeyD", Some(0x20), Some(0x44), KeyD),
    entry!("e", "KeyE", Some(0x12), Some(0x45), KeyE),
    entry!("f", "KeyF", Some(0x21), Some(0x46), KeyF),
    entry!("g", "KeyG", Some(0x22), Some(0x47), KeyG),
    entry!("h", "KeyH", Some(0x23), Some(0x48), KeyH),
    entry!("i", "KeyI", Some(0x17), Some(0x49), KeyI),
    entry!("j", "KeyJ", Some(0x24), Some(0x4a), KeyJ),
    entry!("k", "KeyK", Some(0x25), Some(0x4b), KeyK),
    entry!("l", "KeyL", Some(0x26), Some(0x4c), KeyL),
    entry!("m", "KeyM", Some(0x32), Some(0x4d), KeyM),
    entry!("n", "KeyN", Some(0x31), Some(0x4e), KeyN),
    entry!("o", "KeyO", Some(0x18), Some(0x4f), KeyO),
    entry!("p", "KeyP", Some(0x19), Some(0x50), KeyP),
    entry!("q", "KeyQ", Some(0x10), Some(0x51), KeyQ),
    entry!("r", "KeyR", Some(0x13), Some(0x52), KeyR),
    entry!("s", "KeyS", Some(0x1f), Some(0x53), KeyS),
    entry!("t", "KeyT", Some(0x14), Some(0x54), KeyT),
    entry!("u", "KeyU", Some(0x16), Some(0x55), KeyU),
    entry!("v", "KeyV", Some(0x2f), Some(0x56), KeyV),
    entry!("w", "KeyW", Some(0x11), Some(0x57), KeyW),
    entry!("x", "KeyX", Some(0x2d), Some(0x58), KeyX),
    entry!("y", "KeyY", Some(0x15), Some(0x59), KeyY),
    entry!("z", "KeyZ", Some(0x2c), Some(0x5a), KeyZ),
    // 10 top-row digits (0..=9) with US Set 1 scan codes and Win32 VK_0..VK_9.
    entry!("0", "Digit0", Some(0x0b), Some(0x30), Digit0),
    entry!("1", "Digit1", Some(0x02), Some(0x31), Digit1),
    entry!("2", "Digit2", Some(0x03), Some(0x32), Digit2),
    entry!("3", "Digit3", Some(0x04), Some(0x33), Digit3),
    entry!("4", "Digit4", Some(0x05), Some(0x34), Digit4),
    entry!("5", "Digit5", Some(0x06), Some(0x35), Digit5),
    entry!("6", "Digit6", Some(0x07), Some(0x36), Digit6),
    entry!("7", "Digit7", Some(0x08), Some(0x37), Digit7),
    entry!("8", "Digit8", Some(0x09), Some(0x38), Digit8),
    entry!("9", "Digit9", Some(0x0a), Some(0x39), Digit9),
    // 11 function keys (f1..=f11) pass straight to global-hotkey Code::F1..Code::F11.
    entry!("f1", "F1", None, None, F1),
    entry!("f2", "F2", None, None, F2),
    entry!("f3", "F3", None, None, F3),
    entry!("f4", "F4", None, None, F4),
    entry!("f5", "F5", None, None, F5),
    entry!("f6", "F6", None, None, F6),
    entry!("f7", "F7", None, None, F7),
    entry!("f8", "F8", None, None, F8),
    entry!("f9", "F9", None, None, F9),
    entry!("f10", "F10", None, None, F10),
    entry!("f11", "F11", None, None, F11),
];

struct WindowsOemEntry {
    vk: u32,
    gh_code_name: &'static str,
    #[cfg(any(target_os = "macos", windows))]
    gh_code: Code,
}

macro_rules! oem_entry {
    ($vk:expr, $gh_code_name:expr, $variant:ident) => {
        WindowsOemEntry {
            vk: $vk,
            gh_code_name: $gh_code_name,
            #[cfg(any(target_os = "macos", windows))]
            gh_code: Code::$variant,
        }
    };
}

// Every VK_OEM_* code that MapVirtualKeyW can return for a US letter/digit scan code on
// non-US Windows layouts (e.g. AZERTY/QWERTZ/Nordic), matched against global-hotkey 0.11's
// `windows/mod.rs::key_to_vk`.
const WINDOWS_OEM_ENTRIES: [WindowsOemEntry; 12] = [
    oem_entry!(0xba, "Semicolon", Semicolon),
    oem_entry!(0xbb, "Equal", Equal),
    oem_entry!(0xbc, "Comma", Comma),
    oem_entry!(0xbd, "Minus", Minus),
    oem_entry!(0xbe, "Period", Period),
    oem_entry!(0xbf, "Slash", Slash),
    oem_entry!(0xc0, "Backquote", Backquote),
    oem_entry!(0xdb, "BracketLeft", BracketLeft),
    oem_entry!(0xdc, "Backslash", Backslash),
    oem_entry!(0xdd, "BracketRight", BracketRight),
    oem_entry!(0xde, "Quote", Quote),
    oem_entry!(0xe2, "IntlBackslash", IntlBackslash),
];

#[test]
fn every_macos_and_windows_key_table_entry_matches_global_hotkey_0_11() {
    let mut seen_scans = HashSet::new();
    let mut seen_codes = HashSet::new();

    for entry in &ALL_KEY_ENTRIES {
        let chord = GlobalShortcutChord::parse(&format!("ctrl-alt-{}", entry.chord_key))
            .unwrap_or_else(|err| panic!("parse chord for {:?}: {err:?}", entry.chord_key));

        // 1. macOS key mapping entry.
        let mac = map_global_hotkey_chord(&chord, OperatingSystem::Mac).unwrap_or_else(|err| {
            panic!("macOS mapping failed for {:?}: {err:?}", entry.chord_key)
        });
        assert_eq!(
            mac.code, entry.gh_code_name,
            "macOS global-hotkey code mismatch for {:?}",
            entry.chord_key
        );

        // 2. Windows key mapping entry.
        let win = map_global_hotkey_chord(&chord, OperatingSystem::Windows).unwrap_or_else(|err| {
            panic!("Windows mapping failed for {:?}: {err:?}", entry.chord_key)
        });
        assert_eq!(
            win.code, entry.gh_code_name,
            "Windows global-hotkey code mismatch for {:?}",
            entry.chord_key
        );

        // 3. Windows US Set 1 scan code table entry.
        let scan = windows_us_scan_code(&chord);
        assert_eq!(
            scan, entry.windows_scan,
            "Windows US scan code mismatch for {:?}",
            entry.chord_key
        );
        if let Some(scan_code) = scan {
            assert!(
                seen_scans.insert(scan_code),
                "duplicate Windows scan code 0x{scan_code:02x} for {:?}",
                entry.chord_key
            );
        }

        // 4. Windows virtual key -> global-hotkey Code table entry.
        if let Some(vk) = entry.windows_vk {
            assert_eq!(
                windows_vk_to_global_hotkey_code(vk),
                Some(entry.gh_code_name),
                "Windows VK 0x{vk:02x} mapping mismatch for {:?}",
                entry.chord_key
            );
        }

        // 5. On macOS and Windows targets, verify direct round-trip into global-hotkey 0.11's Code
        //    enum and HotKey constructor (without registering anything with the OS).
        #[cfg(any(target_os = "macos", windows))]
        {
            let parsed_mac: Code = mac.code.parse().unwrap_or_else(|err| {
                panic!(
                    "macOS code {:?} failed to parse into global_hotkey::hotkey::Code: {err:?}",
                    mac.code
                )
            });
            let parsed_win: Code = win.code.parse().unwrap_or_else(|err| {
                panic!(
                    "Windows code {:?} failed to parse into global_hotkey::hotkey::Code: {err:?}",
                    win.code
                )
            });
            assert_eq!(
                parsed_mac, entry.gh_code,
                "macOS Code variant for {:?}",
                entry.chord_key
            );
            assert_eq!(
                parsed_win, entry.gh_code,
                "Windows Code variant for {:?}",
                entry.chord_key
            );
            let hotkey = HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), parsed_mac);
            assert_eq!(hotkey.key, entry.gh_code);
            assert!(!hotkey.repeat, "HotKey::new must default to repeat = false");
        }

        assert!(
            seen_codes.insert(entry.gh_code_name),
            "duplicate global-hotkey code {:?}",
            entry.gh_code_name
        );
    }

    assert_eq!(seen_codes.len(), 26 + 10 + 11);
    assert_eq!(seen_scans.len(), 26 + 10);

    // Every Windows VK_OEM_* fallback entry maps to the exact global-hotkey 0.11 Code.
    for oem in &WINDOWS_OEM_ENTRIES {
        let mapped = windows_vk_to_global_hotkey_code(oem.vk);
        assert_eq!(
            mapped,
            Some(oem.gh_code_name),
            "Windows VK_OEM 0x{:02x} must map to {:?}",
            oem.vk,
            oem.gh_code_name
        );
        #[cfg(any(target_os = "macos", windows))]
        {
            let parsed: Code = oem.gh_code_name.parse().unwrap_or_else(|err| {
                panic!(
                    "Windows VK_OEM code {:?} failed to parse into global_hotkey::hotkey::Code: {err:?}",
                    oem.gh_code_name
                )
            });
            assert_eq!(parsed, oem.gh_code);
        }
    }

    // Unmapped Windows virtual keys must be rejected cleanly with None.
    for invalid_vk in [0x00u32, 0x01, 0x20, 0x40, 0x5b, 0xff] {
        assert_eq!(
            windows_vk_to_global_hotkey_code(invalid_vk),
            None,
            "unmapped Windows VK 0x{invalid_vk:02x} must return None"
        );
    }
}
