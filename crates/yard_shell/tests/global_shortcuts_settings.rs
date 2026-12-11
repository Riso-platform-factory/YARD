#![cfg(feature = "dev")]

//! Settings-driven global-shortcut integration tests (#77 part B) driven through
//! real `yard_test::TestApp` startup and `app.write_settings(...)` with the
//! installed memory fake backend (`app.global_shortcuts_backend()`).
//!
//! Covers:
//! - empty defaults (YARD registers nothing by itself);
//! - live setting change (old registration released before new registration);
//! - bad chord leaving none active;
//! - native conflict leaving none active (and clean recovery);
//! - removal (`null` and missing section);
//! - disabled extension (`"extensions": { "<name>": false }`) leaving none active;
//! - no window with keep-alive preserving delivery, settings updates, and `reopen`.
//!
//! Assumed seam on `yard_test::TestApp`:
//! - `#[cfg(feature = "dev")] pub fn global_shortcuts_backend(&self) -> &GlobalShortcutBackend`
//!   (installed automatically by `TestApp` as `GlobalShortcutBackend::memory()`).

use gpui::{App, Global, TestAppContext, VisualTestContext};
use serde_json::json;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use yard_shell::{
    Extension, GlobalShortcutBackend, GlobalShortcutChord, GlobalShortcutError, GlobalShortcutOp,
    GlobalShortcutRegistration, GlobalShortcutRequest, LastWindowPolicy, reopen,
    set_last_window_policy,
};
use yard_test::TestApp;

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct QuickCaptureSettings {
    global_shortcut: Option<String>,
}

impl yard_settings::Settings for QuickCaptureSettings {
    const KEY: &'static str = "quick_capture";
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct PeerSettings {
    global_shortcut: Option<String>,
}

impl yard_settings::Settings for PeerSettings {
    const KEY: &'static str = "peer";
}

#[derive(Default)]
struct CaptureProbe {
    init_runs: usize,
    hits: usize,
    peer_hits: usize,
    last_error: Option<GlobalShortcutError>,
    reopen_on_press: bool,
    keep_alive: bool,
}

impl Global for CaptureProbe {}

struct SharedRequest(Rc<RefCell<Option<GlobalShortcutRequest>>>);

impl Future for SharedRequest {
    type Output = Option<Result<GlobalShortcutRegistration, GlobalShortcutError>>;

