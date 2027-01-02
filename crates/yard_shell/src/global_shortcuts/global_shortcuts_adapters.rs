//! Platform and protocol mappings shared with the adapter tests.

#[cfg(any(target_os = "linux", test, feature = "test-support"))]
use super::GlobalShortcutUnavailable;
use super::{
    GlobalShortcutChord, GlobalShortcutError,
    chord::{ALT, CTRL, PLATFORM, SHIFT},
};
use gpui::OperatingSystem;

#[cfg(any(target_os = "linux", test, feature = "test-support"))]
pub struct SessionDescription<'a> {
    pub os: OperatingSystem,
    pub xdg_session_type: Option<&'a str>,
    pub wayland_display: Option<&'a str>,
    pub display: Option<&'a str>,
    pub x11_reachable: bool,
}

#[cfg(any(target_os = "linux", test, feature = "test-support"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectedBackend {
    MacOs,
    Windows,
    X11,
    Portal,
}

#[cfg(any(test, feature = "test-support"))]
pub fn select_platform(
    session: &SessionDescription<'_>,
) -> Result<SelectedBackend, GlobalShortcutUnavailable> {
    let selected = select_candidate(session)?;
    if selected == SelectedBackend::X11 && !session.x11_reachable {
        return Err(GlobalShortcutUnavailable::NoService);
    }
    Ok(selected)
}

#[cfg(any(target_os = "linux", test, feature = "test-support"))]
pub(super) fn select_candidate(
    session: &SessionDescription<'_>,
) -> Result<SelectedBackend, GlobalShortcutUnavailable> {
    use GlobalShortcutUnavailable::{NoService, UnknownSession, UnsupportedPlatform, Wayland};
    match session.os {
        OperatingSystem::Mac => return Ok(SelectedBackend::MacOs),
        OperatingSystem::Windows => return Ok(SelectedBackend::Windows),
        OperatingSystem::Linux => {}
        _ => return Err(UnsupportedPlatform),
    }
    let session_type = nonempty(session.xdg_session_type);
    let display = nonempty(session.display);
    if session_type.is_some_and(|value| value.eq_ignore_ascii_case("wayland"))
        || nonempty(session.wayland_display).is_some()
    {
        return Err(Wayland);
    }
    if !(session_type.is_some_and(|value| value.eq_ignore_ascii_case("x11"))
        || (session_type.is_none() && display.is_some()))
    {
        return Err(UnknownSession);
    }
    if display.is_none() {
        return Err(NoService);
    }
    Ok(SelectedBackend::X11)
}

#[cfg(any(target_os = "linux", test, feature = "test-support"))]
fn nonempty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlobalHotkeyModifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub super_key: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlobalHotkeyMapping {
    pub code: &'static str,
    pub modifiers: GlobalHotkeyModifiers,
}

const LETTERS: [&str; 26] = [
    "KeyA", "KeyB", "KeyC", "KeyD", "KeyE", "KeyF", "KeyG", "KeyH", "KeyI", "KeyJ", "KeyK", "KeyL",
    "KeyM", "KeyN", "KeyO", "KeyP", "KeyQ", "KeyR", "KeyS", "KeyT", "KeyU", "KeyV", "KeyW", "KeyX",
    "KeyY", "KeyZ",
];
const DIGITS: [&str; 10] = [
    "Digit0", "Digit1", "Digit2", "Digit3", "Digit4", "Digit5", "Digit6", "Digit7", "Digit8",
    "Digit9",
];
const FUNCTION: [&str; 11] = [
    "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11",
];
pub fn map_global_hotkey_chord(
    chord: &GlobalShortcutChord,
    os: OperatingSystem,
) -> Result<GlobalHotkeyMapping, GlobalShortcutError> {
    let super_key = chord.has(PLATFORM);
    if os == OperatingSystem::Windows && super_key {
        return Err(GlobalShortcutError::InvalidChord);
    }
    let code = match key(chord) {
        Key::Letter(index) => LETTERS[index],
        Key::Digit(index) => DIGITS[index],
        Key::Function(index) => FUNCTION[index],
    };
    Ok(GlobalHotkeyMapping {
        code,
        modifiers: GlobalHotkeyModifiers {
            ctrl: chord.has(CTRL),
            alt: chord.has(ALT),
            shift: chord.has(SHIFT),
            super_key,
        },
    })
}

