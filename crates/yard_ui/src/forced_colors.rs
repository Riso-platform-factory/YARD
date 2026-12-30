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

#[cfg(feature = "test-support")]
pub fn set_system_forced_colors_for_test(cx: &mut App, mut source: impl PaletteSource + 'static) {
    crate::a11y_preferences::set_palette_reader(cx, move |flag| {
        read_palette(flag, &mut source).map(|p| p.map(Into::into))
    });
}

/// Installs the dev reader through the production provider's snapshot hook.
pub fn init(cx: &mut App) {
    crate::colors::install_overlay(
        cx,
        crate::colors::ThemeOverlay {
            read: |cx| active_palette(cx).map(Into::into),
            resolve,
            apply: overlay,
        },
    );
    install_system_reader(cx);
    crate::date_pickers::init(cx);
}

pub(crate) fn install_system_reader(cx: &mut App) {
    #[cfg(not(windows))]
    let _ = cx;
    #[cfg(windows)]
    if !cx.is_test() {
        let mut source = WindowsColors;
        crate::a11y_preferences::set_palette_reader(cx, move |flag| {
            read_palette(flag, &mut source).map(|p| p.map(Into::into))
        });
    }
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

/// The system role of a YARD design token, if it has one.
pub fn role_for(token: &str) -> Option<SystemColorRole> {
    use SystemColorRole::*;
    Some(match crate::colors::canonical_name(token) {
        "background"
        | "surface_background"
        | "elevated_surface_background"
        | "panel_background"
        | "panel_overlay_background"
        | "status_bar_background"
        | "title_bar_background"
        | "title_bar_inactive_background"
        | "toolbar_background"
        | "tab_bar_background"
        | "tab_inactive_background"
        | "tab_active_background"
        | "ghost_element_background"
        | "ghost_element_disabled"
        | "scrollbar_track_background"
        | "content_background"
        | "info_background"
        | "success_background"
        | "warning_background"
        | "error_background" => Window,
        "text"
        | "text_muted"
        | "text_placeholder"
        | "content_foreground"
        | "icon"
        | "icon_muted"
        | "icon_placeholder"
        | "border"
        | "border_variant"
        | "border_focused"
        | "panel_focused_border"
        | "pane_focused_border"
        | "pane_group_border"
        | "panel_indent_guide"
        | "scrollbar_track_border"
        | "info"
        | "info_border"
        | "success"
        | "success_border"
        | "warning"
        | "warning_border"
        | "error"
        | "error_border" => WindowText,
        "element_background" | "element_disabled" | "scrollbar_thumb_background" => ButtonFace,
        "scrollbar_thumb_border" => ButtonText,
        "element_hover"
        | "element_active"
        | "element_selected"
        | "element_selection_background"
        | "ghost_element_hover"
        | "ghost_element_active"
        | "ghost_element_selected"
        | "panel_overlay_hover"
        | "panel_indent_guide_hover"
        | "panel_indent_guide_active"
        | "search_match_background"
        | "search_active_match_background"
        | "drop_target_background"
        | "scrollbar_thumb_hover_background"
        | "scrollbar_thumb_active_background" => Highlight,
        "border_selected" | "drop_target_border" => HighlightText,
        "text_disabled" | "icon_disabled" | "border_disabled" => GrayText,
        "text_accent" | "icon_accent" | "link_text_hover" => Hotlight,
        _ => return None,
    })
}

fn resolve(token: &str, palette: [Rgba; 8]) -> Option<gpui::Hsla> {
    let role = role_for(token)?;
    let index = SystemColorRole::ALL
        .iter()
        .position(|candidate| *candidate == role)?;
    let mut color = palette[index];
    color.a = 1.;
    Some(color.into())
}

fn overlay(theme: &mut theme::Theme, palette: [Rgba; 8]) {
    let foreground = resolve("text", palette).unwrap();
    let background = resolve("background", palette).unwrap();
    let status = &mut theme.styles.status;
    status.info = foreground;
    status.info_border = foreground;
    status.info_background = background;
    status.success = foreground;
    status.success_border = foreground;
    status.success_background = background;
    status.warning = foreground;
    status.warning_border = foreground;
    status.warning_background = background;
    status.error = foreground;
    status.error_border = foreground;
    status.error_background = background;
    if let Some(local) = theme.styles.player.0.first_mut() {
        local.cursor = foreground;
        local.selection = resolve("element_selection_background", palette).unwrap();
    }
}
