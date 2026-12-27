use gpui::{App, Global, SharedString};
use theme::{Appearance, SystemAppearance, ThemeRegistry};
use tracing::Instrument;

use crate::{
    theme_catalog::Catalog,
    theme_setting::{Mode, ThemeSettings},
};

/// Whether a registered theme is light or dark.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ThemeAppearance {
    Light,
    Dark,
}

impl ThemeAppearance {
    pub(crate) fn to_internal(self) -> Appearance {
        match self {
            Self::Light => Appearance::Light,
            Self::Dark => Appearance::Dark,
        }
    }
}

/// A theme's name, appearance, and contrast metadata.
#[derive(PartialEq, Eq)]
pub struct ThemeEntry {
    pub name: SharedString,
    pub appearance: ThemeAppearance,
    pub high_contrast: bool,
    pub missing: bool,
}

impl ThemeEntry {
    /// Adds the localized status when the theme has high contrast or is missing.
    pub fn label(&self, cx: &App) -> SharedString {
        let key = match (self.missing, self.high_contrast) {
            (true, _) => "yard_ui.theme_missing",
            (false, true) => "yard_ui.theme_high_contrast",
            (false, false) => return self.name.clone(),
        };
        let status = yard_i18n::t(cx, key);
        format!("{} ({status})", self.name).into()
    }
}

/// Published when the effective entries in the theme list change.
pub struct ThemeListChanged;
impl Global for ThemeListChanged {}

pub(crate) fn refresh(cx: &mut App, choices_changed: bool) {
    if choices_changed {
        crate::theme_description::refresh_theme_suggestions(cx);
        cx.set_global(ThemeListChanged);
    }
    if !crate::theme_setting::themes_reloaded(cx) {
        cx.refresh_windows();
    }
}

/// Every registered theme: dark first, then light, each group by name.
pub fn theme_list(cx: &App) -> Vec<ThemeEntry> {
    let mut themes = ThemeRegistry::global(cx).list();
    themes.sort_unstable_by(|a, b| {
        a.appearance
            .is_light()
            .cmp(&b.appearance.is_light())
            .then(a.name.cmp(&b.name))
    });
    themes
        .into_iter()
        .map(|theme| ThemeEntry {
            high_contrast: Catalog::get(cx, &theme.name).is_some_and(|entry| entry.high_contrast),
            missing: false,
            name: theme.name,
            appearance: match theme.appearance {
                Appearance::Light => ThemeAppearance::Light,
                Appearance::Dark => ThemeAppearance::Dark,
            },
        })
        .collect()
}

/// Options for a picker. A missing configured name is kept in the list.
pub fn theme_choices(cx: &App, appearance: ThemeAppearance, selected: &str) -> Vec<ThemeEntry> {
    let mut themes = theme_list(cx);
    themes.retain(|entry| entry.appearance == appearance || entry.name == selected);
    if !themes.iter().any(|entry| entry.name == selected) {
        themes.push(ThemeEntry {
            name: selected.to_owned().into(),
            appearance,
            high_contrast: false,
            missing: true,
        });
    }
    themes
}

/// The registered themes and any missing configured choices for the theme picker.
pub fn theme_picker_list(cx: &App) -> Vec<ThemeEntry> {
    let settings = yard_settings::get::<ThemeSettings>(cx);
    let mut entries = theme_list(cx);
    let missing: Vec<_> = [
        (ThemeAppearance::Dark, settings.dark.as_str()),
        (ThemeAppearance::Light, settings.light.as_str()),
    ]
    .into_iter()
    .filter(|(_, name)| !entries.iter().any(|entry| entry.name == *name))
    .map(|(appearance, name)| ThemeEntry {
        name: name.to_owned().into(),
        appearance,
        high_contrast: false,
        missing: true,
    })
    .collect();
    entries.extend(missing);
    entries.sort_by(|a, b| {
        (a.appearance == ThemeAppearance::Light)
            .cmp(&(b.appearance == ThemeAppearance::Light))
            .then(a.name.cmp(&b.name))
    });
    entries
}

#[derive(Default)]
struct PendingModeChanges(usize);
impl Global for PendingModeChanges {}

/// Writes the theme setting so that `name` shows, as Zed's selector does.
pub fn choose_theme(cx: &mut App, name: &str) {
    let span = tracing::info_span!("theme-choose", name);
    let _group = span.enter();
    let Ok(theme) = ThemeRegistry::global(cx).get(name) else {
        log::error!("theme {name} is not registered");
        return;
    };
    let appearance = theme.appearance();
    let field = match appearance {
        Appearance::Light => "light",
        Appearance::Dark => "dark",
    };
    let keep_system = matches!(yard_settings::get::<ThemeSettings>(cx).mode, Mode::System)
        && appearance == SystemAppearance::global(cx).0
        && cx.default_global::<PendingModeChanges>().0 == 0;
    let mode = if keep_system { "system" } else { field };
    let name = serde_json::json!(name);
    let (write_name, write_mode) = if keep_system {
        (yard_settings::write::<ThemeSettings>(cx, field, name), None)
    } else {
        cx.default_global::<PendingModeChanges>().0 += 1;
        let [name, mode] = yard_settings::write_pair::<ThemeSettings>(
            cx,
            [(field, name), ("mode", serde_json::json!(mode))],
            span.clone(),
        );
        (name, Some(mode))
    };
    drop(_group);
    cx.spawn(async move |cx| {
        async move {
            let name = write_name.await;
            if let Some(write_mode) = write_mode {
                let result = write_mode.await;
                cx.update(|cx| cx.global_mut::<PendingModeChanges>().0 -= 1);
                if matches!(result, yard_settings::WriteOutcome::Refused(_)) {
                    return;
                }
            }
            if !matches!(name, yard_settings::WriteOutcome::Refused(_)) {
                tracing::debug!(field, mode, "theme chosen");
            }
        }
        .instrument(span)
        .await
    })
    .detach();
}