    fn poll(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        let mut slot = self.0.borrow_mut();
        let Some(request) = slot.as_mut() else {
            return std::task::Poll::Ready(None);
        };
        match std::pin::Pin::new(request).poll(cx) {
            std::task::Poll::Ready(result) => {
                *slot = None;
                std::task::Poll::Ready(Some(result))
            }
            std::task::Poll::Pending => std::task::Poll::Pending,
        }
    }
}

#[derive(Default)]
struct ShortcutSlot {
    pending_request: Option<Rc<RefCell<Option<GlobalShortcutRequest>>>>,
    pending_task: Option<gpui::Task<()>>,
    active: Option<GlobalShortcutRegistration>,
}

fn chord(raw: &str) -> GlobalShortcutChord {
    GlobalShortcutChord::parse(raw).expect("valid test chord")
}

fn init_quick_capture(cx: &mut App, ext: &Extension) {
    let (keep_alive, reopen_on_press) = {
        let probe = cx.default_global::<CaptureProbe>();
        probe.init_runs += 1;
        (probe.keep_alive, probe.reopen_on_press)
    };
    if keep_alive {
        ext.set_keep_alive(true, cx);
    }
    ext.register_settings::<QuickCaptureSettings>(cx);

    let ext_for_apply = ext.clone();
    let slot: Rc<RefCell<ShortcutSlot>> = Rc::default();
    let refresh = move |cx: &mut App| {
        // Always release the old registration before attempting the new one.
        let (prev_task, prev_request, prev_active) = {
            let mut state = slot.borrow_mut();
            (
                state.pending_task.take(),
                state.pending_request.take(),
                state.active.take(),
            )
        };
        drop(prev_task);
        if let Some(request) = prev_request {
            drop(request.borrow_mut().take());
        }
        drop(prev_active);

        let configured = yard_settings::get::<QuickCaptureSettings>(cx)
            .global_shortcut
            .clone();
        let Some(raw_chord) = configured else {
            cx.default_global::<CaptureProbe>().last_error = None;
            return;
        };

        let request = Rc::new(RefCell::new(Some(ext_for_apply.register_global_shortcut(
            cx,
            "capture",
            &raw_chord,
            move |cx| {
                cx.default_global::<CaptureProbe>().hits += 1;
                if reopen_on_press {
                    reopen(cx);
                }
            },
        ))));
        let shared = SharedRequest(request.clone());
        let slot_for_task = slot.clone();
        let request_for_check = request.clone();
        let task = cx.spawn(async move |cx| {
            if let Some(result) = shared.await {
                let mut state = slot_for_task.borrow_mut();
                if state
                    .pending_request
                    .as_ref()
                    .is_some_and(|current| Rc::ptr_eq(current, &request_for_check))
                {
                    state.pending_request = None;
                    state.pending_task = None;
                    match result {
                        Ok(reg) => {
                            state.active = Some(reg);
                            cx.update(|cx| {
                                cx.default_global::<CaptureProbe>().last_error = None;
                            });
                        }
                        Err(err) => {
                            cx.update(|cx| {
                                cx.default_global::<CaptureProbe>().last_error = Some(err);
                            });
                        }
                    }
                }
            }
        });
        let mut state = slot.borrow_mut();
        state.pending_request = Some(request);
        state.pending_task = Some(task);
    };

    refresh(cx);
    let refresh_on_change = refresh.clone();
    yard_settings::observe::<QuickCaptureSettings>(cx, move |cx| {
        refresh_on_change(cx);
    })
    .detach();
}

fn init_peer(cx: &mut App, ext: &Extension) {
    ext.register_settings::<PeerSettings>(cx);
    let ext_for_apply = ext.clone();
    let active: Rc<RefCell<Option<GlobalShortcutRegistration>>> = Rc::default();
    let task_slot: Rc<RefCell<Option<gpui::Task<()>>>> = Rc::default();
    let generation = Rc::new(Cell::new(0u64));

    let refresh = move |cx: &mut App| {
        let next_generation = generation.get() + 1;
        generation.set(next_generation);
        drop(task_slot.borrow_mut().take());
        drop(active.borrow_mut().take());

        let Some(raw_chord) = yard_settings::get::<PeerSettings>(cx)
            .global_shortcut
            .clone()
        else {
            return;
        };

        let req = ext_for_apply.register_global_shortcut(cx, "peer", &raw_chord, |cx| {
            cx.default_global::<CaptureProbe>().peer_hits += 1;
        });
        let active_for_task = active.clone();
        let generation_for_task = generation.clone();
        let task = cx.spawn(async move |_| {
            if let Ok(reg) = req.await
                && generation_for_task.get() == next_generation
            {
                *active_for_task.borrow_mut() = Some(reg);
            }
        });
        *task_slot.borrow_mut() = Some(task);
    };

    refresh(cx);
    let refresh_on_change = refresh.clone();
    yard_settings::observe::<PeerSettings>(cx, move |cx| {
        refresh_on_change(cx);
    })
    .detach();
}

#[gpui::test]
fn settings_field_drives_change_bad_chord_conflict_and_null_removal(cx: &mut TestAppContext) {
    // 1. Empty settings -> zero default registrations.
    let app = TestApp::builder()
        .extension("quick_capture", init_quick_capture)
        .settings(json!({}))
        .boot(cx);

    let backend: &GlobalShortcutBackend = app.global_shortcuts_backend();
    assert!(
        backend.active_chords().is_empty(),
        "YARD must register nothing by default"
    );
    assert!(backend.operations().is_empty());

    // 2. Enable via settings field -> registers and delivers presses.
    app.write_settings(
        cx,
        json!({ "quick_capture": { "global_shortcut": "ctrl-alt-shift-f8" } }),
    );
    assert_eq!(backend.active_chords(), vec![chord("ctrl-alt-shift-f8")]);
    assert_eq!(cx.read(|cx| cx.global::<CaptureProbe>().last_error), None);
    backend.press_chord("ctrl-alt-shift-f8");
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| cx.global::<CaptureProbe>().hits), 1);

    // 3. Change chord -> old registration is released BEFORE new registration is requested.
    backend.clear_operations();
    app.write_settings(
        cx,
        json!({ "quick_capture": { "global_shortcut": "ctrl-alt-shift-f9" } }),
    );
    assert_eq!(backend.active_chords(), vec![chord("ctrl-alt-shift-f9")]);
    assert_eq!(cx.read(|cx| cx.global::<CaptureProbe>().last_error), None);
    let ops: Vec<GlobalShortcutOp> = backend.operations();
    assert!(
        matches!(
            ops.as_slice(),
            [
                GlobalShortcutOp::Unregister { chord: old, .. },
                GlobalShortcutOp::Register { chord: new, .. },
            ] if *old == chord("ctrl-alt-shift-f8") && *new == chord("ctrl-alt-shift-f9")
        ),
        "changing settings must release the old chord before registering the new one: {ops:?}"
    );
    backend.press_chord("ctrl-alt-shift-f8");
    backend.press_chord("ctrl-alt-shift-f9");
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| cx.global::<CaptureProbe>().hits), 2);

    // 4. Bad chord -> releases old registration, reports InvalidChord, and leaves NONE active.
    app.write_settings(
        cx,
        json!({ "quick_capture": { "global_shortcut": "shift-f9" } }),
    );
    assert_eq!(
        cx.read(|cx| cx.global::<CaptureProbe>().last_error),
        Some(GlobalShortcutError::InvalidChord)
    );
    assert!(
        backend.active_chords().is_empty(),
        "a bad chord in settings must leave no shortcut active"
    );
    backend.press_chord("ctrl-alt-shift-f9");
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| cx.global::<CaptureProbe>().hits), 2);

    // 5. Conflict -> re-enable, then change to a chord held by another app: old released,
    //    reports Conflict, and leaves NONE active.
    app.write_settings(
        cx,
        json!({ "quick_capture": { "global_shortcut": "ctrl-alt-shift-f8" } }),
    );
    assert_eq!(backend.active_chords(), vec![chord("ctrl-alt-shift-f8")]);

    backend.reserve_system_chord("ctrl-alt-shift-f10");
    app.write_settings(
        cx,
        json!({ "quick_capture": { "global_shortcut": "ctrl-alt-shift-f10" } }),
    );
    assert_eq!(
        cx.read(|cx| cx.global::<CaptureProbe>().last_error),
        Some(GlobalShortcutError::Conflict)
    );
    assert!(
        backend.active_chords().is_empty(),
        "a conflicting chord change must leave no shortcut active"
    );
    backend.press_chord("ctrl-alt-shift-f8");
    backend.press_chord("ctrl-alt-shift-f10");
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| cx.global::<CaptureProbe>().hits), 2);

    // Releasing the external conflict and writing a fresh setting recovers cleanly.
    backend.release_system_chord("ctrl-alt-shift-f10");
    app.write_settings(
        cx,
        json!({ "quick_capture": { "global_shortcut": "ctrl-alt-shift-f9" } }),
    );
    assert_eq!(backend.active_chords(), vec![chord("ctrl-alt-shift-f9")]);
    assert_eq!(cx.read(|cx| cx.global::<CaptureProbe>().last_error), None);

    // 6. Removal with `null` turns the shortcut off cleanly.
    app.write_settings(cx, json!({ "quick_capture": { "global_shortcut": null } }));
    assert!(
        backend.active_chords().is_empty(),
        "setting global_shortcut to null must release the active shortcut"
    );
    assert_eq!(cx.read(|cx| cx.global::<CaptureProbe>().last_error), None);
    backend.press_chord("ctrl-alt-shift-f9");
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| cx.global::<CaptureProbe>().hits), 2);

    // Re-enable then remove the entire extension section -> also turns it off cleanly.
    app.write_settings(
        cx,
        json!({ "quick_capture": { "global_shortcut": "ctrl-alt-shift-f8" } }),
    );
    assert_eq!(backend.active_chords(), vec![chord("ctrl-alt-shift-f8")]);
    app.write_settings(cx, json!({}));
    assert!(backend.active_chords().is_empty());
    assert_eq!(cx.read(|cx| cx.global::<CaptureProbe>().last_error), None);
}

