#![cfg(feature = "dev")]
//! Source tests for `yard_ui/forced_colors` (windows-forced-colors #52, part A):
//! decoding a `COLORREF` (black, white, each channel), the eight roles and
//! their `GetSysColor` indices, and reading a palette through a fake source:
//! the flag off or unknown, all eight roles read, a failed or partial read.
//!
//! Seams this file assumes (part A adds them; until then it does not compile):
//! - `yard_ui::forced_colors::decode_colorref(colorref: u32) -> gpui::Rgba`:
//!   a Win32 `COLORREF` (`0x00BBGGRR`, so black is 0) as an opaque color.
//! - `yard_ui::forced_colors::SystemColorRole` (`Clone + Copy + Debug +
//!   PartialEq`) with the variants `Window`, `WindowText`, `ButtonFace`,
//!   `ButtonText`, `Highlight`, `HighlightText`, `GrayText`, `Hotlight`;
//!   `SystemColorRole::ALL: [SystemColorRole; 8]`; and
//!   `SystemColorRole::sys_color_index(self) -> i32`, the `COLOR_*` index
//!   `GetSysColor` takes for the role (the `SYS_COLOR_INDEX` value).
//! - `yard_ui::forced_colors::SystemPalette` (`Clone + Copy + Debug +
//!   PartialEq`) with one public `gpui::Rgba` field per role: `window`,
//!   `window_text`, `button_face`, `button_text`, `highlight`,
//!   `highlight_text`, `gray_text`, `hotlight`.
//! - `yard_ui::forced_colors::PaletteSource`, the seam the OS reads go
//!   through: `fn read_color(&mut self, role: SystemColorRole) ->
//!   Result<u32, &'static str>`, one `GetSysColor` read; the error is the kind
//!   of failure, a fixed text. The real source is `cfg(windows)`.
//! - `yard_ui::forced_colors::read_palette(high_contrast: Option<bool>,
//!   source: &mut impl PaletteSource) -> Result<Option<SystemPalette>, E>`
//!   (`&mut dyn PaletteSource` fits too; `E` is the implementer's): `Ok(None)`
//!   unless the flag is `Some(true)`, `Ok(Some(_))` when all eight roles read,
//!   `Err(_)` when any role fails.
//!
//! Not covered here: the real `GetSysColor` source, which only runs on
//! Windows (part D's runner compares it with an independent read).

use gpui::Rgba;
use yard_ui::forced_colors::{
    PaletteSource, SystemColorRole, SystemPalette, decode_colorref, read_palette,
};

/// The channels of `color` as bytes, so the decoding is checked exactly
/// without depending on how the implementation divides by 255.
fn bytes(color: Rgba) -> [u8; 4] {
    [color.r, color.g, color.b, color.a].map(|channel| (channel * 255.0).round() as u8)
}

#[test]
fn colorref_is_read_as_0x00bbggrr() {
    assert_eq!(bytes(decode_colorref(0)), [0, 0, 0, 255], "black is 0");
    assert_eq!(
        bytes(decode_colorref(0x00FF_FFFF)),
        [255, 255, 255, 255],
        "white"
    );
    assert_eq!(bytes(decode_colorref(0x0000_00FF)), [255, 0, 0, 255], "red");
    assert_eq!(
        bytes(decode_colorref(0x0000_FF00)),
        [0, 255, 0, 255],
        "green"
    );
    assert_eq!(
        bytes(decode_colorref(0x00FF_0000)),
        [0, 0, 255, 255],
        "blue"
    );
    assert_eq!(
        bytes(decode_colorref(0x0056_3412)),
        [0x12, 0x34, 0x56, 255],
        "mixed channels keep their order"
    );
}

#[test]
fn decoded_black_is_an_opaque_color() {
    let black = decode_colorref(0);
    assert_eq!(
        [black.r, black.g, black.b, black.a],
        [0.0, 0.0, 0.0, 1.0],
        "black must not be mistaken for an absent or transparent color"
    );
}

#[test]
fn the_eight_roles_use_their_get_sys_color_indices() {
    use SystemColorRole::*;
    // The `COLOR_*` values from WinUser.h.
    let expected = [
        (Window, 5),
        (WindowText, 8),
        (Highlight, 13),
        (HighlightText, 14),
        (ButtonFace, 15),
        (GrayText, 17),
        (ButtonText, 18),
        (Hotlight, 26),
    ];
    for (role, index) in expected {
        assert_eq!(role.sys_color_index(), index, "{role:?}");
    }
    assert_eq!(SystemColorRole::ALL.len(), 8);
    for (role, _) in expected {
        assert_eq!(
            SystemColorRole::ALL
                .iter()
                .filter(|&&listed| listed == role)
                .count(),
            1,
            "{role:?} appears once in ALL"
        );
    }
}

