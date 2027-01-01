use gpui::{App, Global, Window, WindowAppearance, px};
use std::sync::Arc;
use theme::{ActiveTheme, Appearance, SystemAppearance};

use crate::{
    a11y_preferences, colors, icon_registry,
    theme_catalog::{Catalog, ThemeEntry},
};

use super::theming::{
    DEFAULT_UI_FONT_FAMILY, DEFAULT_UI_FONT_SIZE, set_ui_density, set_ui_font, ui_density, ui_font,
    unscaled_ui_font_size,
};

const MIN_UI_FONT_SIZE: f32 = 6.;
const MAX_UI_FONT_SIZE: f32 = 100.;

#[derive(PartialEq)]
struct ConfiguredUiFont {
    family: String,
    size: f32,
}

impl Global for ConfiguredUiFont {}

#[derive(Clone, Copy, PartialEq, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Mode {
    System,
    Dark,
    Light,
}

impl std::fmt::Display for Mode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::System => f.write_str("system"),
            Self::Dark => f.write_str("dark"),
            Self::Light => f.write_str("light"),
        }
    }
}

#[derive(Clone, Copy, Default, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
enum Density {
    Compact,
    #[default]
    Default,
    Comfortable,
}

impl std::fmt::Display for Density {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Compact => f.write_str("compact"),
            Self::Default => f.write_str("default"),
            Self::Comfortable => f.write_str("comfortable"),
        }
    }
}

impl From<Density> for theme::UiDensity {
    fn from(density: Density) -> Self {
        match density {
            Density::Compact => Self::Compact,
            Density::Default => Self::Default,
            Density::Comfortable => Self::Comfortable,
        }
    }
}

/// Theme
#[derive(serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(default)]
pub(crate) struct ThemeSettings {
    /// Follow the system appearance or always use the dark or light theme.
    pub(crate) mode: Mode,
    /// The theme used in dark mode.
    pub(crate) dark: String,
    /// The theme used in light mode.
    pub(crate) light: String,
    /// The shapes used for icons throughout the interface.
    product_icon_theme: String,
    /// The font family used for the interface.
    ui_font_family: Option<String>,
    /// The font size used for the interface.
    ui_font_size: Option<f32>,
    /// The spacing used for the interface.
    ui_density: Option<Density>,
    /// Individual color overrides, globally or by theme.
    color_customizations: serde_json::Value,
}

impl Default for ThemeSettings {
    fn default() -> Self {
        Self {
            mode: Mode::System,
            dark: "One Dark".into(),
            light: "One Light".into(),
            product_icon_theme: icon_registry::DEFAULT_PRODUCT_ICON_THEME.into(),
            ui_font_family: None,
            ui_font_size: None,
            ui_density: None,
            color_customizations: serde_json::json!({}),
        }
    }
}

impl yard_settings::Settings for ThemeSettings {
    const KEY: &'static str = "theme";
}

/// Registers the `theme` section, applies the chosen theme, UI font, and density, and switches on changes.
pub fn apply_theme_setting(cx: &mut App) {
    register_theme_setting(cx);
    activate(cx, false);
}

/// Makes the theme settings available during extension initialization.
#[doc(hidden)]
pub fn register_theme_setting(cx: &mut App) {
    yard_settings::register::<ThemeSettings>(cx);
}

/// Finalizes the theme catalog and applies settings after extension initialization.
/// Only `yard_app` calls this, after every extension's `init` has run.
#[doc(hidden)]
pub fn finish_theme_startup(cx: &mut App) {
    if cx.global::<Catalog>().extension_registration_closed {
        log::warn!("theme startup has already finished");
        return;
    }
    cx.global_mut::<Catalog>().extension_registration_closed = true;
    crate::theming::themes::load_bundled_vscode(cx);
    icon_registry::finish_product_icon_registration(cx);
    crate::theme_description::describe_theme_settings(cx);
    a11y_preferences::start(cx);
    activate(cx, true);
}

fn activate(cx: &mut App, fallback_by_appearance: bool) {
    if cx.try_global::<Frame>().is_none() {
        apply(cx, false, fallback_by_appearance);
    }
    apply_ui_font(cx, false);
    apply_density(cx, false);
    apply_product_icons(cx);
    yard_settings::observe::<ThemeSettings>(cx, move |cx| {
        apply(cx, true, fallback_by_appearance);
        apply_ui_font(cx, true);
        apply_density(cx, true);
        apply_product_icons(cx);
    })
    .detach();
}

fn apply_product_icons(cx: &mut App) {
    let name = yard_settings::get::<ThemeSettings>(cx)
        .product_icon_theme
        .clone();
    icon_registry::apply_product_icon_theme(cx, &name);
}

