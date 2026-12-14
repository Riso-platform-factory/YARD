//! Shared fakes for the windows-forced-colors (#52) part A tests in `app/yard`.
//!
//! Seams used (part A adds the new ones; see each test file's header):
//! - `yard_ui::forced_colors::{PaletteSource, SystemColorRole, SystemPalette,
//!   decode_colorref}`;
//! - `yard_ui::set_system_forced_colors_for_test(cx, impl PaletteSource +
//!   'static)`: the fake `GetSysColor` the provider's reads use from then on
//!   (without it, the test provider reads no palette, even on Windows);
//! - `yard_ui::set_system_a11y_preferences_for_test` (existing): the system
//!   notified the provider and the reader read these preferences. Each call
//!   stands for one wake signal (`WM_SYSCOLORCHANGE`, `WM_SETTINGCHANGE`, or
//!   `UISettings.ColorValuesChanged`), and the provider reads the palette from
//!   the installed fake together with the flag it carries.
#![allow(dead_code)]

use gpui::{App, Hsla, Rgba};
use std::{cell::RefCell, rc::Rc};
use yard_ui::{
    A11yPreferences,
    forced_colors::{PaletteSource, SystemColorRole, SystemPalette, decode_colorref},
    set_system_a11y_preferences_for_test, set_system_forced_colors_for_test,
};

/// One color per role as `0xRRGGBB`, in the order window, window text,
/// button face, button text, highlight, highlight text, gray text, hotlight.
pub type Roles = [u32; 8];

/// Windows 11 built-in contrast theme "Aquatic" (`hcblack.theme` under
/// `%SystemRoot%\Resources\Ease of Access Themes\`, also documented in
/// `microsoft/fluentui#25995`).
pub const AQUATIC: Roles = [
    0x202020, 0xFFFFFF, 0x202020, 0xFFFFFF, 0x8EE3F0, 0x263B50, 0xA6A6A6, 0x75E9FC,
];
/// Windows 11 built-in contrast theme "Desert" (`hcwhite.theme` under
/// `%SystemRoot%\Resources\Ease of Access Themes\`).
pub const DESERT: Roles = [
    0xFFFAEF, 0x3D3D3D, 0xFFFAEF, 0x202020, 0x903909, 0xFFF5E3, 0x676767, 0x1C5E75,
];
/// Windows 11 built-in contrast theme "Dusk" (`hc1.theme` under
/// `%SystemRoot%\Resources\Ease of Access Themes\`).
pub const DUSK: Roles = [
    0x2D3236, 0xFFFFFF, 0x2D3236, 0xB6F6F0, 0xA1BFDE, 0x212D3B, 0xA6A6A6, 0x70EBDE,
];
/// Windows 11 built-in contrast theme "Night sky" (`hc2.theme` under
/// `%SystemRoot%\Resources\Ease of Access Themes\`).
pub const NIGHT_SKY: Roles = [
    0x000000, 0xFFFFFF, 0x000000, 0xFFEE32, 0xD6B4FD, 0x2B2B2B, 0xA6A6A6, 0x8080FF,
];
/// A custom high-contrast palette where `ButtonFace` differs from `Window` and
/// `ButtonText` differs from `WindowText`, with every pair meeting WCAG AA.
pub const CUSTOM: Roles = [
    0x0B1020, 0xF5F2E8, 0x141C33, 0xE2F4FF, 0xFFE066, 0x101010, 0x9AA4B2, 0x7CC6FE,
];
/// Eight distinct opaque sentinel colors, one per role, so any token mapped to
/// the wrong role is caught immediately.
pub const SENTINELS: Roles = [
    0x112233, 0x445566, 0x778899, 0xAA3355, 0x22AA44, 0xEECC11, 0x8844CC, 0xDD6622,
];
/// What `GetSysColor` answers with no contrast theme on: not a palette to use.
pub const NORMAL: Roles = [
    0xFFFFFF, 0x000000, 0xF0F0F0, 0x000000, 0x0078D7, 0xFFFFFF, 0x6D6D6D, 0x0066CC,
];

