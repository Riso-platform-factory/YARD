#![cfg(feature = "dev")]
//! Test-harness spellcheck tests (#78 part B) for `yard_test::TestApp`.
//!
//! Verifies that `TestApp` installs `SpellcheckBackend::memory()` before
//! extensions initialize so no test reaches the real system, exposes the fake
//! through `TestApp::spellcheck_backend()`, wires `paths.data_dir()` for the
//! app's word list, makes no spellcheck calls by default, and works in both
//! `boot` and `boot_headless`.
//!
//! Assumed seams:
//! - `crates/yard_test/Cargo.toml`: `yard_ui = { workspace = true, default-features = false }`
//!   in `[dependencies]` and `"yard_ui/dev"` in `[features].dev`.
//! - `yard_test::TestApp`:
//!   - `#[cfg(feature = "dev")] pub fn spellcheck_backend(&self) -> &yard_ui::SpellcheckBackend`
//! - `yard_ui`:
//!   - `#[doc(hidden)] pub fn spellcheck_backend(cx: &App) -> Option<&SpellcheckBackend>`

use gpui::{App, AppContext as _, Entity, Global, SharedString, Task, TestAppContext};
use std::{
    fs,
    future::Future,
    pin::pin,
    task::{Context as TaskContext, Poll, Waker},
    thread,
    time::{Duration, Instant},
};
use yard_shell::Extension;
use yard_test::{TestApp, capture_trace};
use yard_ui::{
    SPELLCHECK_DELAY, Spellcheck, SpellcheckField, SpellcheckOp, SpellcheckStatus,
    spellcheck_backend, spellcheck_languages,
};

const TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Default)]
struct SpellcheckProbe {
    backend_debug: Option<String>,
    field: Option<Entity<SpellcheckField>>,
}

impl Global for SpellcheckProbe {}

fn probe_extension(cx: &mut App, _: &Extension) {
    let backend_debug = spellcheck_backend(cx).map(|backend| format!("{backend:?}"));
    if let Some(backend) = spellcheck_backend(cx).cloned() {
        backend.set_languages(&["en-US"]);
        backend.misspell("en-US", "speling", &["spelling"]);
    }
    let field = cx.new(|cx| SpellcheckField::new(Spellcheck::Language("en-US".into()), cx));
    let probe = cx.default_global::<SpellcheckProbe>();
    probe.backend_debug = backend_debug;
    probe.field = Some(field);
}

fn resolve_task<T: 'static>(mut poll_loop: impl FnMut(), task: Task<T>) -> T {
    let mut task = pin!(task);
    let waker = Waker::noop();
    let deadline = Instant::now() + TIMEOUT;
    loop {
        poll_loop();
        if let Poll::Ready(value) = task.as_mut().poll(&mut TaskContext::from_waker(waker)) {
            return value;
        }
        assert!(Instant::now() < deadline, "timed out resolving task");
        thread::sleep(Duration::from_millis(2));
    }
}

fn wait_until(what: &str, mut step: impl FnMut() -> bool) {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        if step() {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(2));
    }
}

