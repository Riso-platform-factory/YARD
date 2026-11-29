//! Detects system accessibility preferences and publishes them on the GPUI app thread.

use gpui::{App, Global, Task};
use std::collections::HashSet;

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
enum Contrast {
    #[default]
    System,
    On,
    Off,
}

/// Accessibility
#[derive(Default, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(default)]
struct Accessibility {
    /// Follow the system high-contrast preference, or explicitly turn it on or off.
    high_contrast: Contrast,
}

impl yard_settings::Settings for Accessibility {
    const KEY: &'static str = "accessibility";
}

#[derive(Default)]
struct Provider {
    started: bool,
    detected: Option<A11yPreferences>,
    unsupported: HashSet<&'static str>,
    failures: HashSet<String>,
    _watch: Option<Task<()>>,
    #[cfg(feature = "test-support")]
    fake: Option<Result<A11yPreferences, &'static str>>,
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
    match yard_settings::get::<Accessibility>(cx).high_contrast {
        Contrast::System => provider
            .detected
            .and_then(|prefs| prefs.high_contrast)
            .unwrap_or(false),
        Contrast::On => true,
        Contrast::Off => false,
    }
}

/// Registers the accessibility preferences section and its schema.
#[doc(hidden)]
pub fn register_accessibility_setting(cx: &mut App) {
    yard_settings::register_described::<Accessibility>(cx);
}

pub(crate) fn start(cx: &mut App) {
    cx.default_global::<Provider>().started = true;
    yard_settings::observe::<Accessibility>(cx, crate::theme_setting::contrast_changed).detach();

    #[cfg(feature = "test-support")]
    if let Some(fake) = cx.global::<Provider>().fake {
        read_fake(cx, fake);
        return;
    }

    if cx.is_test() {
        return;
    }

    #[cfg(target_os = "linux")]
    linux::start(cx);
    #[cfg(target_os = "macos")]
    macos::start(cx);
    #[cfg(target_os = "windows")]
    windows::start(cx);
}

fn publish(cx: &mut App, detected: A11yPreferences) {
    let provider = cx.global_mut::<Provider>();
    for (key, available) in [
        ("high_contrast", detected.high_contrast.is_some()),
        ("reduce_motion", detected.reduce_motion.is_some()),
        ("text_scale", detected.text_scale.is_some()),
    ] {
        if !available && provider.unsupported.insert(key) {
            tracing::debug!(preference = key, "unsupported or unavailable preference");
        }
    }
    tracing::debug!(?detected, "detected preferences");
    let previous = provider.detected.replace(detected);
    if previous != Some(detected) {
        crate::theme_setting::contrast_changed(cx);
    }
    tracing::debug!(
        high_contrast = crate::colors::high_contrast(cx),
        reduce_motion = cx.reduce_motion(),
        text_scale = 1.0,
        "effective preferences"
    );
}

pub(crate) fn apply_span(cx: &App, high_contrast: bool) -> tracing::Span {
    // TODO(a11y-preferences): Apply reduced motion and text scale in Part B.
    tracing::info_span!(
        "a11y-apply",
        high_contrast,
        reduce_motion = cx.reduce_motion(),
        text_scale = 1.0
    )
}

fn warn(cx: &mut App, cause: String) {
    tracing::debug!(%cause, "accessibility preferences unavailable");
    if cx.global_mut::<Provider>().failures.insert(cause.clone()) {
        log::warn!("could not follow system accessibility preferences: {cause}");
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
    provider.fake = Some(fake);
    provider._watch = None;
    if provider.started {
        read_fake(cx, fake);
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
