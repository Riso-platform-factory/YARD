use gpui::{
    App, AppContext, Context, Entity, EntityId, Font, FontFallbacks, Global, SharedString, Task,
    Window, WindowAppearance, font,
};
use std::sync::Arc;
use theme::{ActiveTheme, Appearance, SystemAppearance};
use tracing::Instrument;

use crate::{
    a11y_preferences, colors,
    forced_colors::SystemPalette,
    icon_registry,
    theme_catalog::{Catalog, ThemeEntry},
    theming::{DEFAULT_CODE_FONT_FAMILY, DEFAULT_UI_FONT_FAMILY, DEFAULT_UI_FONT_SIZE},
};

const MIN_UI_FONT_SIZE: f32 = 6.;
const MAX_UI_FONT_SIZE: f32 = 100.;

#[derive(Clone, Copy, PartialEq, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Mode {
    System,
    Dark,
    Light,
}

impl Mode {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Dark => "dark",
            Self::Light => "light",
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
#[schemars(extend("x-yard-page" = "appearance", "x-yard-groups" = [
    {"key": "theme", "fields": ["mode", "light", "dark", "product_icon_theme"]},
    {"key": "font", "fields": ["ui_font_family", "code_font_family", "font_fallbacks", "ui_font_size", "ui_density"]},
    {"key": "advanced", "fields": ["color_customizations"], "collapsed": true}
]))]
pub(crate) struct ThemeSettings {
    /// Follow the system appearance or always use the dark or light theme.
    pub(crate) mode: Mode,
    /// The theme used in dark mode.
    #[schemars(extend("x-yard-control" = "theme-dark"))]
    pub(crate) dark: String,
    /// The theme used in light mode.
    #[schemars(extend("x-yard-control" = "theme-light"))]
    pub(crate) light: String,
    /// The shapes used for icons throughout the interface.
    product_icon_theme: String,
    /// The font family used for the interface.
    #[schemars(extend("x-yard-control" = "ui-font"))]
    ui_font_family: Option<String>,
    /// The font family used for code.
    #[schemars(extend("x-yard-control" = "code-font"))]
    code_font_family: Option<String>,
    /// Fonts tried in this order for characters that the other fonts do not have.
    font_fallbacks: Vec<String>,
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
            code_font_family: None,
            font_fallbacks: Vec::new(),
            ui_font_size: None,
            ui_density: None,
            color_customizations: serde_json::json!({}),
        }
    }
}

impl yard_settings::Settings for ThemeSettings {
    const KEY: &'static str = "theme";
}

/// Registers the `theme` section, applies the chosen theme, fonts, and density, and switches on changes.
pub fn apply_theme_setting(cx: &mut App) {
    register_theme_setting(cx);
    apply(cx, Reason::Startup);
    observe_settings(cx);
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
    if !cx.global::<AppliedTheme>().activated {
        observe_settings(cx);
    }
    a11y_preferences::start(cx);
}

fn observe_settings(cx: &mut App) {
    yard_settings::observe::<ThemeSettings>(cx, |cx| {
        apply(cx, Reason::Settings);
    })
    .detach();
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
            apply(cx, Reason::Appearance);
        })
        .detach();
}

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

#[derive(Clone)]
pub(crate) struct ColorInputs {
    pub base: Arc<ThemeEntry>,
    pub requested: bool,
    pub forced_palette: Option<SystemPalette>,
}

pub(crate) struct AppliedFont {
    pub face: Font,
    family: SharedString,
    missing: bool,
    check: Option<Task<()>>,
}

impl AppliedFont {
    fn new(family: SharedString) -> Self {
        Self {
            face: font(family.clone()),
            family,
            missing: false,
            check: None,
        }
    }

    fn missing_family(&self) -> Option<SharedString> {
        self.missing.then(|| self.family.clone())
    }

    fn apply(&mut self, next: Self, force: bool, changed: &mut bool) -> Option<SharedString> {
        if force || self.face != next.face {
            *changed = true;
            tracing::debug!("applied");
        } else {
            tracing::debug!("unchanged");
        }
        if self.family == next.family {
            self.face.fallbacks = next.face.fallbacks;
            None
        } else {
            *self = next;
            Some(self.family.clone())
        }
    }
}

pub(crate) struct UiFont {
    base: AppliedFont,
    pub size: f32,
    raw_size: f32,
}

impl std::ops::Deref for UiFont {
    type Target = AppliedFont;

    fn deref(&self) -> &Self::Target {
        &self.base
    }
}

struct PreviewGuard;

/// Keeps a theme preview active until dropped.
#[must_use]
pub struct ThemePreview {
    _entity: Entity<PreviewGuard>,
}

struct ActivePreview {
    owner: EntityId,
    name: String,
}

