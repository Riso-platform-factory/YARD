use gpui::App;
use std::mem::size_of;
use windows::{
    Foundation::TypedEventHandler,
    UI::ViewManagement::{UISettings, UISettingsAnimationsEnabledChangedEventArgs},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        UI::{
            Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::{
                CreateWindowExW, DestroyWindow, SPI_GETHIGHCONTRAST, SystemParametersInfoW,
                WM_SETTINGCHANGE, WM_SYSCOLORCHANGE, WS_POPUP,
            },
        },
    },
    core::{IInspectable, Result, w},
};

use super::{A11yPreferences, Provider, log_warning, publish, signal::Signal, warn, warn_with};

struct SettingsWindow {
    handle: HWND,
    signal: Box<Signal>,
}

impl SettingsWindow {
    fn new(signal: Signal) -> Result<Self> {
        let signal = Box::new(signal);
        // An invisible top-level window receives the WM_SETTINGCHANGE broadcast.
        // SAFETY: the predefined STATIC class accepts an empty title and no parent.
        let handle = unsafe {
            CreateWindowExW(
                Default::default(),
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                None,
                None,
            )?
        };
        let window = Self { handle, signal };
        // SAFETY: this same-thread window is destroyed before its boxed context is dropped.
        unsafe {
            SetWindowSubclass(
                handle,
                Some(setting_changed),
                0,
                &*window.signal as *const Signal as usize,
            )
            .ok()?;
        }
        Ok(window)
    }
}

impl Drop for SettingsWindow {
    fn drop(&mut self) {
        // SAFETY: the handle belongs to this app thread and the callback context is still alive.
        let _removed = unsafe { RemoveWindowSubclass(self.handle, Some(setting_changed), 0) };
        if let Err(error) = unsafe { DestroyWindow(self.handle) } {
            log::warn!("destroying accessibility settings window: {error}");
        }
    }
}

unsafe extern "system" fn setting_changed(
    handle: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    if message == WM_SETTINGCHANGE || message == WM_SYSCOLORCHANGE {
        // SAFETY: SettingsWindow retains the boxed signal through window destruction.
        unsafe { &*(data as *const Signal) }.notify();
    }
    // SAFETY: passes along the subclass callback's original arguments.
    unsafe { DefSubclassProc(handle, message, wparam, lparam) }
}

struct WinRtSettings {
    settings: UISettings,
    animations: Option<i64>,
    scale: Option<i64>,
    colors: Option<i64>,
}

impl WinRtSettings {
    fn subscribe(cx: &mut App, settings: UISettings, signal: Signal) -> Self {
        let motion_signal = signal.clone();
        let motion_changed = TypedEventHandler::<
            UISettings,
            UISettingsAnimationsEnabledChangedEventArgs,
        >::new(move |_, _| {
            motion_signal.notify();
            Ok(())
        });
        let color_signal = signal.clone();
        let colors_changed = TypedEventHandler::<UISettings, IInspectable>::new(move |_, _| {
            color_signal.notify();
            Ok(())
        });
        let scale_changed = TypedEventHandler::<UISettings, IInspectable>::new(move |_, _| {
            signal.notify();
            Ok(())
        });
        let animations = report(
            cx,
            "subscribing to animations preference",
            settings.AnimationsEnabledChanged(&motion_changed),
        );
        let scale = report(
            cx,
            "subscribing to text scale preference",
            settings.TextScaleFactorChanged(&scale_changed),
        );
        let colors = report(
            cx,
            "subscribing to system colors",
            settings.ColorValuesChanged(&colors_changed),
        );
        Self {
            colors,
            settings,
            animations,
            scale,
        }
    }
}

impl Drop for WinRtSettings {
    fn drop(&mut self) {
        if let Some(token) = self.animations {
            // The event source is being released during teardown.
            self.settings.RemoveAnimationsEnabledChanged(token).ok();
        }
        if let Some(token) = self.colors {
            // The event source is being released during teardown.
            self.settings.RemoveColorValuesChanged(token).ok();
        }
        if let Some(token) = self.scale {
            // The event source is being released during teardown.
            self.settings.RemoveTextScaleFactorChanged(token).ok();
        }
    }
}