/// Follows `window`'s appearance, recording it and switching the theme when `mode` is `system`.
pub fn follow_appearance(window: &mut Window, _cx: &mut App) {
    window
        .observe_window_appearance(|window, cx| {
            let appearance = Appearance::from(window.appearance());
            if SystemAppearance::global(cx).0 == appearance {
                return;
            }
            let light_or_dark = match appearance {
                Appearance::Light => "light",
                Appearance::Dark => "dark",
            };
            let _group =
                tracing::info_span!("appearance-change", appearance = %light_or_dark).entered();
            SystemAppearance::global_mut(cx).0 = appearance;
            if matches!(yard_settings::get::<ThemeSettings>(cx).mode, Mode::System) {
                let fallback_by_appearance = cx.global::<Catalog>().extension_registration_closed;
                apply(cx, true, fallback_by_appearance);
            } else {
                tracing::debug!("mode is not system");
            }
        })
        .detach();
}

impl ThemeSettings {
    fn selection(&self, cx: &App) -> (Appearance, &str) {
        let appearance = match self.mode {
            Mode::System => SystemAppearance::global(cx).0,
            Mode::Dark => Appearance::Dark,
            Mode::Light => Appearance::Light,
        };
        let name = match appearance {
            Appearance::Light => &self.light,
            Appearance::Dark => &self.dark,
        };
        (appearance, name)
    }
}

#[derive(Default)]
struct MissingTheme(Option<String>);
impl Global for MissingTheme {}

struct Frame {
    mode: Mode,
    choice: String,
    requested: bool,
    forced_palette: Option<crate::forced_colors::SystemPalette>,
    high_contrast: bool,
}

impl Global for Frame {}

#[cfg(feature = "test-support")]
type SetAppearance = Box<dyn Fn(Option<WindowAppearance>, &App)>;

#[cfg(feature = "test-support")]
struct AppearanceAdapter {
    set: SetAppearance,
    read: Box<dyn Fn(&App) -> WindowAppearance>,
}

#[cfg(feature = "test-support")]
impl Global for AppearanceAdapter {}

#[cfg(feature = "test-support")]
pub fn set_window_appearance_adapter_for_test(
    cx: &mut App,
    set: impl Fn(Option<WindowAppearance>, &App) + 'static,
    read: impl Fn(&App) -> WindowAppearance + 'static,
) {
    cx.set_global(AppearanceAdapter {
        set: Box::new(set),
        read: Box::new(read),
    });
}

fn update_native_frame(cx: &mut App, mode: Mode) {
    let appearance = match mode {
        Mode::System => None,
        Mode::Dark => Some(WindowAppearance::Dark),
        Mode::Light => Some(WindowAppearance::Light),
    };
    #[cfg(feature = "test-support")]
    if let Some(adapter) = cx.try_global::<AppearanceAdapter>() {
        (adapter.set)(appearance, cx);
        if appearance.is_none() {
            let sampled = (adapter.read)(cx);
            SystemAppearance::global_mut(cx).0 = Appearance::from(sampled);
        }
        return;
    }
    cx.set_window_appearance(appearance);
    if appearance.is_none() {
        SystemAppearance::global_mut(cx).0 = Appearance::from(cx.window_appearance());
    }
}

struct Selection {
    appearance: Appearance,
    name: String,
    configured: Option<Arc<ThemeEntry>>,
}

impl Selection {
    fn read(cx: &App) -> Self {
        let (appearance, name) = yard_settings::get::<ThemeSettings>(cx).selection(cx);
        Self {
            appearance,
            name: name.to_owned(),
            configured: Catalog::get(cx, name),
        }
    }

    fn effective_base(
        &self,
        cx: &App,
        contrast: bool,
        fallback_by_appearance: bool,
    ) -> Arc<ThemeEntry> {
        let selected = self.configured.clone().unwrap_or_else(|| {
            if fallback_by_appearance {
                Catalog::bundled_base(cx, self.appearance).expect("bundled fallback theme")
            } else {
                colors::base_theme(cx)
            }
        });
        if contrast && crate::forced_colors::active_palette(cx).is_none() && !selected.high_contrast
        {
            Catalog::bundled_high_contrast(cx, selected.theme.appearance()).unwrap_or(selected)
        } else {
            selected
        }
    }
}

fn apply(cx: &mut App, switch: bool, fallback_by_appearance: bool) -> bool {
    apply_theme(cx, switch, fallback_by_appearance, false)
}