pub(crate) struct AppliedTheme {
    pub colors: ColorInputs,
    pub font: UiFont,
    pub code: AppliedFont,
    pub density: theme::UiDensity,
    frame: Option<Mode>,
    name: String,
    missing: bool,
    activated: bool,
    preview: Option<ActivePreview>,
}

impl Global for AppliedTheme {}

impl AppliedTheme {
    pub fn new(base: Arc<ThemeEntry>) -> Self {
        Self {
            colors: ColorInputs {
                base,
                requested: false,
                forced_palette: None,
            },
            font: UiFont {
                base: AppliedFont::new(DEFAULT_UI_FONT_FAMILY.into()),
                size: DEFAULT_UI_FONT_SIZE,
                raw_size: DEFAULT_UI_FONT_SIZE,
            },
            code: AppliedFont::new(DEFAULT_CODE_FONT_FAMILY.into()),
            density: theme::UiDensity::Default,
            frame: None,
            name: String::new(),
            missing: false,
            activated: false,
            preview: None,
        }
    }
}

enum Reason {
    Startup,
    Settings,
    Appearance,
    Accessibility,
    ThemesLoaded,
    Preview,
}

struct Inputs<'a> {
    settings: &'a ThemeSettings,
    system: Appearance,
    catalog: &'a Catalog,
    requested: bool,
    forced_palette: Option<SystemPalette>,
    previous_base: Option<&'a Arc<ThemeEntry>>,
    preview: Option<&'a str>,
    previous_font: Option<&'a AppliedTheme>,
}

struct ResolvedTheme {
    mode: Mode,
    name: String,
    missing: bool,
    colors: ColorInputs,
    font: UiFont,
    code: AppliedFont,
    density: theme::UiDensity,
}

#[derive(Clone, Copy)]
enum FontRole {
    Ui,
    Code,
}

impl FontRole {
    fn default_family(self) -> &'static str {
        match self {
            Self::Ui => DEFAULT_UI_FONT_FAMILY,
            Self::Code => DEFAULT_CODE_FONT_FAMILY,
        }
    }

    fn applied(self, theme: &mut AppliedTheme) -> &mut AppliedFont {
        match self {
            Self::Ui => &mut theme.font.base,
            Self::Code => &mut theme.code,
        }
    }

    fn resolve(
        self,
        configured: Option<&str>,
        previous: Option<&AppliedFont>,
        fallbacks: Option<FontFallbacks>,
    ) -> AppliedFont {
        let family = configured.unwrap_or(self.default_family());
        let mut resolved = if let Some(previous) = previous.filter(|font| font.family == family) {
            AppliedFont {
                face: previous.face.clone(),
                family: previous.family.clone(),
                missing: previous.missing,
                check: None,
            }
        } else {
            AppliedFont::new(family.to_owned().into())
        };
        resolved.face.fallbacks = fallbacks;
        resolved
    }
}

fn resolve(input: Inputs<'_>) -> ResolvedTheme {
    let settings = input.settings;
    let appearance = match settings.mode {
        Mode::System => input.system,
        Mode::Dark => Appearance::Dark,
        Mode::Light => Appearance::Light,
    };
    let configured_name = match appearance {
        Appearance::Dark => &settings.dark,
        Appearance::Light => &settings.light,
    };
    let (name, configured) = match input
        .preview
        .and_then(|name| input.catalog.lookup(name).map(|entry| (name, entry)))
    {
        Some((preview_name, entry)) => (preview_name, Some(entry)),
        None => (
            configured_name.as_str(),
            input.catalog.lookup(configured_name),
        ),
    };
    let missing = configured.is_none();
    let mut base = configured
        .or_else(|| input.previous_base.cloned())
        .or_else(|| input.catalog.base_for(appearance))
        .expect("bundled fallback theme");
    if input.requested
        && input.forced_palette.is_none()
        && !base.high_contrast
        && let Some(contrast) = input.catalog.bundled_high_contrast(base.theme.appearance())
    {
        base = contrast;
    }
    let fallbacks = (!settings.font_fallbacks.is_empty())
        .then(|| FontFallbacks::from_fonts(settings.font_fallbacks.clone()));
    let raw_size = settings.ui_font_size.unwrap_or(DEFAULT_UI_FONT_SIZE);
    ResolvedTheme {
        mode: settings.mode,
        name: name.to_owned(),
        missing,
        colors: ColorInputs {
            base,
            requested: input.requested,
            forced_palette: input.forced_palette,
        },
        font: UiFont {
            base: FontRole::Ui.resolve(
                settings.ui_font_family.as_deref(),
                input.previous_font.map(|theme| &theme.font.base),
                fallbacks.clone(),
            ),
            size: raw_size.clamp(MIN_UI_FONT_SIZE, MAX_UI_FONT_SIZE),
            raw_size,
        },
        code: FontRole::Code.resolve(
            settings.code_font_family.as_deref(),
            input.previous_font.map(|theme| &theme.code),
            fallbacks,
        ),
        density: settings.ui_density.unwrap_or_default().into(),
    }
}