pub(super) fn start(cx: &mut App) {
    let signal = Signal::default();
    let window;
    let winrt;
    {
        let _group = tracing::info_span!("a11y-preferences", source = "windows").entered();
        window = report(
            cx,
            "subscribing to WM_SETTINGCHANGE",
            SettingsWindow::new(signal.clone()),
        );
        winrt = report(cx, "opening Windows UISettings", UISettings::new())
            .map(|settings| WinRtSettings::subscribe(cx, settings, signal.clone()));
        read(cx, window.is_some(), winrt.as_ref());
    }
    let task = cx.spawn(async move |cx| {
        loop {
            signal.next().await;
            cx.update(|cx| {
                let _group = tracing::info_span!("a11y-preferences", source = "windows").entered();
                read(cx, window.is_some(), winrt.as_ref());
            });
        }
    });
    cx.global_mut::<Provider>()._watch = Some(task);
}

fn read(cx: &mut App, subscribed: bool, winrt: Option<&WinRtSettings>) {
    let high_contrast = subscribed
        .then(|| report(cx, "reading Windows high contrast", high_contrast()))
        .flatten();
    let reduce_motion = winrt
        .filter(|winrt| winrt.animations.is_some())
        .and_then(|winrt| {
            report(
                cx,
                "reading Windows animations preference",
                winrt.settings.AnimationsEnabled(),
            )
            .map(|enabled| !enabled)
        });
    let text_scale = winrt
        .filter(|winrt| winrt.scale.is_some())
        .and_then(|winrt| read_text_scale(cx, winrt.settings.TextScaleFactor(), log_warning));
    publish(
        cx,
        A11yPreferences {
            high_contrast,
            reduce_motion,
            text_scale,
        },
    );
}

fn decode_windows_text_scale(scale: f64) -> Option<f32> {
    if (1.0..=2.25).contains(&scale) {
        Some(scale as f32)
    } else {
        None
    }
}

fn read_text_scale(
    cx: &mut App,
    result: Result<f64>,
    emit_warning: impl FnOnce(&str),
) -> Option<f32> {
    let scale = report(cx, "reading Windows text scale preference", result)?;
    let decoded = decode_windows_text_scale(scale);
    if decoded.is_none() {
        warn_with(
            cx,
            format!("invalid Windows text scale {scale}"),
            emit_warning,
        );
    }
    decoded
}

fn report<T>(cx: &mut App, action: &str, result: Result<T>) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(error) => {
            warn(cx, format!("{action}: {error}"));
            None
        }
    }
}

fn high_contrast() -> Result<bool> {
    let mut settings = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    // SAFETY: SPI_GETHIGHCONTRAST writes a HIGHCONTRASTW of cbSize bytes into settings.
    unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            settings.cbSize,
            Some((&mut settings as *mut HIGHCONTRASTW).cast()),
            Default::default(),
        )?;
    }
    Ok(decode_windows_high_contrast(settings.dwFlags.0))
}

fn decode_windows_high_contrast(flags: u32) -> bool {
    flags & HCF_HIGHCONTRASTON.0 != 0
}

#[cfg(test)]
#[test]
fn windows_high_contrast_flags() {
    let on = HCF_HIGHCONTRASTON.0;
    assert!(decode_windows_high_contrast(on));
    assert!(!decode_windows_high_contrast(2));
    assert!(!decode_windows_high_contrast(2 | 4));
    assert!(decode_windows_high_contrast(on | 2 | 4));
    assert!(decode_windows_high_contrast(u32::MAX));
    assert!(!decode_windows_high_contrast(0));
}

#[cfg(test)]
#[test]
fn windows_text_scale_bounds_are_checked_before_narrowing() {
    assert_eq!(decode_windows_text_scale(1.0), Some(1.0));
    assert_eq!(decode_windows_text_scale(2.25), Some(2.25));
    for invalid in [
        0.0,
        -0.5,
        f64::NAN,
        f64::INFINITY,
        1.0_f64.next_down(),
        2.25_f64.next_up(),
    ] {
        assert_eq!(decode_windows_text_scale(invalid), None, "{invalid:?}");
    }
}

#[cfg(test)]
#[gpui::test]
fn repeated_invalid_windows_text_scale_warns_once(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| {
        cx.default_global::<Provider>();
        let mut warnings = Vec::new();
        for _ in 0..2 {
            let result = read_text_scale(cx, Ok(2.25_f64.next_up()), |cause| {
                warnings.push(cause.to_owned());
            });
            assert_eq!(result, None);
        }
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("invalid Windows text scale"));
    });
}
