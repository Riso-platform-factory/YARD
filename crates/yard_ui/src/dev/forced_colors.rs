//! The eight Windows contrast-theme roles, read as one snapshot.
use gpui::{App, Rgba};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SystemColorRole {
    Window,
    WindowText,
    ButtonFace,
    ButtonText,
    Highlight,
    HighlightText,
    GrayText,
    Hotlight,
}

impl SystemColorRole {
    pub const ALL: [Self; 8] = [
        Self::Window,
        Self::WindowText,
        Self::ButtonFace,
        Self::ButtonText,
        Self::Highlight,
        Self::HighlightText,
        Self::GrayText,
        Self::Hotlight,
    ];

    pub fn sys_color_index(self) -> i32 {
        match self {
            Self::Window => 5,
            Self::WindowText => 8,
            Self::ButtonFace => 15,
            Self::ButtonText => 18,
            Self::Highlight => 13,
            Self::HighlightText => 14,
            Self::GrayText => 17,
            Self::Hotlight => 26,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SystemPalette {
    pub window: Rgba,
    pub window_text: Rgba,
    pub button_face: Rgba,
    pub button_text: Rgba,
    pub highlight: Rgba,
    pub highlight_text: Rgba,
    pub gray_text: Rgba,
    pub hotlight: Rgba,
}

impl From<[Rgba; 8]> for SystemPalette {
    fn from(
        [
            window,
            window_text,
            button_face,
            button_text,
            highlight,
            highlight_text,
            gray_text,
            hotlight,
        ]: [Rgba; 8],
    ) -> Self {
        Self {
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
}

impl From<SystemPalette> for [Rgba; 8] {
    fn from(p: SystemPalette) -> Self {
        [
            p.window,
            p.window_text,
            p.button_face,
            p.button_text,
            p.highlight,
            p.highlight_text,
            p.gray_text,
            p.hotlight,
        ]
    }
}

pub fn decode_colorref(colorref: u32) -> Rgba {
    let [r, g, b, _] = colorref.to_le_bytes();
    // ui-rules: decode system-provided COLORREF channels rather than a design color.
    Rgba {
        r: f32::from(r) / 255.,
        g: f32::from(g) / 255.,
        b: f32::from(b) / 255.,
        a: 1.,
    }
}

pub trait PaletteSource {
    fn read_color(&mut self, role: SystemColorRole) -> Result<u32, &'static str>;
}

pub fn read_palette(
    high_contrast: Option<bool>,
    source: &mut (impl PaletteSource + ?Sized),
) -> Result<Option<SystemPalette>, &'static str> {
    if high_contrast != Some(true) {
        return Ok(None);
    }
    let mut colors = [decode_colorref(0); 8];
    for (color, role) in colors.iter_mut().zip(SystemColorRole::ALL) {
        *color = decode_colorref(source.read_color(role)?);
    }
    Ok(Some(colors.into()))
}

pub fn active_palette(cx: &App) -> Option<SystemPalette> {
    crate::a11y_preferences::active_system_palette(cx).map(Into::into)
}

pub fn set_system_forced_colors_for_test(cx: &mut App, mut source: impl PaletteSource + 'static) {
    crate::a11y_preferences::set_palette_reader(cx, move |flag| {
        read_palette(flag, &mut source).map(|p| p.map(Into::into))
    });
}

/// Installs the dev reader through the production provider's snapshot hook.
pub fn init(cx: &mut App) {
    #[cfg(windows)]
    if !cx.is_test() {
        let mut source = WindowsColors;
        crate::a11y_preferences::set_palette_reader(cx, move |flag| {
            read_palette(flag, &mut source).map(|p| p.map(Into::into))
        });
    }
    crate::date_pickers::init(cx);
}

#[cfg(windows)]
struct WindowsColors;

#[cfg(windows)]
impl PaletteSource for WindowsColors {
    fn read_color(&mut self, role: SystemColorRole) -> Result<u32, &'static str> {
        use windows::Win32::Graphics::Gdi::{GetSysColor, SYS_COLOR_INDEX};
        // SAFETY: all roles map to documented GetSysColor indices; zero is valid black.
        Ok(unsafe { GetSysColor(SYS_COLOR_INDEX(role.sys_color_index())) })
    }
}