#[cfg(any(target_os = "linux", test, feature = "test-support"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct X11ChordMapping {
    pub keysym: u32,
    pub modifiers: u16,
}

#[cfg(any(target_os = "linux", test, feature = "test-support"))]
pub fn map_x11_chord(chord: &GlobalShortcutChord) -> Result<X11ChordMapping, GlobalShortcutError> {
    // XKB consumes these switch-VT presses before passive grabs can activate.
    if chord.has(CTRL)
        && chord.has(ALT)
        && !chord.has(SHIFT)
        && matches!(key(chord), Key::Function(_))
    {
        return Err(GlobalShortcutError::Conflict);
    }
    #[cfg(target_os = "linux")]
    use xkeysym::key::{_0 as DIGIT_ZERO, F1 as FIRST_FUNCTION, a as LOWERCASE_A};
    // Protocol values keep the mapping tests independent of the X11 crate on other targets.
    #[cfg(not(target_os = "linux"))]
    const LOWERCASE_A: u32 = 0x61;
    #[cfg(not(target_os = "linux"))]
    const DIGIT_ZERO: u32 = 0x30;
    #[cfg(not(target_os = "linux"))]
    const FIRST_FUNCTION: u32 = 0xffbe;
    let keysym = match key(chord) {
        Key::Letter(index) => LOWERCASE_A + index as u32,
        Key::Digit(index) => DIGIT_ZERO + index as u32,
        Key::Function(index) => FIRST_FUNCTION + index as u32,
    };
    let mut modifiers = 0;
    for (flag, bit) in [(SHIFT, 0), (CTRL, 2), (ALT, 3), (PLATFORM, 6)] {
        if chord.has(flag) {
            modifiers |= 1 << bit;
        }
    }
    Ok(X11ChordMapping { keysym, modifiers })
}

enum Key {
    Letter(usize),
    Digit(usize),
    Function(usize),
}

fn key(chord: &GlobalShortcutChord) -> Key {
    match chord.key().as_bytes() {
        [letter @ b'a'..=b'z'] => Key::Letter(usize::from(letter - b'a')),
        [digit @ b'0'..=b'9'] => Key::Digit(usize::from(digit - b'0')),
        [b'f', digit @ b'1'..=b'9'] => Key::Function(usize::from(digit - b'1')),
        b"f10" => Key::Function(9),
        b"f11" => Key::Function(10),
        _ => unreachable!("shortcut key was validated"),
    }
}

#[cfg(any(target_os = "linux", test, feature = "test-support"))]
pub fn x11_lock_variant_masks(base_modifiers: u16, num_lock_mask: u16) -> Vec<u16> {
    const CAPS_LOCK: u16 = 1 << 1;
    let mut variants = Vec::with_capacity(4);
    for locks in [0, CAPS_LOCK, num_lock_mask, CAPS_LOCK | num_lock_mask] {
        let mask = base_modifiers | locks;
        if !variants.contains(&mask) {
            variants.push(mask);
        }
    }
    variants
}

#[cfg(any(
    target_os = "macos",
    target_os = "linux",
    test,
    feature = "test-support"
))]
pub enum NativeStatus {
    Ok,
    AlreadyRegistered {
        #[cfg(any(test, feature = "test-support"))]
        detail: Option<String>,
    },
    #[cfg(any(target_os = "linux", test, feature = "test-support"))]
    ServiceLost {
        #[cfg(any(test, feature = "test-support"))]
        detail: Option<String>,
    },
    OtherFailure {
        #[cfg(any(test, feature = "test-support"))]
        detail: String,
    },
}

#[cfg(any(
    target_os = "macos",
    target_os = "linux",
    test,
    feature = "test-support"
))]
pub fn map_native_register_status(
    status: &NativeStatus,
    owned_by_this_app: bool,
) -> Result<(), GlobalShortcutError> {
    match status {
        NativeStatus::AlreadyRegistered { .. } if owned_by_this_app => {
            Err(GlobalShortcutError::AlreadyRegistered)
        }
        NativeStatus::AlreadyRegistered { .. } => Err(GlobalShortcutError::Conflict),
        _ => map_native_unregister_status(status),
    }
}