fn apply_theme(
    cx: &mut App,
    switch: bool,
    fallback_by_appearance: bool,
    from_accessibility: bool,
) -> bool {
    let mode = yard_settings::get::<ThemeSettings>(cx).mode;
    let requested = a11y_preferences::contrast_requested(cx);
    let mut selection = Selection::read(cx);
    let mut base = selection.effective_base(cx, requested, fallback_by_appearance);
    if a11y_preferences::started(cx) {
        if cx.try_global::<Frame>().is_none_or(|frame| {
            frame.mode != mode
                || frame.choice != selection.name
                || frame.high_contrast != (requested || base.high_contrast)
                || !Arc::ptr_eq(&base, &colors::base_theme(cx))
        }) {
            update_native_frame(cx, mode);
            if mode == Mode::System {
                selection = Selection::read(cx);
                base = selection.effective_base(cx, requested, fallback_by_appearance);
            }
        }
        cx.set_global(Frame {
            mode,
            choice: selection.name.clone(),
            requested,
            forced_palette: crate::forced_colors::active_palette(cx),
            high_contrast: requested || base.high_contrast,
        });
    }

    let _accessibility = if from_accessibility {
        let high_contrast = colors::contrast_for(cx, &base, requested);
        Some(a11y_preferences::apply(cx, high_contrast))
    } else {
        None
    };
    let overrides = yard_settings::get::<ThemeSettings>(cx)
        .color_customizations
        .clone();
    let name = selection.name;
    let managed = yard_settings::is_managed(cx, "theme", "mode");
    let logged_mode = if managed {
        String::from("managed")
    } else {
        mode.to_string()
    };
    let logged_theme = if managed { "managed" } else { name.as_ref() };
    let _group =
        tracing::info_span!("theme-apply", mode = %logged_mode, theme = %logged_theme).entered();
    let found = selection.configured.is_some();
    let missing = cx.default_global::<MissingTheme>();
    if found {
        missing.0 = None;
    } else if missing.0.as_ref() != Some(&name) {
        log::warn!("theme {name} is not registered");
        missing.0 = Some(name);
    }
    let rebuilt = colors::apply(cx, base, overrides, requested);
    if rebuilt && switch {
        cx.refresh_windows();
    }
    if rebuilt || (found && !switch) {
        tracing::debug!("applied");
    } else if found {
        tracing::debug!("unchanged");
    }
    rebuilt
}

pub(crate) fn accessibility_changed(cx: &mut App) {
    let previous = cx.try_global::<Frame>();
    if previous.is_none_or(|frame| {
        frame.requested != a11y_preferences::contrast_requested(cx)
            || frame.forced_palette != crate::forced_colors::active_palette(cx)
    }) {
        apply_theme(cx, previous.is_some(), true, true);
    } else {
        let high_contrast = colors::high_contrast(cx);
        let _group = a11y_preferences::apply(cx, high_contrast);
    }
}

/// Applies newly loaded definitions if they change the active theme.
pub(crate) fn themes_reloaded(cx: &mut App) -> bool {
    if !colors::theme_settings_applied(cx) {
        return false;
    }
    let selection = Selection::read(cx);
    let was_missing = cx
        .try_global::<MissingTheme>()
        .is_some_and(|missing| missing.0.is_some());
    let base = selection.effective_base(cx, a11y_preferences::contrast_requested(cx), true);
    if was_missing == selection.configured.is_none() && Arc::ptr_eq(&base, &colors::base_theme(cx))
    {
        return false;
    }
    apply(cx, true, true)
}

fn apply_ui_font(cx: &mut App, switch: bool) {
    let settings = yard_settings::get::<ThemeSettings>(cx);
    let configured_family = settings.ui_font_family.clone();
    let raw_size = settings.ui_font_size.unwrap_or(DEFAULT_UI_FONT_SIZE);
    let span_family = configured_family
        .as_deref()
        .unwrap_or(DEFAULT_UI_FONT_FAMILY);
    let _group = tracing::info_span!(
        "ui-font-apply",
        family = %span_family,
        size = %raw_size,
    )
    .entered();

    let configured = ConfiguredUiFont {
        family: span_family.to_owned(),
        size: raw_size,
    };
    if switch && cx.try_global::<ConfiguredUiFont>() == Some(&configured) {
        tracing::debug!("unchanged");
        return;
    }
    cx.set_global(configured);

    let clamped = raw_size.clamp(MIN_UI_FONT_SIZE, MAX_UI_FONT_SIZE);
    if clamped != raw_size {
        log::warn!("ui_font_size {raw_size} is clamped to {clamped}");
    }
    let size = px(clamped);

    let family = match configured_family {
        Some(family) => {
            if cx
                .text_system()
                .all_font_names()
                .iter()
                .any(|name| name == &family)
            {
                family
            } else {
                log::warn!("font {family} is not installed");
                DEFAULT_UI_FONT_FAMILY.to_owned()
            }
        }
        None => DEFAULT_UI_FONT_FAMILY.to_owned(),
    };

    if switch && ui_font(cx).family == family && unscaled_ui_font_size(cx) == size {
        tracing::debug!("unchanged");
        return;
    }

    set_ui_font(cx, family, size);
    if switch {
        cx.refresh_windows();
    }
    tracing::debug!("applied");
}

fn apply_density(cx: &mut App, switch: bool) {
    let density = yard_settings::get::<ThemeSettings>(cx)
        .ui_density
        .unwrap_or_default();
    let _group = tracing::info_span!("density-apply", density = %density).entered();
    let target = theme::UiDensity::from(density);
    if switch && ui_density(cx) == target {
        tracing::debug!("unchanged");
        return;
    }
    set_ui_density(cx, target);
    if switch {
        cx.refresh_windows();
    }
    tracing::debug!("applied");
}

/// Returns the active theme's name.
pub fn active_theme(cx: &App) -> String {
    cx.theme().name.to_string()
}

#[cfg(test)]
mod tests;
