//! The theme, the UI font, and the UI density: Zed's One themes and IBM Plex
//! Sans, with Lilex for code, bundled with the application.
//!
//! This wraps Zed's `theme` crate at revision
//! ddb90e5e89d346f21847281727e1644b8bb2cc37, licensed GPL-3.0-or-later.
//! Copyright Zed Industries, Inc.

mod raised_frame;
pub(crate) mod rich_text_keys;
mod spacing;
pub(crate) mod themes;
pub(crate) mod tree_view_keys;
pub(crate) mod virtual_list_keys;

pub use raised_frame::raised_frame;
pub use spacing::Space;

use gpui::{App, Font, Global, Hsla, Pixels, SharedString, font, px};
use std::borrow::Cow;
use theme::ActiveTheme;

pub(crate) const DEFAULT_UI_FONT_FAMILY: &str = "IBM Plex Sans";
const CODE_FONT_FAMILY: &str = "Lilex";
pub(crate) const DEFAULT_UI_FONT_SIZE: f32 = 16.;

struct UiFont {
    font: Font,
    code: Font,
    size: Pixels,
    density: theme::UiDensity,
}

impl Global for UiFont {}

struct Provider;

impl theme::ThemeSettingsProvider for Provider {
    fn ui_font<'a>(&'a self, cx: &'a App) -> &'a Font {
        &cx.global::<UiFont>().font
    }

    fn buffer_font<'a>(&'a self, cx: &'a App) -> &'a Font {
        &cx.global::<UiFont>().code
    }

    fn ui_font_size(&self, cx: &App) -> Pixels {
        ui_font_size(cx)
    }

    fn buffer_font_size(&self, _: &App) -> Pixels {
        px(15.)
    }

    fn ui_density(&self, cx: &App) -> theme::UiDensity {
        ui_density(cx)
    }
}

/// Initializes the bundled UI fonts and themes, and activates One Dark.
pub fn init(cx: &mut App) {
    let _span = tracing::info_span!("ui-init").entered();
    for (locale, catalog) in [
        ("en", include_str!("../locales/en.json")),
        ("vi", include_str!("../locales/vi.json")),
    ] {
        let _ = yard_i18n::register(cx, "yard_ui", locale, catalog);
    }
    let fonts: Vec<Cow<'static, [u8]>> = vec![
        Cow::Borrowed(include_bytes!(
            "../assets/fonts/ibm-plex-sans/IBMPlexSans-Regular.ttf"
        )),
        Cow::Borrowed(include_bytes!(
            "../assets/fonts/ibm-plex-sans/IBMPlexSans-Italic.ttf"
        )),
        Cow::Borrowed(include_bytes!(
            "../assets/fonts/ibm-plex-sans/IBMPlexSans-SemiBold.ttf"
        )),
        Cow::Borrowed(include_bytes!(
            "../assets/fonts/ibm-plex-sans/IBMPlexSans-SemiBoldItalic.ttf"
        )),
        Cow::Borrowed(include_bytes!("../assets/fonts/lilex/Lilex-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/lilex/Lilex-Italic.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/lilex/Lilex-Bold.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/lilex/Lilex-BoldItalic.ttf")),
    ];
    match cx.text_system().add_fonts(fonts) {
        Ok(()) => tracing::debug!(
            ibm_plex_sans = cx
                .text_system()
                .all_font_names()
                .iter()
                .any(|name| name == DEFAULT_UI_FONT_FAMILY),
            "bundled fonts loaded"
        ),
        Err(error) => log::error!("could not load the bundled fonts: {error}"),
    }
    theme::init(theme::LoadThemes::JustBase, cx);
    cx.set_global(crate::theme_catalog::Catalog::default());
    themes::load_bundled(cx);
    crate::colors::init(cx);
    crate::register_text_menu_provider(cx);
    tracing::debug!(theme = %cx.theme().name, "theme active");
    cx.set_global(UiFont {
        font: font(DEFAULT_UI_FONT_FAMILY),
        code: font(CODE_FONT_FAMILY),
        size: px(DEFAULT_UI_FONT_SIZE),
        density: theme::UiDensity::Default,
    });
    theme::set_theme_settings_provider(Box::new(Provider), cx);
    tracing::debug!("theme settings provider installed");
    bind_menu_keys(cx);
    bind_overlay_keys(cx);
    bind_control_keys(cx);
}

fn bind_control_keys(cx: &mut App) {
    crate::data_table::bind_control_keys(cx);
    rich_text_keys::bind_rich_text_keys(cx);
    virtual_list_keys::bind_keys(cx);
    tree_view_keys::bind_keys(cx);
}

