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
                WM_SETTINGCHANGE, WS_POPUP,
            },
        },
    },
    core::{IInspectable, Result, w},
};

use super::{A11yPreferences, Provider, publish, signal::Signal, warn};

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
        let _ = unsafe { RemoveWindowSubclass(self.handle, Some(setting_changed), 0) };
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
    if message == WM_SETTINGCHANGE {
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
        Self {
            settings,
            animations,
            scale,
        }
    }
}

impl Drop for WinRtSettings {
    fn drop(&mut self) {
        if let Some(token) = self.animations {
            let _ = self.settings.RemoveAnimationsEnabledChanged(token);
        }
        if let Some(token) = self.scale {
            let _ = self.settings.RemoveTextScaleFactorChanged(token);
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
        .and_then(|winrt| {
            report(
                cx,
                "reading Windows text scale preference",
                winrt.settings.TextScaleFactor(),
            )
            .filter(|scale| (1.0..=2.25).contains(scale))
            .map(|scale| scale as f32)
        });
    publish(
        cx,
        A11yPreferences {
            high_contrast,
            reduce_motion,
            text_scale,
        },
    );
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