#[gpui::test]
fn disabled_extension_registers_nothing_and_leaves_chord_free_for_enabled_peer(
    cx: &mut TestAppContext,
) {
    let app = TestApp::builder()
        .extension("quick_capture", init_quick_capture)
        .extension("peer", init_peer)
        .settings(json!({
            "extensions": { "quick_capture": false },
            "quick_capture": { "global_shortcut": "ctrl-alt-shift-f9" },
        }))
        .boot(cx);

    let backend: &GlobalShortcutBackend = app.global_shortcuts_backend();
    assert_eq!(
        cx.read(|cx| cx.try_global::<CaptureProbe>().map_or(0, |p| p.init_runs)),
        0,
        "disabled extension must not run init"
    );
    assert!(
        backend.active_chords().is_empty(),
        "disabled extension's settings must not register any global shortcut"
    );
    assert!(backend.operations().is_empty());

    // Editing the disabled extension's settings still registers nothing.
    app.write_settings(
        cx,
        json!({
            "extensions": { "quick_capture": false },
            "quick_capture": { "global_shortcut": "ctrl-alt-shift-f8" },
        }),
    );
    assert!(backend.active_chords().is_empty());

    // An enabled peer extension can claim the same chord without hitting AlreadyRegistered.
    app.write_settings(
        cx,
        json!({
            "extensions": { "quick_capture": false },
            "quick_capture": { "global_shortcut": "ctrl-alt-shift-f9" },
            "peer": { "global_shortcut": "ctrl-alt-shift-f9" },
        }),
    );
    assert_eq!(backend.active_chords(), vec![chord("ctrl-alt-shift-f9")]);
    backend.press_chord("ctrl-alt-shift-f9");
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| cx.global::<CaptureProbe>().hits), 0);
    assert_eq!(cx.read(|cx| cx.global::<CaptureProbe>().peer_hits), 1);
}