#[cfg(any(
    target_os = "macos",
    target_os = "linux",
    test,
    feature = "test-support"
))]
pub fn map_native_unregister_status(status: &NativeStatus) -> Result<(), GlobalShortcutError> {
    match status {
        NativeStatus::Ok => Ok(()),
        #[cfg(any(target_os = "linux", test, feature = "test-support"))]
        NativeStatus::ServiceLost { .. } => Err(GlobalShortcutError::Unavailable(
            GlobalShortcutUnavailable::NoService,
        )),
        _ => Err(GlobalShortcutError::Failed),
    }
}

#[cfg(any(target_os = "linux", test, feature = "test-support"))]
pub fn classify_x11_error_code(error_code: u8) -> NativeStatus {
    const BAD_ACCESS: u8 = 10;
    if error_code == BAD_ACCESS {
        NativeStatus::AlreadyRegistered {
            #[cfg(any(test, feature = "test-support"))]
            detail: None,
        }
    } else {
        NativeStatus::OtherFailure {
            #[cfg(any(test, feature = "test-support"))]
            detail: String::new(),
        }
    }
}

/// The PC set 1 scan code for a letter or digit's US key position.
#[cfg(any(target_os = "windows", test, feature = "test-support"))]
pub fn windows_us_scan_code(chord: &GlobalShortcutChord) -> Option<u32> {
    const LETTER_SCANS: [u32; 26] = [
        0x1e, 0x30, 0x2e, 0x20, 0x12, 0x21, 0x22, 0x23, 0x17, 0x24, 0x25, 0x26, 0x32, 0x31, 0x18,
        0x19, 0x10, 0x13, 0x1f, 0x14, 0x16, 0x2f, 0x11, 0x2d, 0x15, 0x2c,
    ];
    match key(chord) {
        Key::Letter(index) => Some(LETTER_SCANS[index]),
        Key::Digit(0) => Some(0x0b),
        Key::Digit(index) => Some(index as u32 + 1),
        Key::Function(_) => None,
    }
}

/// The global-hotkey code for a Windows layout's remapped virtual key.
#[cfg(any(target_os = "windows", test, feature = "test-support"))]
pub fn windows_vk_to_global_hotkey_code(virtual_key: u32) -> Option<&'static str> {
    Some(match virtual_key {
        0x30..=0x39 => DIGITS[(virtual_key - 0x30) as usize],
        0x41..=0x5a => LETTERS[(virtual_key - 0x41) as usize],
        0xba => "Semicolon",
        0xbb => "Equal",
        0xbc => "Comma",
        0xbd => "Minus",
        0xbe => "Period",
        0xbf => "Slash",
        0xc0 => "Backquote",
        0xdb => "BracketLeft",
        0xdc => "Backslash",
        0xdd => "BracketRight",
        0xde => "Quote",
        0xe2 => "IntlBackslash",
        _ => return None,
    })
}

#[cfg(target_os = "windows")]
pub(super) fn windows_virtual_key(
    chord: &GlobalShortcutChord,
    map_scan: impl FnOnce(u32) -> u32,
) -> Option<u32> {
    if let Key::Function(index) = key(chord) {
        return Some(0x70 + index as u32);
    }
    let virtual_key = map_scan(windows_us_scan_code(chord)?);
    windows_vk_to_global_hotkey_code(virtual_key).map(|_| virtual_key)
}

#[cfg(any(test, feature = "test-support"))]
pub fn select_platform_with_portal(
    session: &SessionDescription<'_>,
    portal_version: Option<u32>,
) -> Result<SelectedBackend, GlobalShortcutUnavailable> {
    match select_platform(session) {
        Err(GlobalShortcutUnavailable::Wayland) if portal_version.is_some_and(|v| v >= 1) => {
            Ok(SelectedBackend::Portal)
        }
        result => result,
    }
}