/// Eight distinct colors, one per role, so a role read into the wrong field
/// shows. `COLORREF` values, in the order of `slot`.
const SENTINELS: [u32; 8] = [
    0x0031_2A1B,
    0x0042_3B2C,
    0x0053_4C3D,
    0x0064_5D4E,
    0x0075_6E5F,
    0x0086_7F60,
    0x0097_8071,
    0x00A8_9182,
];

fn slot(role: SystemColorRole) -> usize {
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

fn expected_palette(colorrefs: [u32; 8]) -> SystemPalette {
    let [
        window,
        window_text,
        button_face,
        button_text,
        highlight,
        highlight_text,
        gray_text,
        hotlight,
    ] = colorrefs.map(decode_colorref);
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

/// A fake `GetSysColor`: eight values, optional failing roles, and the reads made.
struct FakeSource {
    colorrefs: [u32; 8],
    failing: Vec<(SystemColorRole, &'static str)>,
    reads: Vec<SystemColorRole>,
}

impl FakeSource {
    fn new(colorrefs: [u32; 8]) -> Self {
        Self {
            colorrefs,
            failing: Vec::new(),
            reads: Vec::new(),
        }
    }

    fn failing(mut self, role: SystemColorRole, cause: &'static str) -> Self {
        self.failing.push((role, cause));
        self
    }
}

impl PaletteSource for FakeSource {
    fn read_color(&mut self, role: SystemColorRole) -> Result<u32, &'static str> {
        self.reads.push(role);
        match self.failing.iter().find(|(failing, _)| *failing == role) {
            Some(&(_, cause)) => Err(cause),
            None => Ok(self.colorrefs[slot(role)]),
        }
    }
}

#[test]
fn all_eight_roles_are_read_into_one_palette() {
    let mut source = FakeSource::new(SENTINELS);
    let palette = read_palette(Some(true), &mut source).ok();
    assert_eq!(palette, Some(Some(expected_palette(SENTINELS))));
    for role in SystemColorRole::ALL {
        assert_eq!(
            source.reads.iter().filter(|&&read| read == role).count(),
            1,
            "{role:?} is read once per palette read"
        );
    }
}

#[test]
fn a_palette_of_black_and_white_is_still_a_palette() {
    let colorrefs = [
        0,
        0x00FF_FFFF,
        0,
        0x00FF_FFFF,
        0x00FF_FFFF,
        0,
        0x00FF_FFFF,
        0,
    ];
    let palette = read_palette(Some(true), &mut FakeSource::new(colorrefs))
        .ok()
        .flatten()
        .expect("black and white are colors");
    assert_eq!(bytes(palette.window), [0, 0, 0, 255]);
    assert_eq!(bytes(palette.window_text), [255, 255, 255, 255]);
    assert_eq!(bytes(palette.hotlight), [0, 0, 0, 255]);
}

#[test]
fn no_palette_without_a_contrast_theme() {
    // Outside a contrast theme GetSysColor still answers with the normal
    // colors; they are not a palette to draw with.
    for flag in [Some(false), None] {
        let palette = read_palette(flag, &mut FakeSource::new(SENTINELS)).ok();
        assert_eq!(palette, Some(None), "flag {flag:?}");
    }
}

#[test]
fn a_read_failure_without_a_contrast_theme_is_not_a_failure() {
    for flag in [Some(false), None] {
        let mut source = FakeSource::new(SENTINELS).failing(SystemColorRole::Hotlight, "fake");
        assert_eq!(
            read_palette(flag, &mut source).ok(),
            Some(None),
            "flag {flag:?}"
        );
    }
}

#[test]
fn a_partial_read_gives_no_palette() {
    for role in SystemColorRole::ALL {
        let mut source = FakeSource::new(SENTINELS).failing(role, "fake partial read");
        assert!(
            read_palette(Some(true), &mut source).is_err(),
            "{role:?} failed, the other seven read"
        );
    }
}

#[test]
fn a_failed_read_gives_no_palette() {
    let mut source = FakeSource::new(SENTINELS);
    for role in SystemColorRole::ALL {
        source = source.failing(role, "fake failed read");
    }
    assert!(read_palette(Some(true), &mut source).is_err());
}