#[gpui::test]
fn test_app_boot_installs_memory_fake_and_data_dir_without_native_calls(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    capture_trace(|_| {
        let app = TestApp::builder()
            .extension("probe", probe_extension)
            .boot(cx);

        let backend_debug = cx
            .read(|cx| cx.global::<SpellcheckProbe>().backend_debug.clone())
            .expect("TestApp::boot must install the spellcheck backend before extensions run");
        assert!(
            backend_debug.contains("memory"),
            "TestApp::boot must install the memory fake, got {backend_debug:?}"
        );
        assert!(
            format!("{:?}", app.spellcheck_backend()).contains("memory"),
            "TestApp::spellcheck_backend() must expose the memory fake"
        );

        let langs_task = cx.update(spellcheck_languages);
        assert_eq!(
            resolve_task(|| cx.run_until_parked(), langs_task),
            Ok(vec![SharedString::from("en-US")])
        );

        let field = cx.read(|cx| cx.global::<SpellcheckProbe>().field.clone().unwrap());
        wait_until("en-US status", || {
            cx.run_until_parked();
            field.read_with(cx, |f, _| f.status())
                == SpellcheckStatus::Available {
                    language: "en-US".into(),
                }
        });

        field.update(cx, |f, cx| f.set_text("speling".to_owned(), cx));
        cx.run_until_parked();
        cx.executor().advance_clock(SPELLCHECK_DELAY);
        wait_until("misspelling on memory fake", || {
            cx.run_until_parked();
            field.read_with(cx, |f, _| f.misspellings() == std::slice::from_ref(&(0..7)))
        });

        let target = field
            .read_with(cx, |f, _| f.action_target(0..7))
            .expect("target for speling");
        let learn_task = field.update(cx, |f, cx| f.learn_word(&target, cx));
        assert_eq!(resolve_task(|| cx.run_until_parked(), learn_task), Ok(()));

        let word_list = app.paths().data_dir().join("spellcheck").join("en-US.json");
        let contents = fs::read_to_string(&word_list).unwrap_or_else(|err| {
            panic!("expected isolated test word list at {word_list:?}: {err}")
        });
        assert!(contents.contains("speling"));
        assert!(
            app.spellcheck_backend()
                .calls()
                .iter()
                .all(|call| !matches!(call.op, SpellcheckOp::SystemDictionary)),
            "TestApp must never touch the system's dictionary"
        );

        assert!(
            app.spellcheck_backend()
                .calls()
                .iter()
                .any(|call| matches!(call.op, SpellcheckOp::Discover)),
            "TestApp::boot must discover languages on the installed memory fake"
        );
    });
}

#[gpui::test]
fn test_app_boot_starts_with_no_spellcheck_calls(cx: &mut TestAppContext) {
    capture_trace(|_| {
        let app = TestApp::builder().boot(cx);
        assert!(
            app.spellcheck_backend().calls().is_empty(),
            "booting with no spellchecked fields must make zero backend calls: {:?}",
            app.spellcheck_backend().calls()
        );
    });
}

#[test]
fn test_app_boot_headless_also_installs_memory_fake_and_data_dir() {
    capture_trace(|_| {
        let (app, mut cx) = TestApp::builder()
            .extension("probe", probe_extension)
            .boot_headless();
        cx.allow_parking();

        let langs_task = cx.update(spellcheck_languages);
        assert_eq!(
            resolve_task(|| cx.run_until_parked(), langs_task),
            Ok(vec![SharedString::from("en-US")])
        );

        let field = cx.update(|cx| cx.global::<SpellcheckProbe>().field.clone().unwrap());
        wait_until("headless en-US status", || {
            cx.run_until_parked();
            cx.update(|cx| {
                field.read(cx).status()
                    == SpellcheckStatus::Available {
                        language: "en-US".into(),
                    }
            })
        });

        cx.update(|cx| field.update(cx, |f, cx| f.set_text("speling".to_owned(), cx)));
        cx.run_until_parked();
        cx.advance_clock(SPELLCHECK_DELAY);
        wait_until("headless misspelling", || {
            cx.run_until_parked();
            cx.update(|cx| field.read(cx).misspellings() == std::slice::from_ref(&(0..7)))
        });

        let target = cx
            .update(|cx| field.read(cx).action_target(0..7))
            .expect("target for speling");
        let learn_task = cx.update(|cx| field.update(cx, |f, cx| f.learn_word(&target, cx)));
        assert_eq!(resolve_task(|| cx.run_until_parked(), learn_task), Ok(()));

        let word_list = app.paths().data_dir().join("spellcheck").join("en-US.json");
        assert!(
            word_list.exists(),
            "TestApp::boot_headless must wire paths.data_dir() for learned words"
        );

        assert!(
            app.spellcheck_backend()
                .calls()
                .iter()
                .any(|call| matches!(call.op, SpellcheckOp::Discover)),
            "TestApp::boot_headless must discover languages on the installed memory fake"
        );
    });
}
