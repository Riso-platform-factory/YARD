//! Detects system accessibility preferences and publishes them on the GPUI app thread.

use gpui::{App, Global, Task};
use std::collections::HashSet;
use tracing::span::EnteredSpan;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(any(target_os = "macos", target_os = "windows"))]
mod signal;
#[cfg(target_os = "windows")]
mod windows;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct A11yPreferences {
    pub high_contrast: Option<bool>,
    pub reduce_motion: Option<bool>,
    pub text_scale: Option<f32>,
}

#[derive(
    Clone, Copy, Debug, Default, serde::Deserialize, serde::Serialize, schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
enum Toggle {
    #[default]
    System,
    On,
    Off,
}

impl Toggle {
    fn resolve(self, detected: Option<bool>) -> bool {
        match self {
            Self::System => detected.unwrap_or(false),
            Self::On => true,
            Self::Off => false,
        }
    }
}

#[derive(Clone, Copy, Default, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
enum TextScale {
    #[default]
    System,
    Off,
}

/// Accessibility
#[derive(Default, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(default)]
#[schemars(extend("x-yard-page" = "accessibility"))]
struct Accessibility {
    /// Follow the system high-contrast preference, or explicitly turn it on or off.
    high_contrast: Toggle,
    /// Follow the system reduced-motion preference, or explicitly turn it on or off.
    reduce_motion: Toggle,
    /// Follow the system text scale or keep the configured UI font size.
    text_scale: TextScale,
}

impl yard_settings::Settings for Accessibility {
    const KEY: &'static str = "accessibility";
}