/// Previews the named theme while the returned handle is held.
pub fn preview_theme(cx: &mut App, name: &str) -> ThemePreview {
    let entity = cx.new(|cx: &mut Context<PreviewGuard>| {
        let owner = cx.entity_id();
        cx.on_release(move |_: &mut PreviewGuard, cx| {
            if !cx.has_global::<AppliedTheme>() {
                return;
            }
            let applied = cx.global_mut::<AppliedTheme>();
            if applied.preview.as_ref().is_some_and(|p| p.owner == owner) {
                applied.preview = None;
                apply(cx, Reason::Preview);
            }
        })
        .detach();
        PreviewGuard
    });
    let owner = entity.entity_id();
    cx.global_mut::<AppliedTheme>().preview = Some(ActivePreview {
        owner,
        name: name.to_owned(),
    });
    apply(cx, Reason::Preview);
    ThemePreview { _entity: entity }
}

pub(crate) fn accessibility_changed(cx: &mut App) {
    apply(cx, Reason::Accessibility);
}

pub(crate) fn themes_reloaded(cx: &mut App) -> bool {
    cx.global::<AppliedTheme>().activated && apply(cx, Reason::ThemesLoaded)
}

fn configured_theme(cx: &App, previous_base: Option<&Arc<ThemeEntry>>) -> ResolvedTheme {
    let settings = yard_settings::get::<ThemeSettings>(cx);
    let applied = cx.global::<AppliedTheme>();
    resolve(Inputs {
        settings,
        system: SystemAppearance::global(cx).0,
        catalog: cx.global::<Catalog>(),
        requested: a11y_preferences::contrast_requested(cx),
        forced_palette: colors::forced_palette(cx),
        previous_base,
        preview: applied.preview.as_ref().map(|p| p.name.as_str()),
        previous_font: Some(applied),
    })
}

