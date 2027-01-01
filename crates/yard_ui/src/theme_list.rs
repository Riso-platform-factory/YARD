use gpui::{App, Global, SharedString, Task};
use theme::{ActiveTheme, Appearance, SystemAppearance, ThemeRegistry};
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
struct PendingMode {
    last: Option<Mode>,
    pending: usize,
}
impl Global for PendingMode {}

fn effective_mode(cx: &App) -> Mode {
    cx.try_global::<PendingMode>()
        .and_then(|pending| pending.last)
        .unwrap_or_else(|| yard_settings::get::<ThemeSettings>(cx).mode)
}

fn track_mode_write(
    cx: &mut App,
    mode: Mode,
    task: Task<yard_settings::WriteOutcome>,
    span: tracing::Span,
    preview: Option<crate::theme_setting::ThemePreview>,
    on_done: impl FnOnce(yard_settings::WriteOutcome) + 'static,
) {
    let state = cx.default_global::<PendingMode>();
    state.last = Some(mode);
    state.pending += 1;
    cx.spawn(async move |cx| {
        let outcome = task.instrument(span.clone()).await;
        cx.update(|cx| {
            let state = cx.global_mut::<PendingMode>();
            state.pending -= 1;
            if state.pending == 0 {
                state.last = None;
            }
        });
        span.in_scope(|| on_done(outcome));
        if let Some(preview) = preview {
            cx.update(|_| drop(preview));
        }
    })
    .detach();
}

/// Switches between explicit light and dark modes; `system` flips from what shows now.
pub fn toggle_theme_mode(cx: &mut App) {
    let next = match effective_mode(cx) {
        Mode::Light => Mode::Dark,
        Mode::Dark => Mode::Light,
        Mode::System => match cx.theme().appearance() {
            Appearance::Light => Mode::Dark,
            Appearance::Dark => Mode::Light,
        },
    };
    let task = yard_settings::write::<ThemeSettings>(cx, "mode", serde_json::json!(next.name()));
    track_mode_write(cx, next, task, tracing::Span::none(), None, |_| {});
}

/// Writes the theme setting so that `name` shows, as Zed's selector does.
pub fn choose_theme(cx: &mut App, name: &str) {
    let preview = crate::theme_setting::preview_theme(cx, name);
    let span = tracing::info_span!("theme-choose", name);
    let _group = span.enter();
    let Ok(theme) = ThemeRegistry::global(cx).get(name) else {
        log::error!("theme {name} is not registered");
        return;
    };
    let appearance = theme.appearance();
    let (field, target_mode) = match appearance {
        Appearance::Light => ("light", Mode::Light),
        Appearance::Dark => ("dark", Mode::Dark),
    };
    let keep_system =
        matches!(effective_mode(cx), Mode::System) && appearance == SystemAppearance::global(cx).0;
    let mode = if keep_system {
        "system"
    } else {
        target_mode.name()
    };
    let name = serde_json::json!(name);
    let task = if keep_system {
        yard_settings::write_fields::<ThemeSettings>(cx, &[(field, name)])
    } else {
        yard_settings::write_fields::<ThemeSettings>(
            cx,
            &[(field, name), ("mode", serde_json::json!(mode))],
        )
    };
    drop(_group);
    let log_chosen = move |outcome: yard_settings::WriteOutcome| {
        if !matches!(outcome, yard_settings::WriteOutcome::Refused(_)) {
            tracing::debug!(field, mode, "theme chosen");
        }
    };
    if keep_system {
        cx.spawn(async move |cx| {
            let outcome = task.instrument(span.clone()).await;
            span.in_scope(|| log_chosen(outcome));
            cx.update(|_| drop(preview));
        })
        .detach();
    } else {
        track_mode_write(cx, target_mode, task, span, Some(preview), log_chosen);
    }
}