#[cfg(feature = "test-support")]
#[derive(Clone, Copy)]
enum FakeProvider {
    Pending,
    Read(Result<A11yPreferences, &'static str>),
}

type Palette = crate::forced_colors::SystemPalette;
type PaletteReader = Box<dyn FnMut(Option<bool>) -> Result<Option<Palette>, &'static str>>;

#[derive(Default)]
struct Provider {
    started: bool,
    palette: Option<Palette>,
    palette_reader: Option<PaletteReader>,
    detected: Option<A11yPreferences>,
    first_read_timeout: Option<Task<()>>,
    applied_text_scale: Option<f32>,
    unsupported: HashSet<&'static str>,
    failures: HashSet<String>,
    _watch: Option<Task<()>>,
    #[cfg(feature = "test-support")]
    fake: Option<FakeProvider>,
}

impl Global for Provider {}

pub(crate) fn started(cx: &App) -> bool {
    cx.try_global::<Provider>()
        .is_some_and(|provider| provider.started)
}

pub(crate) fn contrast_requested(cx: &App) -> bool {
    let Some(provider) = cx
        .try_global::<Provider>()
        .filter(|provider| provider.started)
    else {
        return false;
    };
    yard_settings::get::<Accessibility>(cx)
        .high_contrast
        .resolve(provider.detected.and_then(|prefs| prefs.high_contrast))
}

/// Whether non-essential motion should be reduced.
pub fn reduced_motion(cx: &App) -> bool {
    cx.reduce_motion()
}

/// The effective multiplier applied to the configured UI font size.
pub fn text_scale(cx: &App) -> f32 {
    cx.try_global::<Provider>()
        .and_then(|provider| provider.applied_text_scale)
        .unwrap_or(1.0)
}

pub(crate) fn apply(cx: &mut App, high_contrast: bool) -> (EnteredSpan, bool) {
    let settings = yard_settings::get::<Accessibility>(cx);
    let provider = cx.global::<Provider>();
    let detected = provider.detected.unwrap_or_default();
    let reduce_motion = settings.reduce_motion.resolve(
        detected
            .reduce_motion
            .or(provider.first_read_timeout.is_some().then_some(true)),
    );
    let scale = match settings.text_scale {
        TextScale::System => detected.text_scale.unwrap_or(1.0),
        TextScale::Off => 1.0,
    };
    let group = tracing::info_span!(
        "a11y-apply",
        forced_colors = crate::forced_colors::active_palette(cx).is_some(),
        high_contrast,
        reduce_motion,
        text_scale = f64::from(scale)
    )
    .entered();

    let scale_changed = text_scale(cx) != scale;
    if scale_changed {
        cx.global_mut::<Provider>().applied_text_scale = Some(scale);
    }
    let motion_changed = cx.reduce_motion() != reduce_motion;
    if motion_changed {
        cx.set_reduce_motion(reduce_motion);
    } else if scale_changed {
        cx.refresh_windows();
    }
    (group, motion_changed || scale_changed)
}

/// Registers the accessibility preferences section and its schema.
#[doc(hidden)]
pub fn register_accessibility_setting(cx: &mut App) {
    yard_settings::register_described::<Accessibility>(cx);
}

pub(crate) fn start(cx: &mut App) {
    cx.default_global::<Provider>().started = true;
    yard_settings::observe::<Accessibility>(cx, crate::theme_setting::accessibility_changed)
        .detach();
    read_provider(cx);
}

fn read_provider(cx: &mut App) {
    #[cfg(feature = "test-support")]
    if let Some(fake) = cx.global::<Provider>().fake {
        match fake {
            FakeProvider::Pending => {
                wait_for_first_read(cx);
                crate::theme_setting::accessibility_changed(cx);
            }
            FakeProvider::Read(result) => read_fake(cx, result),
        }
        return;
    }

    if !cx.is_test() {
        #[cfg(target_os = "linux")]
        {
            wait_for_first_read(cx);
            linux::start(cx);
        }
        #[cfg(target_os = "macos")]
        macos::start(cx);
        #[cfg(target_os = "windows")]
        windows::start(cx);
    }

    // Linux discovers the portal asynchronously. Apply the explicit overrides
    // before the first window even when the system snapshot is still pending.
    if cx.global::<Provider>().detected.is_none() {
        crate::theme_setting::accessibility_changed(cx);
    }
}

#[cfg(any(target_os = "linux", feature = "test-support"))]
fn wait_for_first_read(cx: &mut App) {
    let timer = cx
        .background_executor()
        .timer(std::time::Duration::from_millis(500));
    let timeout = cx.spawn(async move |cx| {
        timer.await;
        cx.update(|cx| {
            let _elapsed = cx.global_mut::<Provider>().first_read_timeout.take();
            crate::theme_setting::accessibility_changed(cx);
        });
    });
    cx.global_mut::<Provider>().first_read_timeout = Some(timeout);
}

#[cfg(any(windows, feature = "test-support"))]
pub(crate) fn set_palette_reader(
    cx: &mut App,
    reader: impl FnMut(Option<bool>) -> Result<Option<Palette>, &'static str> + 'static,
) {
    cx.default_global::<Provider>().palette_reader = Some(Box::new(reader));
}

pub(crate) fn active_system_palette(cx: &App) -> Option<Palette> {
    let provider = cx.try_global::<Provider>()?;
    if !provider.started || !contrast_requested(cx) {
        return None;
    }
    provider.palette
}

fn publish(cx: &mut App, mut detected: A11yPreferences) {
    tracing::debug!(?detected, "detected preferences");
    if let Some(scale) = detected.text_scale
        && !(1.0..=2.25).contains(&scale)
    {
        warn(cx, format!("invalid text scale {scale}"));
        detected.text_scale = None;
    }
    let provider = cx.global_mut::<Provider>();
    let trigger = if provider.detected.is_none() {
        "startup"
    } else {
        "notification"
    };
    let palette = match provider.palette_reader.as_mut() {
        Some(reader) => reader(detected.high_contrast),
        None => Ok(None),
    };
    let palette = match palette {
        Ok(palette) => palette,
        Err(cause) => {
            warn(cx, cause.into());
            None
        }
    };
    let provider = cx.global_mut::<Provider>();
    let palette_changed = provider.palette != palette;
    provider.palette = palette;
    tracing::debug!(
        trigger,
        available = palette.is_some(),
        changed = palette_changed
    );
    provider.first_read_timeout.take();
    for (key, available) in [
        ("high_contrast", detected.high_contrast.is_some()),
        ("reduce_motion", detected.reduce_motion.is_some()),
        ("text_scale", detected.text_scale.is_some()),
    ] {
        if !available && provider.unsupported.insert(key) {
            tracing::debug!(preference = key, "unsupported or unavailable preference");
        }
    }
    let previous = provider.detected.replace(detected);
    if previous != Some(detected) || palette_changed {
        crate::theme_setting::accessibility_changed(cx);
    }
    tracing::debug!(
        high_contrast = crate::colors::high_contrast(cx),
        reduce_motion = reduced_motion(cx),
        text_scale = text_scale(cx),
        "effective preferences"
    );
}

fn warn(cx: &mut App, cause: String) {
    warn_with(cx, cause, log_warning);
}

fn log_warning(cause: &str) {
    log::warn!("could not follow system accessibility preferences: {cause}");
}

fn warn_with(cx: &mut App, cause: String, emit: impl FnOnce(&str)) {
    tracing::debug!(%cause, "accessibility preferences unavailable");
    if cx.global_mut::<Provider>().failures.insert(cause.clone()) {
        emit(&cause);
    }
}

#[cfg(feature = "test-support")]
fn read_fake(cx: &mut App, fake: Result<A11yPreferences, &'static str>) {
    let _group = tracing::info_span!("a11y-preferences", source = "test").entered();
    let detected = fake.unwrap_or_else(|cause| {
        warn(cx, cause.into());
        A11yPreferences::default()
    });
    publish(cx, detected);
}

#[cfg(feature = "test-support")]
fn replace_provider(cx: &mut App, fake: Result<A11yPreferences, &'static str>) {
    let provider = cx.default_global::<Provider>();
    provider.fake = Some(FakeProvider::Read(fake));
    provider._watch = None;
    if provider.started {
        read_fake(cx, fake);
    }
}

/// Starts the test provider with its first read pending.
#[cfg(feature = "test-support")]
pub fn set_system_a11y_preferences_pending_for_test(cx: &mut App) {
    let provider = cx.default_global::<Provider>();
    provider.fake = Some(FakeProvider::Pending);
    provider._watch = None;
    provider.first_read_timeout = None;
    provider.detected = None;
    if provider.started {
        read_provider(cx);
    }
}

#[cfg(feature = "test-support")]
pub fn set_system_a11y_preferences_for_test(cx: &mut App, preferences: A11yPreferences) {
    replace_provider(cx, Ok(preferences));
}

#[cfg(feature = "test-support")]
pub fn set_system_a11y_read_error_for_test(cx: &mut App, cause: &'static str) {
    replace_provider(cx, Err(cause));
}

/// Leaves the fake provider and resumes following system preferences.
#[cfg(feature = "test-support")]
pub fn restore_system_a11y_preferences_after_test(cx: &mut App) {
    let _group = tracing::info_span!("a11y-preferences-restore").entered();
    let provider = cx.default_global::<Provider>();
    provider.fake = None;
    provider._watch = None;
    provider.first_read_timeout = None;
    provider.detected = None;
    provider.palette = None;
    provider.palette_reader = None;
    let started = provider.started;
    crate::forced_colors::install_system_reader(cx);
    if started {
        read_provider(cx);
    }
}

#[cfg(all(test, feature = "test-support"))]
mod restore_tests {
    use super::*;