/// Converts an `Hsla` color to rounded 8-bit `[r, g, b, a]` channels so tests
/// compare exact RGB values and confirm full opacity without float ULP drift.
pub fn hsla_bytes(color: Hsla) -> [u8; 4] {
    let rgba = Rgba::from(color);
    [rgba.r, rgba.g, rgba.b, rgba.a].map(|channel| (channel * 255.0).round() as u8)
}

/// The expected opaque `[r, g, b, 255]` bytes for `role` in `roles`.
pub fn role_bytes(roles: Roles, role: SystemColorRole) -> [u8; 4] {
    let [_, r, g, b] = roles[slot(role)].to_be_bytes();
    [r, g, b, 255]
}

/// `0xRRGGBB` as a Win32 `COLORREF` (`0x00BBGGRR`).
pub fn colorref(rgb: u32) -> u32 {
    let [_, r, g, b] = rgb.to_be_bytes();
    u32::from_le_bytes([r, g, b, 0])
}

pub fn slot(role: SystemColorRole) -> usize {
    match role {
        SystemColorRole::Window => 0,
        SystemColorRole::WindowText => 1,
        SystemColorRole::ButtonFace => 2,
        SystemColorRole::ButtonText => 3,
        SystemColorRole::Highlight => 4,
        SystemColorRole::HighlightText => 5,
        SystemColorRole::GrayText => 6,
        SystemColorRole::Hotlight => 7,
    }
}

/// The palette the provider must deliver for `roles`.
pub fn palette(roles: Roles) -> SystemPalette {
    let [
        window,
        window_text,
        button_face,
        button_text,
        highlight,
        highlight_text,
        gray_text,
        hotlight,
    ] = roles.map(|rgb| decode_colorref(colorref(rgb)));
    SystemPalette {
        window,
        window_text,
        button_face,
        button_text,
        highlight,
        highlight_text,
        gray_text,
        hotlight,
    }
}

#[derive(Default)]
struct FakeState {
    roles: Roles,
    failing: Vec<(SystemColorRole, &'static str)>,
    reads: usize,
}

/// A fake `GetSysColor` the test keeps a handle to while the provider owns a clone.
#[derive(Clone, Default)]
pub struct FakeColors(Rc<RefCell<FakeState>>);

impl FakeColors {
    pub fn new(roles: Roles) -> Self {
        let colors = Self::default();
        colors.show(roles);
        colors
    }

    /// The system now answers with `roles` for every role, and nothing fails.
    pub fn show(&self, roles: Roles) {
        let mut state = self.0.borrow_mut();
        state.roles = roles;
        state.failing.clear();
    }

    /// Reading `role` now fails with `cause`.
    pub fn fail(&self, role: SystemColorRole, cause: &'static str) {
        self.0.borrow_mut().failing.push((role, cause));
    }

    pub fn fail_all(&self, cause: &'static str) {
        for role in SystemColorRole::ALL {
            self.fail(role, cause);
        }
    }

    /// How many single-role reads the provider made.
    pub fn reads(&self) -> usize {
        self.0.borrow().reads
    }
}

impl PaletteSource for FakeColors {
    fn read_color(&mut self, role: SystemColorRole) -> Result<u32, &'static str> {
        let mut state = self.0.borrow_mut();
        state.reads += 1;
        match state.failing.iter().find(|(failing, _)| *failing == role) {
            Some(&(_, cause)) => Err(cause),
            None => Ok(colorref(state.roles[slot(role)])),
        }
    }
}

/// The system notified a change, and the reader saw the contrast flag `high_contrast`.
pub fn notify(cx: &mut App, high_contrast: Option<bool>) {
    set_system_a11y_preferences_for_test(
        cx,
        A11yPreferences {
            high_contrast,
            ..Default::default()
        },
    );
}

/// Installs the fake system before the application boots.
pub fn install(cx: &mut App, high_contrast: Option<bool>, colors: &FakeColors) {
    notify(cx, high_contrast);
    set_system_forced_colors_for_test(cx, colors.clone());
}