fn apply(cx: &mut App, reason: Reason) -> bool {
    let mode = yard_settings::get::<ThemeSettings>(cx).mode;
    let frame = a11y_preferences::started(cx).then_some(mode);
    if matches!(reason, Reason::Appearance) && mode != Mode::System {
        tracing::debug!("mode is not system");
        return false;
    }

    let preview = matches!(reason, Reason::Preview);
    let previous = cx.global::<AppliedTheme>();
    let startup =
        !preview && (!previous.activated || (previous.frame.is_none() && frame.is_some()));
    let apply_settings = startup || matches!(reason, Reason::Startup | Reason::Settings);
    let fallback = (!cx.global::<Catalog>().extension_registration_closed
        && !matches!(reason, Reason::Accessibility | Reason::ThemesLoaded))
    .then_some(&previous.colors.base);
    let mut resolved = configured_theme(cx, fallback);
    let theme_changed = previous.name != resolved.name
        || previous.missing != resolved.missing
        || !Arc::ptr_eq(&previous.colors.base, &resolved.colors.base);
    let contrast_changed = previous.colors.requested != resolved.colors.requested;
    let apply_theme = match reason {
        Reason::Accessibility => {
            startup
                || contrast_changed
                || previous.colors.forced_palette != resolved.colors.forced_palette
        }
        Reason::ThemesLoaded => theme_changed,
        _ => true,
    };

    if !preview
        && apply_theme
        && frame.is_some()
        && (previous.frame != frame || theme_changed || contrast_changed)
    {
        let appearance = SystemAppearance::global(cx).0;
        update_native_frame(cx, mode);
        if mode == Mode::System && appearance != SystemAppearance::global(cx).0 {
            resolved = configured_theme(cx, None);
        }
    }
    let (preferences, refreshed) = if matches!(reason, Reason::Accessibility) {
        let colors = &resolved.colors;
        let contrast = colors::contrast_for(cx, &colors.base, colors.requested);
        let (group, did_refresh) = a11y_preferences::apply(cx, contrast);
        (Some(group), did_refresh)
    } else {
        (None, false)
    };
    if !apply_theme {
        return refreshed;
    }
    let mut changed = if preview {
        let overrides = yard_settings::get::<ThemeSettings>(cx)
            .color_customizations
            .clone();
        let rebuilt = colors::apply(cx, &resolved.colors, overrides, true);
        let applied = cx.global_mut::<AppliedTheme>();
        applied.colors = resolved.colors;
        applied.name = resolved.name;
        applied.missing = resolved.missing;
        tracing::trace!(theme = %applied.name, applied = rebuilt, "previewed theme");
        rebuilt
    } else {
        let managed = yard_settings::is_managed(cx, "theme", "mode");
        let (mode, name) = if managed {
            ("managed", "managed")
        } else {
            (resolved.mode.name(), resolved.name.as_str())
        };
        let _group = tracing::info_span!("theme-apply", mode = %mode, theme = %name).entered();
        let previous = cx.global::<AppliedTheme>();
        if resolved.missing && (!previous.missing || previous.name != resolved.name) {
            log::warn!("theme {} is not registered", resolved.name);
        }
        let overrides = yard_settings::get::<ThemeSettings>(cx)
            .color_customizations
            .clone();
        let rebuilt = colors::apply(cx, &resolved.colors, overrides, false);
        let applied = cx.global_mut::<AppliedTheme>();
        applied.colors = resolved.colors;
        applied.frame = frame;
        applied.name = resolved.name;
        applied.missing = resolved.missing;
        applied.activated = true;
        if rebuilt || (startup && !resolved.missing) {
            tracing::debug!("applied");
        } else if !resolved.missing {
            tracing::debug!("unchanged");
        }
        rebuilt
    };
    drop(preferences);
    if apply_settings {
        let applied = cx.global_mut::<AppliedTheme>();
        let ui = resolved.font;
        let missing_changed =
            applied.font.missing != ui.missing || applied.code.missing != resolved.code.missing;
        let ui_check = {
            let _group = tracing::info_span!(
                "ui-font-apply", family = %ui.family, size = %ui.raw_size,
                fallbacks = ui.face.fallbacks.as_ref().map_or(0, |list| list.fallback_list().len())
            )
            .entered();
            if ui.raw_size != ui.size && (startup || ui.raw_size != applied.font.raw_size) {
                log::warn!("ui_font_size {} is clamped to {}", ui.raw_size, ui.size);
            }
            let size_changed = ui.size != applied.font.size;
            applied.font.size = ui.size;
            applied.font.raw_size = ui.raw_size;
            applied
                .font
                .base
                .apply(ui.base, startup || size_changed, &mut changed)
        };
        let code_check = {
            let _group =
                tracing::info_span!("code-font-apply", family = %resolved.code.family).entered();
            applied.code.apply(resolved.code, startup, &mut changed)
        };
        {
            let density = resolved.density;
            let _group =
                tracing::info_span!("density-apply", density = %String::from(density)).entered();
            if startup || applied.density != density {
                applied.density = density;
                changed = true;
                tracing::debug!("applied");
            } else {
                tracing::debug!("unchanged");
            }
        }
        if missing_changed {
            cx.set_global(MissingFontChanged);
        }
        for (role, family) in [(FontRole::Ui, ui_check), (FontRole::Code, code_check)] {
            if let Some(family) = family {
                role.applied(cx.global_mut::<AppliedTheme>()).check = check_font(cx, role, family);
            }
        }
        let icons = yard_settings::get::<ThemeSettings>(cx)
            .product_icon_theme
            .clone();
        icon_registry::apply_product_icon_theme(cx, &icons);
    }
    if changed && !startup && !refreshed {
        cx.refresh_windows();
    }
    changed || refreshed
}

fn check_font(cx: &mut App, role: FontRole, family: SharedString) -> Option<Task<()>> {
    if family == role.default_family() || family == ".SystemUIFont" {
        return None;
    }
    let text_system = cx.text_system().clone();
    let span = match role {
        FontRole::Ui => tracing::info_span!("ui-font-check", %family),
        FontRole::Code => tracing::info_span!("code-font-check", %family),
    };
    Some(cx.spawn(async move |cx| {
        async move {
            let installed = cx
                .background_executor()
                .spawn(
                    async move {
                        text_system
                            .all_font_names()
                            .iter()
                            .any(|name| name == family.as_str())
                    }
                    .in_current_span(),
                )
                .await;
            cx.update(|cx| {
                let applied = role.applied(cx.global_mut::<AppliedTheme>());
                applied.check = None;
                if installed {
                    tracing::debug!("installed");
                } else {
                    tracing::debug!("missing");
                    log::warn!("font {} is not installed", applied.family);
                    applied.missing = true;
                    applied.face.family = role.default_family().into();
                    cx.set_global(MissingFontChanged);
                    cx.refresh_windows();
                }
            });
        }
        .instrument(span)
        .await;
    }))
}

/// Returns the active theme's name.
pub fn active_theme(cx: &App) -> String {
    cx.theme().name.to_string()
}

/// Published when the value returned by [`missing_ui_font`] or [`missing_code_font`] changes.
pub struct MissingFontChanged;
impl Global for MissingFontChanged {}

/// The configured UI font family when it is known not to be installed.
pub fn missing_ui_font(cx: &App) -> Option<SharedString> {
    cx.global::<AppliedTheme>().font.missing_family()
}

/// The configured code font family when it is known not to be installed.
pub fn missing_code_font(cx: &App) -> Option<SharedString> {
    cx.global::<AppliedTheme>().code.missing_family()
}

#[cfg(test)]
mod tests;