    #[gpui::test]
    fn restore_before_start_clears_fake_without_starting_provider(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            set_system_a11y_preferences_for_test(cx, A11yPreferences::default());
            restore_system_a11y_preferences_after_test(cx);
            let provider = cx.global::<Provider>();
            assert!(provider.fake.is_none());
            assert!(!provider.started);
            assert!(provider.detected.is_none());
            assert!(provider._watch.is_none());
            assert!(provider.first_read_timeout.is_none());
        });
    }

    #[gpui::test]
    fn restore_started_provider_discards_fake_and_pending_read(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let settings = dir.path().join("settings.json");
        std::fs::write(&settings, "{}").unwrap();
        cx.update(|cx| {
            yard_settings::init(cx);
            yard_settings::load(cx, settings);
            crate::init(cx);
            crate::apply_theme_setting(cx);
            register_accessibility_setting(cx);
            crate::theme_setting::finish_theme_startup(cx);
            set_system_a11y_preferences_pending_for_test(cx);
            assert!(cx.global::<Provider>().first_read_timeout.is_some());
            restore_system_a11y_preferences_after_test(cx);
            let provider = cx.global::<Provider>();
            assert!(provider.started);
            assert!(provider.fake.is_none());
            assert!(provider.detected.is_none());
            assert!(provider.first_read_timeout.is_none());
            // GPUI tests deliberately skip the native watcher; restoring must
            // return to that same system-provider path, rather than a fake.
            assert!(provider._watch.is_none());
            set_system_a11y_preferences_for_test(
                cx,
                A11yPreferences {
                    reduce_motion: Some(true),
                    ..Default::default()
                },
            );
            assert_eq!(
                cx.global::<Provider>().detected.unwrap().reduce_motion,
                Some(true)
            );
            restore_system_a11y_preferences_after_test(cx);
            assert!(cx.global::<Provider>().fake.is_none());
            assert!(cx.global::<Provider>().detected.is_none());
        });
    }
}
