#![cfg(feature = "dev")]

//! Test-harness global-shortcuts tests (#77 part B) for `yard_test::TestApp`.
//!
//! Verifies that `TestApp` installs `GlobalShortcutBackend::memory()` before
//! extensions initialize so no test reaches the real system, exposes the fake
//! through `TestApp::global_shortcuts_backend()`, registers nothing by default,
//! and delivers fake presses to the extension callback.
//!
//! Assumed seam on `yard_test::TestApp`:
//! - `#[cfg(feature = "dev")] pub fn global_shortcuts_backend(&self) -> &GlobalShortcutBackend`

use gpui::{App, Global, TestAppContext};
use yard_shell::{
    Extension, GlobalShortcutChord, GlobalShortcutRegistration, global_shortcuts_backend,
};
use yard_test::{TestApp, capture_trace};

#[derive(Default)]
struct ShortcutProbe {
    hits: usize,
    registration: Option<GlobalShortcutRegistration>,
}

impl Global for ShortcutProbe {}

fn capture_extension(cx: &mut App, extension: &Extension) {
    let request = extension.register_global_shortcut(cx, "capture", "ctrl-alt-shift-f9", |cx| {
        cx.default_global::<ShortcutProbe>().hits += 1;
    });
    cx.spawn(async move |cx| {
        if let Ok(registration) = request.await {
            cx.update(|cx| {
                cx.default_global::<ShortcutProbe>().registration = Some(registration);
            });
        }
    })
    .detach();
}

#[gpui::test]
fn test_app_boot_installs_memory_fake_and_delivers_presses_without_native_calls(
    cx: &mut TestAppContext,
) {
    capture_trace(|trace| {
        let app = TestApp::builder()
            .extension("capture", capture_extension)
            .boot(cx);

        assert!(
            cx.read(|cx| global_shortcuts_backend(cx).is_some()),
            "TestApp::boot must install the global-shortcuts backend"
        );
        assert!(
            cx.read(|cx| cx.global::<ShortcutProbe>().registration.is_some()),
            "extension registration during TestApp::boot must confirm against the memory fake"
        );

        let expected = GlobalShortcutChord::parse("ctrl-alt-shift-f9").unwrap();
        assert_eq!(
            app.global_shortcuts_backend().active_chords(),
            vec![expected]
        );

        // Pressing through the installed memory fake reaches the extension callback.
        app.global_shortcuts_backend()
            .press_chord("ctrl-alt-shift-f9");
        cx.run_until_parked();
        assert_eq!(cx.update(|cx| cx.global::<ShortcutProbe>().hits), 1);

        // Repeat and release through the fake do not fire again.
        app.global_shortcuts_backend()
            .repeat_chord("ctrl-alt-shift-f9");
        app.global_shortcuts_backend()
            .release_chord("ctrl-alt-shift-f9");
        cx.run_until_parked();
        assert_eq!(cx.read(|cx| cx.global::<ShortcutProbe>().hits), 1);

        // Trace confirms the memory backend handled registration (nothing native was called).
        let register_group = trace
            .groups()
            .into_iter()
            .find(|group| group.name == "global-shortcut-register")
            .expect("expected global-shortcut-register span during TestApp::boot");
        assert_eq!(
            register_group.fields.get("backend").map(String::as_str),
            Some("memory"),
            "TestApp must route global shortcuts through the memory fake: {register_group:#?}"
        );
    });
}

#[gpui::test]
fn test_app_boot_starts_with_zero_default_global_shortcuts(cx: &mut TestAppContext) {
    capture_trace(|_| {
        let app = TestApp::builder().boot(cx);
        assert!(app.global_shortcuts_backend().active_chords().is_empty());
        assert!(app.global_shortcuts_backend().operations().is_empty());
    });
}

#[test]
fn test_app_boot_headless_also_installs_memory_fake() {
    capture_trace(|trace| {
        let (app, mut cx) = TestApp::builder()
            .extension("capture", capture_extension)
            .boot_headless();

        let expected = GlobalShortcutChord::parse("ctrl-alt-shift-f9").unwrap();
        assert_eq!(
            app.global_shortcuts_backend().active_chords(),
            vec![expected]
        );

        app.global_shortcuts_backend()
            .press_chord("ctrl-alt-shift-f9");
        cx.run_until_parked();
        assert_eq!(cx.update(|cx| cx.global::<ShortcutProbe>().hits), 1);

        let register_group = trace
            .groups()
            .into_iter()
            .find(|group| group.name == "global-shortcut-register")
            .expect("expected global-shortcut-register span during TestApp::boot_headless");
        assert_eq!(
            register_group.fields.get("backend").map(String::as_str),
            Some("memory"),
            "TestApp::boot_headless must install the memory fake: {register_group:#?}"
        );
    });
}