gpui::actions!(
    yard_context_menu,
    [
        MenuUp,
        MenuDown,
        MenuHome,
        MenuEnd,
        MenuRun,
        MenuRight,
        MenuLeft,
        MenuEscape,
        MenuTab,
        OpenContextMenu,
        OpenMenuButton
    ]
);

fn bind_overlay_keys(cx: &mut App) {
    let specs: [(&str, Box<dyn gpui::Action>, Option<&str>); 14] = [
        ("up", Box::new(MenuUp), Some("Menu")),
        ("down", Box::new(MenuDown), Some("Menu")),
        ("home", Box::new(MenuHome), Some("Menu")),
        ("end", Box::new(MenuEnd), Some("Menu")),
        ("enter", Box::new(MenuRun), Some("Menu")),
        ("space", Box::new(MenuRun), Some("Menu")),
        ("right", Box::new(MenuRight), Some("Menu")),
        ("left", Box::new(MenuLeft), Some("Menu")),
        ("escape", Box::new(MenuEscape), Some("YardOverlay")),
        ("tab", Box::new(MenuTab), Some("Menu")),
        ("shift-tab", Box::new(MenuTab), Some("Menu")),
        ("enter", Box::new(OpenMenuButton), Some("YardMenuButton")),
        ("space", Box::new(OpenMenuButton), Some("YardMenuButton")),
        ("down", Box::new(OpenMenuButton), Some("YardMenuButton")),
    ];
    let mut bindings: Vec<_> = specs
        .into_iter()
        .map(|(key, action, context)| {
            yard_keymap::BindingSpec::new(key, action, context, yard_keymap::BindingSource::Ui)
        })
        .collect();
    bindings.push(yard_keymap::BindingSpec::new(
        "shift-f10",
        Box::new(OpenContextMenu),
        None,
        yard_keymap::BindingSource::Ui,
    ));
    if !cfg!(target_os = "macos") {
        bindings.push(yard_keymap::BindingSpec::new(
            "menu",
            Box::new(OpenContextMenu),
            None,
            yard_keymap::BindingSource::Ui,
        ));
    }
    yard_keymap::register_bindings(cx, bindings);
}

fn bind_menu_keys(cx: &mut App) {
    let specs: Vec<_> = [
        ("escape", "menu::Cancel"),
        ("down", "menu::SelectNext"),
        ("up", "menu::SelectPrevious"),
        ("enter", "menu::Confirm"),
        ("space", "menu::Confirm"),
        ("home", "menu::SelectFirst"),
        ("end", "menu::SelectLast"),
    ]
    .into_iter()
    .map(|(key, name)| {
        let action = cx
            .build_action(name, None)
            .expect("Zed context menu action");
        yard_keymap::BindingSpec::new(key, action, Some("menu"), yard_keymap::BindingSource::Ui)
    })
    .collect();
    yard_keymap::register_bindings(cx, specs);
}

pub(crate) fn set_ui_font(cx: &mut App, family: impl Into<SharedString>, size: Pixels) {
    let ui = cx.global_mut::<UiFont>();
    ui.font = font(family);
    ui.size = size;
}

pub(crate) fn set_ui_density(cx: &mut App, density: theme::UiDensity) {
    cx.global_mut::<UiFont>().density = density;
}

pub(crate) fn ui_density(cx: &App) -> theme::UiDensity {
    cx.global::<UiFont>().density
}

/// The bundled buffer font for code.
pub fn code_font(cx: &App) -> Font {
    cx.global::<UiFont>().code.clone()
}

/// The font for UI text.
pub fn ui_font(cx: &App) -> Font {
    cx.global::<UiFont>().font.clone()
}

/// The size of UI text, used as a window's rem size.
pub fn ui_font_size(cx: &App) -> Pixels {
    unscaled_ui_font_size(cx) * crate::a11y_preferences::text_scale(cx)
}

pub(crate) fn unscaled_ui_font_size(cx: &App) -> Pixels {
    cx.global::<UiFont>().size
}

/// Colors by name, for components drawn with GPUI.
/// A color is added when something draws with it.
pub struct Palette {
    pub background: Hsla,
    pub text: Hsla,
    pub border: Hsla,
    pub border_focused: Hsla,
    pub drop_target: Hsla,
}

pub fn palette(cx: &App) -> Palette {
    Palette {
        background: cx.theme().colors().background,
        text: cx.theme().colors().text,
        border: cx.theme().colors().border,
        border_focused: cx.theme().colors().border_focused,
        drop_target: cx.theme().colors().drop_target_background,
    }
}