#[gpui::test]
fn settings_driven_shortcut_works_without_a_window_while_keep_alive_is_held(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| {
        let probe = cx.default_global::<CaptureProbe>();
        probe.keep_alive = true;
        probe.reopen_on_press = true;
    });

    let app = TestApp::builder()
        .extension("quick_capture", init_quick_capture)
        .settings(json!({ "quick_capture": { "global_shortcut": "ctrl-alt-shift-f9" } }))
        .boot(cx);
    cx.update(|cx| set_last_window_policy(cx, LastWindowPolicy::Quit));

    let backend: &GlobalShortcutBackend = app.global_shortcuts_backend();
    assert_eq!(backend.active_chords(), vec![chord("ctrl-alt-shift-f9")]);

    // Close the only window while keep-alive keeps the application resident.
    let mut visual = VisualTestContext::from_window(app.window().into(), cx);
    assert!(!visual.simulate_close());
    cx.run_until_parked();
    assert!(
        cx.windows().is_empty(),
        "closing the last window must leave zero windows open while keep-alive prevents quit"
    );
    assert_eq!(
        backend.active_chords(),
        vec![chord("ctrl-alt-shift-f9")],
        "shortcut must remain active with zero windows while keep-alive is held"
    );

    // Updating the settings field while windowless swaps the active chord cleanly.
    app.write_settings(
        cx,
        json!({ "quick_capture": { "global_shortcut": "ctrl-alt-shift-f8" } }),
    );
    assert_eq!(backend.active_chords(), vec![chord("ctrl-alt-shift-f8")]);
    assert!(cx.windows().is_empty());

    // Pressing the shortcut while windowless invokes the callback and lets it reopen a window.
    backend.press_chord("ctrl-alt-shift-f8");
    cx.run_until_parked();
    assert_eq!(cx.read(|cx| cx.global::<CaptureProbe>().hits), 1);
    assert_eq!(
        cx.windows().len(),
        1,
        "callback calling yard_shell::reopen must reopen a window from the windowless state"
    );
}
