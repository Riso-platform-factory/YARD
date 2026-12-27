//! Handle registration, ownership, window/residency/quit lifetime, settings
//! non-persistence, and UI-thread delivery tests for `yard_shell/global_shortcuts`
//! (#77 part A) through the real `Extension` handle and the recording fake
//! backend (`GlobalShortcutBackend::memory`).
//!
//! Assumed public and hidden test-fake seams in `yard_shell`:
//! - `Extension::register_global_shortcut(&self, cx: &mut App, id: &str, chord: &str, callback: impl FnMut(&mut App) + 'static) -> GlobalShortcutRequest`
//! - `GlobalShortcutRegistration`:
//!   - `Drop` releases the shortcut and invalidates queued/future presses
//!   - `pub fn close(self) -> Task<Result<(), GlobalShortcutError>>` releases the shortcut
//!     and reports a native release failure while still retiring the callback
//!   - Redacted `Debug`
//! - `GlobalShortcutError`:
//!   - `InvalidChord`
//!   - `DuplicateId`
//!   - `AlreadyRegistered`
//!   - `Conflict`
//!   - `Unavailable(GlobalShortcutUnavailable)`
//!   - `Failed`
//! - `GlobalShortcutUnavailable`:
//!   - `NoBackend`, `ShuttingDown`, `Wayland`, `UnknownSession`, `NoService`, `UnsupportedPlatform`
//! - `GlobalShortcutBackend`:
//!   - `GlobalShortcutBackend::system() -> Self`
//!   - `GlobalShortcutBackend::memory() -> Self`
//!   - `set_global_shortcuts_backend(&mut App, GlobalShortcutBackend)`
//!   - `global_shortcuts_backend(&App) -> Option<&GlobalShortcutBackend>`
//! - Hidden memory-fake methods and types on `GlobalShortcutBackend` (`#[doc(hidden)]`):
//!   - `GlobalShortcutOp::{Register { native_id: u64, chord: GlobalShortcutChord }, Unregister { native_id: u64, chord: GlobalShortcutChord }}`
//!   - `GlobalShortcutNativeEvent::{Press, Repeat, Release}`
//!   - `PendingGlobalShortcutRegister` (`.chord() -> &GlobalShortcutChord`, `.confirm() -> u64`, `.conflict()`, `.fail()`)
//!   - `active_chords(&self) -> Vec<GlobalShortcutChord>`
//!   - `native_id_for(&self, chord: &GlobalShortcutChord) -> Option<u64>`
//!   - `operations(&self) -> Vec<GlobalShortcutOp>` and `clear_operations(&self)`
//!   - `reserve_system_chord(&self, chord: &str)` and `release_system_chord(&self, chord: &str)`
//!   - `set_unavailable(&self, reason: Option<GlobalShortcutUnavailable>)`
//!   - `fail_next_register(&self)` and `fail_next_unregister(&self)`
//!   - `set_manual_register(&self, manual: bool)` and `take_pending_register(&self) -> Option<PendingGlobalShortcutRegister>`
//!   - `press_chord(&self, chord: &str)`, `repeat_chord(&self, chord: &str)`, `release_chord(&self, chord: &str)`
//!   - `emit_native_event(&self, native_id: u64, event: GlobalShortcutNativeEvent)`

use futures::FutureExt as _;
use gpui::{
    AnyWindowHandle, AppContext as _, Context, IntoElement, Render, TestAppContext,
    VisualTestContext, Window, WindowHandle, WindowOptions, div, px, size,
};
use std::{
    cell::{Cell, RefCell},
    fs,
    rc::Rc,
    thread,
    time::Duration,
};
use tempfile::TempDir;
use yard_paths::Paths;
use yard_shell::{
    CloseDecision, Extension, GlobalShortcutBackend, GlobalShortcutChord, GlobalShortcutError,
    GlobalShortcutNativeEvent, GlobalShortcutOp, GlobalShortcutRegistration, GlobalShortcutRequest,
    GlobalShortcutUnavailable, LastWindowPolicy, Quit, Shell, bind_default_keys,
    global_shortcuts_backend, handle_quit, has_keep_alive, new_shell, reopen,
    set_global_shortcuts_backend, set_last_window_policy, set_reopen_handler, track_session,
};
use yard_test::TestApp;

gpui::actions!(quick_capture, [LocalPing]);

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct QuickCaptureSettings {
    global_shortcut: Option<String>,
}

impl yard_settings::Settings for QuickCaptureSettings {
    const KEY: &'static str = "quick_capture";
}

struct ExtensionShortcutState {
    _registrations: Vec<GlobalShortcutRegistration>,
}

struct CardWithShortcut {
    _registration: Option<GlobalShortcutRegistration>,
}

impl Render for CardWithShortcut {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

struct SharedGlobalShortcutRequest(Rc<RefCell<Option<GlobalShortcutRequest>>>);

impl Future for SharedGlobalShortcutRequest {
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
struct LiveShortcutHits(Rc<Cell<usize>>);

impl gpui::Global for LiveShortcutHits {}

#[derive(Default)]
struct LiveShortcutSlot {
    pending_request: Option<Rc<RefCell<Option<GlobalShortcutRequest>>>>,
    pending_task: Option<gpui::Task<()>>,
    active: Option<GlobalShortcutRegistration>,
}

fn init_quick_capture(cx: &mut gpui::App, ext: &Extension) {
    ext.register_settings::<QuickCaptureSettings>(cx);
    let hits = cx
        .try_global::<LiveShortcutHits>()
        .map(|hits| hits.0.clone())
        .unwrap_or_default();
    let ext_for_apply = ext.clone();
    let slot: Rc<RefCell<LiveShortcutSlot>> = Rc::default();
    let refresh = move |cx: &mut gpui::App| {
        // Cancel any in-flight request synchronously and retire any confirmed registration
        // before applying the new setting value.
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

        let Some(configured) = yard_settings::get::<QuickCaptureSettings>(cx)
            .global_shortcut
            .clone()
        else {
            return;
        };

        let hits_cb = hits.clone();
        let request = Rc::new(RefCell::new(Some(ext_for_apply.register_global_shortcut(
            cx,
            "main",
            &configured,
            move |_| {
                hits_cb.set(hits_cb.get() + 1);
            },
        ))));
        let shared = SharedGlobalShortcutRequest(request.clone());
        let slot_for_task = slot.clone();
        let request_for_check = request.clone();
        let task = cx.foreground_executor().spawn(async move {
            if let Some(result) = shared.await {
                let mut state = slot_for_task.borrow_mut();
                if state
                    .pending_request
                    .as_ref()
                    .is_some_and(|current| Rc::ptr_eq(current, &request_for_check))
                {
                    state.pending_request = None;
                    state.pending_task = None;
                    if let Ok(reg) = result {
                        state.active = Some(reg);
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

fn resolve<F: Future>(future: F, cx: &mut TestAppContext) -> F::Output {
    let mut future = std::pin::pin!(future);
    cx.run_until_parked();
    future
        .as_mut()
        .now_or_never()
        .expect("global-shortcut future should resolve once parked")
}

fn chord(raw: &str) -> GlobalShortcutChord {
    GlobalShortcutChord::parse(raw).expect("valid test chord")
}

fn setup_memory(cx: &mut TestAppContext, ext_name: &str) -> (GlobalShortcutBackend, Extension) {
    let backend = GlobalShortcutBackend::memory();
    let ext = cx.update(|cx| {
        set_global_shortcuts_backend(cx, backend.clone());
        Extension::new(cx, ext_name).unwrap()
    });
    (backend, ext)
}

fn open_shell_window(cx: &mut TestAppContext) -> WindowHandle<Shell> {
    let window = {
        let __yard_open = cx.update(|cx| cx.open_window(WindowOptions::default(), new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        cx.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        cx.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    cx.simulate_window_resize(window.into(), size(px(640.), px(480.)));
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.activate_window();
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    cx.run_until_parked();
    window
}

#[gpui::test]
fn starts_with_zero_default_registrations_and_confirms_async_register_drop_and_close(
    cx: &mut TestAppContext,
) {
    let (backend, ext) = setup_memory(cx, "quick_capture");

    // YARD registers nothing by itself.
    assert!(backend.active_chords().is_empty());
    assert!(backend.operations().is_empty());

    // Registration waits for native confirmation before publishing success.
    backend.set_manual_register(true);
    let hits = Rc::new(Cell::new(0usize));
    let hits_in_cb = hits.clone();
    let mut reg_task = cx.update(|cx| {
        ext.register_global_shortcut(cx, "capture", "ctrl-alt-shift-f9", move |_| {
            hits_in_cb.set(hits_in_cb.get() + 1);
        })
    });
    cx.run_until_parked();
    assert!(
        (&mut reg_task).now_or_never().is_none(),
        "register_global_shortcut must wait for backend confirmation"
    );

    let pending = backend
        .take_pending_register()
        .expect("pending native registration");
    assert_eq!(pending.chord(), &chord("ctrl-alt-shift-f9"));
    let first_native_id = pending.confirm();

    let registration = resolve(reg_task, cx).expect("confirmed registration must succeed");
    assert_eq!(backend.active_chords(), vec![chord("ctrl-alt-shift-f9")]);
    assert_eq!(
        backend.native_id_for(&chord("ctrl-alt-shift-f9")),
        Some(first_native_id)
    );

    // Dropping the registration releases the shortcut on the backend once.
    drop(registration);
    cx.run_until_parked();
    assert!(backend.active_chords().is_empty());
    assert_eq!(
        backend.operations(),
        vec![
            GlobalShortcutOp::Register {
                native_id: first_native_id,
                chord: chord("ctrl-alt-shift-f9"),
            },
            GlobalShortcutOp::Unregister {
                native_id: first_native_id,
                chord: chord("ctrl-alt-shift-f9"),
            },
        ]
    );

    // Explicit async close() also releases once and reports Ok(()).
    backend.set_manual_register(false);
    backend.clear_operations();
    let second = resolve(
        cx.update(|cx| ext.register_global_shortcut(cx, "capture", "ctrl-alt-shift-f9", |_| {})),
        cx,
    )
    .expect("re-registering released id and chord must succeed");
    let second_native_id = backend
        .native_id_for(&chord("ctrl-alt-shift-f9"))
        .expect("active native id");
    assert_ne!(
        second_native_id, first_native_id,
        "native registration IDs must advance instead of reusing stale IDs"
    );

    assert_eq!(resolve(second.close(), cx), Ok(()));
    assert!(backend.active_chords().is_empty());
    assert_eq!(
        backend.operations(),
        vec![
            GlobalShortcutOp::Register {
                native_id: second_native_id,
                chord: chord("ctrl-alt-shift-f9"),
            },
            GlobalShortcutOp::Unregister {
                native_id: second_native_id,
                chord: chord("ctrl-alt-shift-f9"),
            },
        ]
    );
}

#[gpui::test]
fn close_reports_native_release_failure_and_keeps_callback_retired(cx: &mut TestAppContext) {
    let (backend, ext) = setup_memory(cx, "quick_capture");
    let count = Rc::new(Cell::new(0usize));
    let count_in_cb = count.clone();

    let registration = resolve(
        cx.update(|cx| {
            ext.register_global_shortcut(cx, "capture", "ctrl-alt-f9", move |_| {
                count_in_cb.set(count_in_cb.get() + 1);
            })
        }),
        cx,
    )
    .unwrap();
    let native_id = backend.native_id_for(&chord("ctrl-alt-f9")).unwrap();

    backend.press_chord("ctrl-alt-f9");
    cx.run_until_parked();
    assert_eq!(count.get(), 1);

    // A press queued right before close() begins must also be retired rather than delivered.
    backend.press_chord("ctrl-alt-f9");
    backend.fail_next_unregister();
    assert_eq!(
        resolve(registration.close(), cx),
        Err(GlobalShortcutError::Failed),
        "close() must surface a native release failure"
    );

    // Even if the OS failed to ungrab and still emits events for that native id,
    // YARD retired the registration's callback when close() started.
    backend.press_chord("ctrl-alt-f9");
    backend.emit_native_event(native_id, GlobalShortcutNativeEvent::Press);
    cx.run_until_parked();
    assert_eq!(
        count.get(),
        1,
        "retired callback must never run after close(), even when native unregister failed"
    );
}

#[gpui::test]
fn invalid_chords_and_key_boundaries_through_handle_return_invalid_chord_without_hitting_backend(
    cx: &mut TestAppContext,
) {
    let (backend, ext) = setup_memory(cx, "quick_capture");

    // Inclusive valid boundaries: a, z, 0, 9, F1, F11, and all 4 allowed modifiers together.
    let valid_boundaries = [
        ("letter-a", "ctrl-a"),
        ("letter-z", "alt-z"),
        ("digit-0", "cmd-0"),
        ("digit-9", "win-9"),
        ("fn-low", "super-f1"),
        ("fn-high", "ctrl-alt-shift-f11"),
        ("all-four-modifiers", "ctrl-alt-cmd-shift-f10"),
    ];
    let mut held = Vec::new();
    for (id, raw_chord) in valid_boundaries {
        let reg = resolve(
            cx.update(|cx| ext.register_global_shortcut(cx, id, raw_chord, |_| {})),
            cx,
        )
        .unwrap_or_else(|err| panic!("boundary chord {raw_chord:?} must register: {err:?}"));
        held.push(reg);
    }
    assert_eq!(backend.active_chords().len(), valid_boundaries.len());
    drop(held);
    cx.run_until_parked();
    assert!(backend.active_chords().is_empty());

    // Invalid chords across all disallowed categories fail before reaching the backend.
    backend.clear_operations();
    let invalid_cases = [
        "",
        "   ",
        "f9",
        "shift-f9",
        "shift-a",
        "ctrl",
        "ctrl-alt-shift",
        "ctrl-a ctrl-b",
        "ctrl-ctrl-a",
        "cmd-win-a",
        "fn-f9",
        "ctrl-fn-f9",
        "ctrl-f0",
        "ctrl-f12",
        "ctrl-f24",
        "ctrl-/",
        "ctrl--",
        "ctrl-space",
        "ctrl-escape",
        "ctrl-mediaplaypause",
        "ctrl-audiovolumeup",
    ];
    for (idx, bad) in invalid_cases.iter().enumerate() {
        let id = format!("bad-{idx}");
        let err = resolve(
            cx.update(|cx| ext.register_global_shortcut(cx, &id, bad, |_| {})),
            cx,
        )
        .expect_err("invalid chord must be refused");
        assert_eq!(
            err,
            GlobalShortcutError::InvalidChord,
            "expected InvalidChord for {bad:?}"
        );
    }
    assert!(
        backend.operations().is_empty(),
        "invalid chords must be rejected before calling the native backend"
    );
    assert!(backend.active_chords().is_empty());
}

#[gpui::test]
fn ownership_per_extension_duplicate_ids_in_app_conflicts_and_local_keymap_coexistence(
    cx: &mut TestAppContext,
) {
    cx.update(yard_ui::init);
    let (backend, capture_ext) = setup_memory(cx, "quick_capture");
    let clipboard_ext = cx.update(|cx| Extension::new(cx, "clipboard").unwrap());

    // Local window keybinding on the same chord spelling coexists independently.
    let local_hits = Rc::new(Cell::new(0usize));
    let local_hits_in_handler = local_hits.clone();
    cx.update(|cx| {
        bind_default_keys(cx);
        capture_ext.bind_keys(cx, &[("ctrl-alt-f8", Box::new(LocalPing), "Shell")]);
        capture_ext.on_action::<LocalPing>(cx, move |_, _, _| {
            local_hits_in_handler.set(local_hits_in_handler.get() + 1);
        });
    });
    let window = open_shell_window(cx);

    // Two distinct extensions can use the exact same local shortcut id ("toggle")
    // on distinct chords without colliding.
    let reg_capture = resolve(
        cx.update(|cx| capture_ext.register_global_shortcut(cx, "toggle", "ctrl-alt-f8", |_| {})),
        cx,
    )
    .expect("quick_capture registers toggle on ctrl-alt-f8");

    let reg_clipboard = resolve(
        cx.update(|cx| clipboard_ext.register_global_shortcut(cx, "toggle", "cmd-alt-k", |_| {})),
        cx,
    )
    .expect("clipboard registers its own toggle on cmd-alt-k");

    assert_eq!(backend.active_chords().len(), 2);

    // Local window key dispatch still works independently of global shortcut registration.
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    yard_test::press_key(&mut visual, "ctrl-alt-f8");
    assert_eq!(local_hits.get(), 1);

    backend.clear_operations();

    // Same extension reusing an active id is refused with DuplicateId (even on a free chord).
    assert_eq!(
        resolve(
            cx.update(|cx| {
                capture_ext.register_global_shortcut(cx, "toggle", "ctrl-alt-f10", |_| {})
            }),
            cx,
        )
        .unwrap_err(),
        GlobalShortcutError::DuplicateId
    );

    // Another extension (or the same extension under a new id) claiming an already-active chord
    // in this application—even via a reordered or platform-equivalent spelling—is refused
    // with AlreadyRegistered without touching the backend.
    for equivalent_f8 in ["ctrl-alt-f8", "alt-ctrl-f8", "CTRL-ALT-F8"] {
        assert_eq!(
            resolve(
                cx.update(|cx| {
                    clipboard_ext.register_global_shortcut(cx, "other", equivalent_f8, |_| {})
                }),
                cx,
            )
            .unwrap_err(),
            GlobalShortcutError::AlreadyRegistered,
            "other extension must see AlreadyRegistered for {equivalent_f8:?}"
        );
        assert_eq!(
            resolve(
                cx.update(|cx| {
                    capture_ext.register_global_shortcut(cx, "secondary-id", equivalent_f8, |_| {})
                }),
                cx,
            )
            .unwrap_err(),
            GlobalShortcutError::AlreadyRegistered,
            "same extension under another id must see AlreadyRegistered for {equivalent_f8:?}"
        );
    }

    for equivalent_platform in ["cmd-alt-k", "super-alt-k", "win-alt-k", "alt-super-k"] {
        assert_eq!(
            resolve(
                cx.update(|cx| {
                    capture_ext.register_global_shortcut(
                        cx,
                        "platform-check",
                        equivalent_platform,
                        |_| {},
                    )
                }),
                cx,
            )
            .unwrap_err(),
            GlobalShortcutError::AlreadyRegistered,
            "platform alias {equivalent_platform:?} must collide with cmd-alt-k"
        );
    }

    assert!(
        backend.operations().is_empty(),
        "DuplicateId and AlreadyRegistered refusals must not call the backend"
    );

    // Releasing quick_capture's registration frees both its id and ctrl-alt-f8.
    drop(reg_capture);
    cx.run_until_parked();

    let claimed_by_clipboard = resolve(
        cx.update(|cx| {
            clipboard_ext.register_global_shortcut(cx, "steal-f8", "alt-ctrl-f8", |_| {})
        }),
        cx,
    )
    .expect("released chord can be claimed by another extension");
    let reused_id_by_capture = resolve(
        cx.update(|cx| capture_ext.register_global_shortcut(cx, "toggle", "ctrl-alt-f10", |_| {})),
        cx,
    )
    .expect("released id can be reused by original extension");

    drop((reg_clipboard, claimed_by_clipboard, reused_id_by_capture));
    cx.run_until_parked();
    assert!(backend.active_chords().is_empty());
}

#[gpui::test]
fn system_owned_conflicts_unavailable_modes_missing_backend_and_native_failures(
    cx: &mut TestAppContext,
) {
    let (backend, ext) = setup_memory(cx, "quick_capture");

    // 1. Chord already owned by another application / the system -> Conflict.
    backend.reserve_system_chord("ctrl-alt-shift-f9");
    for spelling in [
        "ctrl-alt-shift-f9",
        "shift-ctrl-alt-f9",
        "CTRL-ALT-SHIFT-F9",
    ] {
        assert_eq!(
            resolve(
                cx.update(|cx| ext.register_global_shortcut(cx, "capture", spelling, |_| {})),
                cx,
            )
            .unwrap_err(),
            GlobalShortcutError::Conflict,
            "system-reserved chord {spelling:?} must return Conflict"
        );
    }
    assert!(backend.active_chords().is_empty());

    // Once the external owner releases the chord, registering the same id and chord succeeds.
    backend.release_system_chord("ctrl-alt-shift-f9");
    let reg = resolve(
        cx.update(|cx| ext.register_global_shortcut(cx, "capture", "ctrl-alt-shift-f9", |_| {})),
        cx,
    )
    .expect("retry after external conflict clears must succeed");
    drop(reg);
    cx.run_until_parked();

    // 2. Unavailable desktop/session reasons (Wayland, UnknownSession, NoService, UnsupportedPlatform).
    let hits = Rc::new(Cell::new(0usize));
    for reason in [
        GlobalShortcutUnavailable::Wayland,
        GlobalShortcutUnavailable::UnknownSession,
        GlobalShortcutUnavailable::NoService,
        GlobalShortcutUnavailable::UnsupportedPlatform,
    ] {
        backend.set_unavailable(Some(reason));
        let hits_in_cb = hits.clone();
        assert_eq!(
            resolve(
                cx.update(|cx| {
                    ext.register_global_shortcut(cx, "capture", "ctrl-alt-f8", move |_| {
                        hits_in_cb.set(hits_in_cb.get() + 1);
                    })
                }),
                cx,
            )
            .unwrap_err(),
            GlobalShortcutError::Unavailable(reason)
        );
        backend.press_chord("ctrl-alt-f8");
        cx.run_until_parked();
        assert_eq!(hits.get(), 0, "unavailable session must deliver no presses");
    }
    backend.set_unavailable(None);

    // 3. One-shot native registration failure leaves neither id nor chord stuck.
    backend.fail_next_register();
    assert_eq!(
        resolve(
            cx.update(|cx| ext.register_global_shortcut(cx, "capture", "ctrl-alt-f8", |_| {})),
            cx,
        )
        .unwrap_err(),
        GlobalShortcutError::Failed
    );
    assert!(backend.active_chords().is_empty());

    let recovered = resolve(
        cx.update(|cx| ext.register_global_shortcut(cx, "capture", "ctrl-alt-f8", |_| {})),
        cx,
    )
    .expect("retry after transient native failure must succeed");
    drop(recovered);
    cx.run_until_parked();

    // 4. Unconfigured App without a backend returns Unavailable(NoBackend) without touching host.
    let unconfigured = cx.new_app();
    let bare_ext = unconfigured.update(|cx| Extension::new(cx, "bare").unwrap());
    let task = unconfigured
        .update(|cx| bare_ext.register_global_shortcut(cx, "id", "ctrl-alt-f9", |_| {}));
    unconfigured.run_until_parked();
    assert_eq!(
        task.now_or_never()
            .expect("no-backend task resolves")
            .unwrap_err(),
        GlobalShortcutError::Unavailable(GlobalShortcutUnavailable::NoBackend)
    );
}

#[gpui::test]
fn extension_state_teardown_and_settings_reregister_release_old_first_and_leave_none_on_refusal(
    cx: &mut TestAppContext,
) {
    let dir = TempDir::new().unwrap();
    let paths = Paths::under(dir.path());
    fs::create_dir_all(paths.settings_file().parent().unwrap()).unwrap();
    fs::write(paths.settings_file(), "{}\n").unwrap();

    let backend = GlobalShortcutBackend::memory();
    let (capture_ext, clipboard_ext) = cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, paths.settings_file());
        set_global_shortcuts_backend(cx, backend.clone());
        let capture = Extension::new(cx, "quick_capture").unwrap();
        capture.register_settings::<QuickCaptureSettings>(cx);
        let clipboard = Extension::new(cx, "clipboard").unwrap();
        (capture, clipboard)
    });

    // 1. Extension state teardown: dropping quick_capture's state entity unregisters all of its
    //    shortcuts while leaving clipboard's shortcuts active and responsive.
    let reg_a1 = resolve(
        cx.update(|cx| capture_ext.register_global_shortcut(cx, "one", "ctrl-alt-f1", |_| {})),
        cx,
    )
    .unwrap();
    let reg_a2 = resolve(
        cx.update(|cx| capture_ext.register_global_shortcut(cx, "two", "ctrl-alt-f2", |_| {})),
        cx,
    )
    .unwrap();

    let clip_hits = Rc::new(Cell::new(0usize));
    let clip_hits_cb = clip_hits.clone();
    let reg_b = resolve(
        cx.update(|cx| {
            clipboard_ext.register_global_shortcut(cx, "history", "ctrl-alt-f3", move |_| {
                clip_hits_cb.set(clip_hits_cb.get() + 1);
            })
        }),
        cx,
    )
    .unwrap();

    let capture_state = cx.new(|_| ExtensionShortcutState {
        _registrations: vec![reg_a1, reg_a2],
    });
    let clipboard_state = cx.new(|_| ExtensionShortcutState {
        _registrations: vec![reg_b],
    });
    assert_eq!(backend.active_chords().len(), 3);

    cx.update(|_| drop(capture_state));
    cx.run_until_parked();
    assert_eq!(
        backend.active_chords(),
        vec![chord("ctrl-alt-f3")],
        "tearing down quick_capture's state must release only quick_capture's shortcuts"
    );

    backend.press_chord("ctrl-alt-f3");
    cx.run_until_parked();
    assert_eq!(clip_hits.get(), 1);
    cx.update(|_| drop(clipboard_state));
    cx.run_until_parked();
    assert!(backend.active_chords().is_empty());

    // 2. Contract settings lifecycle: old registration is released first, and a refused change
    //    leaves none active.
    let active_slot: Rc<RefCell<Option<GlobalShortcutRegistration>>> = Rc::default();
    let last_error: Rc<Cell<Option<GlobalShortcutError>>> = Rc::default();
    let setting_presses = Rc::new(Cell::new(0usize));

    let apply_setting = {
        let capture_ext = capture_ext.clone();
        let active_slot = active_slot.clone();
        let last_error = last_error.clone();
        let setting_presses = setting_presses.clone();
        move |cx: &mut TestAppContext, value: serde_json::Value| {
            let task = cx.update(|cx| {
                let task =
                    yard_settings::write::<QuickCaptureSettings>(cx, "global_shortcut", value);
                // Release old registration first.
                let previous = active_slot.borrow_mut().take();
                drop(previous);
                task
            });
            assert_eq!(resolve(task, cx), yard_settings::WriteOutcome::Written);

            let configured = cx.read(|cx| {
                yard_settings::get::<QuickCaptureSettings>(cx)
                    .global_shortcut
                    .clone()
            });
            if let Some(raw_chord) = configured {
                let presses = setting_presses.clone();
                let task = cx.update(|cx| {
                    capture_ext.register_global_shortcut(cx, "main", &raw_chord, move |_| {
                        presses.set(presses.get() + 1);
                    })
                });
                match resolve(task, cx) {
                    Ok(reg) => {
                        *active_slot.borrow_mut() = Some(reg);
                        last_error.set(None);
                    }
                    Err(err) => {
                        last_error.set(Some(err));
                    }
                }
            } else {
                last_error.set(None);
            }
        }
    };

    // Enable -> ctrl-alt-shift-f8.
    apply_setting(cx, serde_json::json!("ctrl-alt-shift-f8"));
    assert_eq!(last_error.get(), None);
    assert_eq!(backend.active_chords(), vec![chord("ctrl-alt-shift-f8")]);
    backend.press_chord("ctrl-alt-shift-f8");
    cx.run_until_parked();
    assert_eq!(setting_presses.get(), 1);

    // Change -> ctrl-alt-shift-f9: old chord (f8) is released before new chord (f9) registers.
    backend.clear_operations();
    apply_setting(cx, serde_json::json!("ctrl-alt-shift-f9"));
    assert_eq!(last_error.get(), None);
    assert_eq!(backend.active_chords(), vec![chord("ctrl-alt-shift-f9")]);
    let ops = backend.operations();
    assert!(
        matches!(
            ops.as_slice(),
            [
                GlobalShortcutOp::Unregister { chord: old, .. },
                GlobalShortcutOp::Register { chord: new, .. },
            ] if *old == chord("ctrl-alt-shift-f8") && *new == chord("ctrl-alt-shift-f9")
        ),
        "old shortcut must unregister before new shortcut registers: {ops:?}"
    );

    // Refused change (system conflict) leaves NO active shortcut behind.
    backend.reserve_system_chord("ctrl-alt-shift-f10");
    apply_setting(cx, serde_json::json!("ctrl-alt-shift-f10"));
    assert_eq!(last_error.get(), Some(GlobalShortcutError::Conflict));
    assert!(
        backend.active_chords().is_empty(),
        "a refused shortcut change must leave none active"
    );

    // Refused change (bad chord) also releases the old shortcut first and leaves NONE active.
    apply_setting(cx, serde_json::json!("ctrl-alt-shift-f8"));
    assert_eq!(backend.active_chords(), vec![chord("ctrl-alt-shift-f8")]);
    apply_setting(cx, serde_json::json!("shift-f9"));
    assert_eq!(last_error.get(), Some(GlobalShortcutError::InvalidChord));
    assert!(
        backend.active_chords().is_empty(),
        "a refused bad-chord change must leave none active"
    );

    // Re-enable valid chord, then disable via null -> leaves none active.
    apply_setting(cx, serde_json::json!("ctrl-alt-shift-f8"));
    assert_eq!(backend.active_chords(), vec![chord("ctrl-alt-shift-f8")]);
    apply_setting(cx, serde_json::Value::Null);
    assert_eq!(last_error.get(), None);
    assert!(backend.active_chords().is_empty());

    // 3. Disabled extension at TestApp startup never initializes or registers its configured
    //    global shortcut, whereas an enabled extension observing its settings section reacts to
    //    live file edits, bad chords, conflicts, key removal, and malformed JSON reloads.
    let mut disabled_cx = cx.new_app();
    let disabled_backend = GlobalShortcutBackend::memory();
    disabled_cx.update(|cx| set_global_shortcuts_backend(cx, disabled_backend.clone()));

    let _disabled_app = TestApp::builder()
        .settings(serde_json::json!({
            "extensions": { "quick_capture": false },
            "quick_capture": { "global_shortcut": "ctrl-alt-shift-f9" }
        }))
        .extension("quick_capture", init_quick_capture)
        .boot(&mut disabled_cx);
    disabled_cx.run_until_parked();
    assert!(
        disabled_backend.active_chords().is_empty(),
        "a disabled extension must not register any global shortcut"
    );
    assert!(disabled_backend.operations().is_empty());

    let mut live_cx = cx.new_app();
    let live_backend = GlobalShortcutBackend::memory();
    live_cx.update(|cx| set_global_shortcuts_backend(cx, live_backend.clone()));
    let live_app = TestApp::builder()
        .settings(serde_json::json!({
            "quick_capture": { "global_shortcut": "ctrl-alt-shift-f8" }
        }))
        .extension("quick_capture", init_quick_capture)
        .boot(&mut live_cx);
    live_cx.run_until_parked();
    let live_backend = live_cx.read(|cx| global_shortcuts_backend(cx).unwrap().clone());
    assert_eq!(
        live_backend.active_chords(),
        vec![chord("ctrl-alt-shift-f8")]
    );

    // Live settings file change -> releases f8 first, then activates f9.
    live_app.write_settings(
        &mut live_cx,
        serde_json::json!({
            "quick_capture": { "global_shortcut": "ctrl-alt-shift-f9" }
        }),
    );
    assert_eq!(
        live_backend.active_chords(),
        vec![chord("ctrl-alt-shift-f9")]
    );

    // Live settings change to a bad chord -> releases f9 and leaves none active.
    live_app.write_settings(
        &mut live_cx,
        serde_json::json!({
            "quick_capture": { "global_shortcut": "shift-f9" }
        }),
    );
    assert!(live_backend.active_chords().is_empty());

    // Re-enable f8, then live settings change to a system-conflicting chord -> leaves none active.
    live_app.write_settings(
        &mut live_cx,
        serde_json::json!({
            "quick_capture": { "global_shortcut": "ctrl-alt-shift-f8" }
        }),
    );
    assert_eq!(
        live_backend.active_chords(),
        vec![chord("ctrl-alt-shift-f8")]
    );
    live_backend.reserve_system_chord("ctrl-alt-shift-f10");
    live_app.write_settings(
        &mut live_cx,
        serde_json::json!({
            "quick_capture": { "global_shortcut": "ctrl-alt-shift-f10" }
        }),
    );
    assert!(live_backend.active_chords().is_empty());
    live_backend.release_system_chord("ctrl-alt-shift-f10");

    // Re-enable f8, then verify malformed settings.json reload retains the last valid section.
    live_app.write_settings(
        &mut live_cx,
        serde_json::json!({
            "quick_capture": { "global_shortcut": "ctrl-alt-shift-f8" }
        }),
    );
    assert_eq!(
        live_backend.active_chords(),
        vec![chord("ctrl-alt-shift-f8")]
    );
    fs::write(live_app.paths().settings_file(), "{ broken json \n").unwrap();
    live_cx.executor().advance_clock(Duration::from_secs(1));
    live_cx.run_until_parked();
    assert_eq!(
        live_backend.active_chords(),
        vec![chord("ctrl-alt-shift-f8")]
    );

    // Key/section removal (`{}`) unregisters the active shortcut cleanly.
    live_app.write_settings(&mut live_cx, serde_json::json!({}));
    assert!(
        live_backend.active_chords().is_empty(),
        "removing the extension's shortcut setting must release its registration"
    );
}

#[gpui::test]
fn multiple_simultaneous_registrations_native_id_bounds_and_backend_capacity_failure(
    cx: &mut TestAppContext,
) {
    // Win32 application hotkey IDs must remain within 0x0000..=0xBFFF.
    const WIN32_APP_HOTKEY_ID_MAX: u64 = 0xBFFF;

    let (backend, capture_ext) = setup_memory(cx, "quick_capture");
    let clipboard_ext = cx.update(|cx| Extension::new(cx, "clipboard").unwrap());

    let mut specs: Vec<(String, String)> = Vec::new();
    for n in 1..=11 {
        specs.push((format!("fn-{n}"), format!("ctrl-alt-f{n}")));
    }
    for d in '0'..='9' {
        specs.push((format!("digit-{d}"), format!("ctrl-shift-{d}")));
    }
    for ch in ['a', 'b', 'c', 'd'] {
        specs.push((format!("letter-{ch}"), format!("alt-cmd-{ch}")));
    }
    assert_eq!(specs.len(), 25);

    let fired: Rc<RefCell<Vec<String>>> = Rc::default();
    let mut held = Vec::with_capacity(specs.len());
    for (id, raw_chord) in &specs {
        let fired_cb = fired.clone();
        let tag = id.clone();
        let reg = resolve(
            cx.update(|cx| {
                capture_ext.register_global_shortcut(cx, id, raw_chord, move |_| {
                    fired_cb.borrow_mut().push(tag.clone());
                })
            }),
            cx,
        )
        .unwrap_or_else(|err| panic!("batch registration {id} ({raw_chord}) failed: {err:?}"));
        held.push(reg);
    }

    let peer_reg = resolve(
        cx.update(|cx| clipboard_ext.register_global_shortcut(cx, "peer-z", "ctrl-alt-z", |_| {})),
        cx,
    )
    .expect("peer extension registers alongside 25 active shortcuts");

    assert_eq!(backend.active_chords().len(), 26);

    let mut seen_native_ids = std::collections::HashSet::new();
    for (_, raw_chord) in &specs {
        let parsed = chord(raw_chord);
        let native_id = backend
            .native_id_for(&parsed)
            .expect("each active chord must have a native registration id");
        assert!(
            native_id <= WIN32_APP_HOTKEY_ID_MAX,
            "native_id {native_id:#x} must stay within Win32 application bounds 0x0000..=0xBFFF"
        );
        assert!(
            seen_native_ids.insert(native_id),
            "every active registration must hold a distinct native_id"
        );
    }
    let peer_id = backend.native_id_for(&chord("ctrl-alt-z")).unwrap();
    assert!(peer_id <= WIN32_APP_HOTKEY_ID_MAX);
    assert!(seen_native_ids.insert(peer_id));

    // When the OS/backend refuses an additional registration due to native slot exhaustion,
    // Failed is returned without disturbing any of the 26 active shortcuts or leaking the slot.
    backend.fail_next_register();
    assert_eq!(
        resolve(
            cx.update(|cx| {
                capture_ext.register_global_shortcut(cx, "exhausted", "ctrl-alt-y", |_| {})
            }),
            cx,
        )
        .unwrap_err(),
        GlobalShortcutError::Failed
    );
    assert_eq!(backend.active_chords().len(), 26);

    // Every registered shortcut still delivers to its own callback.
    backend.press_chord("ctrl-alt-f1");
    backend.press_chord("ctrl-shift-9");
    backend.press_chord("alt-cmd-d");
    cx.run_until_parked();
    assert_eq!(
        fired.borrow().as_slice(),
        &[
            "fn-1".to_owned(),
            "digit-9".to_owned(),
            "letter-d".to_owned()
        ]
    );

    // Cycling release and re-register advances native IDs cleanly within bounds.
    drop(peer_reg);
    cx.run_until_parked();
    for _ in 0..8 {
        let cycled = resolve(
            cx.update(|cx| {
                clipboard_ext.register_global_shortcut(cx, "peer-z", "ctrl-alt-z", |_| {})
            }),
            cx,
        )
        .unwrap();
        let next_id = backend.native_id_for(&chord("ctrl-alt-z")).unwrap();
        assert!(next_id <= WIN32_APP_HOTKEY_ID_MAX);
        assert!(
            seen_native_ids.insert(next_id),
            "cycled registration must not reuse retired native_id {next_id}"
        );
        drop(cycled);
        cx.run_until_parked();
    }

    drop(held);
    cx.run_until_parked();
    assert!(backend.active_chords().is_empty());
}

#[gpui::test]
fn window_independence_keep_alive_residency_reopen_and_view_owned_card_close(
    cx: &mut TestAppContext,
) {
    // 1. Zero windows open: registration works, never requests keep-alive or opens a window on its
    //    own, and callback can invoke yard_shell::reopen(cx).
    cx.update(yard_ui::init);
    let (backend, ext) = setup_memory(cx, "quick_capture");
    assert!(cx.windows().is_empty());

    let reopened = Rc::new(Cell::new(0usize));
    let reopened_in_handler = reopened.clone();
    cx.update(|cx| {
        set_reopen_handler(cx, move |cx| {
            reopened_in_handler.set(reopened_in_handler.get() + 1);
            let task = cx.open_window(WindowOptions::default(), new_shell);
            cx.spawn(async move |_| {
                task.await.unwrap();
            })
            .detach();
        });
    });

    let windowless_hits = Rc::new(Cell::new(0usize));
    let windowless_hits_cb = windowless_hits.clone();
    let app_owned_reg = resolve(
        cx.update(|cx| {
            ext.register_global_shortcut(cx, "capture", "ctrl-alt-f8", move |cx| {
                windowless_hits_cb.set(windowless_hits_cb.get() + 1);
                if windowless_hits_cb.get() == 2 {
                    reopen(cx);
                }
            })
        }),
        cx,
    )
    .unwrap();

    assert!(
        !cx.read(has_keep_alive),
        "registering a global shortcut must not implicitly set keep-alive"
    );
    assert!(
        cx.windows().is_empty(),
        "registering a global shortcut must not open a window"
    );

    // First press with zero windows runs callback without opening any window.
    backend.press_chord("ctrl-alt-f8");
    cx.run_until_parked();
    assert_eq!(windowless_hits.get(), 1);
    assert!(cx.windows().is_empty());

    // Second press calls yard_shell::reopen(cx) inside callback, opening one window.
    backend.press_chord("ctrl-alt-f8");
    cx.run_until_parked();
    assert_eq!(windowless_hits.get(), 2);
    assert_eq!(reopened.get(), 1);
    assert_eq!(cx.windows().len(), 1);

    // Open a second window, then close the first: app-owned registration remains active.
    let second_window = open_shell_window(cx);
    assert_eq!(cx.windows().len(), 2);
    let first_handle = cx.windows()[0];
    first_handle
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), 1);
    assert_eq!(backend.active_chords(), vec![chord("ctrl-alt-f8")]);

    backend.press_chord("ctrl-alt-f8");
    cx.run_until_parked();
    assert_eq!(windowless_hits.get(), 3);

    // Close the second window directly while app stays resident: app-owned shortcut still works.
    AnyWindowHandle::from(second_window)
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert!(cx.windows().is_empty());
    backend.press_chord("ctrl-alt-f8");
    cx.run_until_parked();
    assert_eq!(windowless_hits.get(), 4);
    drop(app_owned_reg);
    cx.run_until_parked();
    assert!(backend.active_chords().is_empty());

    // 2. Through TestApp with LastWindowPolicy::Quit + set_keep_alive(true): closing the last
    //    window keeps the app alive without quitting, keeps the shortcut active, and reopen works.
    let mut sub_cx = cx.new_app();
    let app = TestApp::builder().boot(&mut sub_cx);
    let sub_backend = sub_cx.update(|cx| {
        if global_shortcuts_backend(cx).is_none() {
            set_global_shortcuts_backend(cx, GlobalShortcutBackend::memory());
        }
        set_last_window_policy(cx, LastWindowPolicy::Quit);
        global_shortcuts_backend(cx).unwrap().clone()
    });
    let resident_ext = sub_cx.update(|cx| {
        let ext = Extension::new(cx, "resident").unwrap();
        ext.set_keep_alive(true, cx);
        ext
    });

    let resident_hits = Rc::new(Cell::new(0usize));
    let resident_hits_cb = resident_hits.clone();
    let _resident_reg = resolve(
        sub_cx.update(|cx| {
            resident_ext.register_global_shortcut(cx, "summon", "ctrl-alt-shift-f9", move |cx| {
                resident_hits_cb.set(resident_hits_cb.get() + 1);
                reopen(cx);
            })
        }),
        &mut sub_cx,
    )
    .unwrap();

    // Simulate user closing the last TestApp window while keep_alive is true.
    let mut visual = VisualTestContext::from_window(app.window().into(), &sub_cx);
    assert!(!visual.simulate_close());
    sub_cx.run_until_parked();
    assert!(
        sub_cx.windows().is_empty(),
        "last window should close cleanly while keep-alive prevents quit"
    );
    assert_eq!(
        sub_backend.active_chords(),
        vec![chord("ctrl-alt-shift-f9")],
        "keep-alive residency must preserve global shortcut after last window closes"
    );

    // Pressing the global shortcut while windowless reopens the window via yard_shell::reopen.
    sub_backend.press_chord("ctrl-alt-shift-f9");
    sub_cx.run_until_parked();
    assert_eq!(resident_hits.get(), 1);
    assert_eq!(
        sub_cx.windows().len(),
        1,
        "callback invoking yard_shell::reopen must reopen a window"
    );

    // 3. View-owned registration (e.g. a tour card holding the token): closing the card's window
    //    drops the view and immediately unregisters that card's shortcut.
    let mut card_cx = cx.new_app();
    let (card_backend, card_ext) = setup_memory(&mut card_cx, "tour_card");
    let card_reg = resolve(
        card_cx.update(|cx| card_ext.register_global_shortcut(cx, "card", "ctrl-alt-f10", |_| {})),
        &mut card_cx,
    )
    .unwrap();
    let shared_slot = Rc::new(RefCell::new(Some(card_reg)));
    let slot_for_view = shared_slot.clone();
    card_cx.update(|cx| {
        yard_ui::init(cx);
        card_ext.register(cx, "tour_card.card", &[], move |_, _, _, cx| {
            let registration = slot_for_view.borrow_mut().take();
            cx.new(|_| CardWithShortcut {
                _registration: registration,
            })
            .into()
        });
        card_ext.place_root(cx, "card", "tour_card.card");
    });
    let card_window = open_shell_window(&mut card_cx);
    assert!(
        shared_slot.borrow().is_none(),
        "card view must take ownership of the registration token"
    );
    assert_eq!(card_backend.active_chords(), vec![chord("ctrl-alt-f10")]);

    AnyWindowHandle::from(card_window)
        .update(&mut card_cx, |_, window, _| window.remove_window())
        .unwrap();
    card_cx.run_until_parked();
    assert!(
        card_backend.active_chords().is_empty(),
        "closing a window whose view owns the registration token must release it"
    );
}

#[gpui::test]
fn committed_quit_unregisters_all_and_refuses_later_requests_while_cancelled_quit_preserves_them(
    cx: &mut TestAppContext,
) {
    cx.update(yard_ui::init);
    let allow_quit = Rc::new(Cell::new(false));
    let allow_in_guard = allow_quit.clone();
    let (backend, ext_a) = setup_memory(cx, "quick_capture");
    let ext_b = cx.update(|cx| Extension::new(cx, "clipboard").unwrap());

    cx.update(|cx| {
        bind_default_keys(cx);
        handle_quit(cx);
        ext_a.on_close_request(cx, move |_, _, _| {
            if allow_in_guard.get() {
                CloseDecision::Allow
            } else {
                CloseDecision::Cancel
            }
        });
    });

    let window = open_shell_window(cx);
    let hits_a = Rc::new(Cell::new(0usize));
    let hits_a_cb = hits_a.clone();
    let hits_b = Rc::new(Cell::new(0usize));
    let hits_b_cb = hits_b.clone();

    let reg_a = resolve(
        cx.update(|cx| {
            ext_a.register_global_shortcut(cx, "capture", "ctrl-alt-f8", move |_| {
                hits_a_cb.set(hits_a_cb.get() + 1);
            })
        }),
        cx,
    )
    .unwrap();
    let reg_b = resolve(
        cx.update(|cx| {
            ext_b.register_global_shortcut(cx, "history", "ctrl-alt-f9", move |_| {
                hits_b_cb.set(hits_b_cb.get() + 1);
            })
        }),
        cx,
    )
    .unwrap();

    // Cancelled quit keeps both shortcuts active and responsive.
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.dispatch_action(Box::new(Quit), cx)
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(backend.active_chords().len(), 2);

    backend.press_chord("ctrl-alt-f8");
    cx.run_until_parked();
    assert_eq!(hits_a.get(), 1);

    // Queue a press right before committing quit, then commit quit.
    allow_quit.set(true);
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.dispatch_action(Box::new(Quit), cx)
        })
        .unwrap();
    backend.press_chord("ctrl-alt-f9");
    cx.quit();
    cx.run_until_parked();

    assert!(
        backend.active_chords().is_empty(),
        "committed quit must unregister every active global shortcut"
    );
    assert_eq!(
        hits_b.get(),
        0,
        "presses queued at or after committed quit must be dropped"
    );

    // Presses after quit are dropped, and dropping already-released tokens does not double-unregister.
    backend.clear_operations();
    backend.press_chord("ctrl-alt-f8");
    drop((reg_a, reg_b));
    cx.run_until_parked();
    assert_eq!(hits_a.get(), 1);
    assert!(
        backend.operations().is_empty(),
        "dropping tokens after quit already released them must not double-unregister"
    );

    // Every new registration attempt after quit—valid or invalid chord—returns Unavailable(ShuttingDown).
    for post_quit_chord in ["ctrl-alt-f8", "ctrl-alt-f10", "", "shift-f9"] {
        assert_eq!(
            resolve(
                cx.update(|cx| {
                    ext_a.register_global_shortcut(cx, "after-quit", post_quit_chord, |_| {})
                }),
                cx,
            )
            .unwrap_err(),
            GlobalShortcutError::Unavailable(GlobalShortcutUnavailable::ShuttingDown),
            "post-quit request for {post_quit_chord:?} must return Unavailable(ShuttingDown)"
        );
    }
    assert!(backend.operations().is_empty());
}

#[gpui::test]
fn writes_nothing_to_settings_or_session_and_fresh_start_begins_empty(cx: &mut TestAppContext) {
    let dir = TempDir::new().expect("create temp home");
    let paths = Paths::under(dir.path());
    fs::create_dir_all(paths.settings_file().parent().unwrap()).unwrap();
    let initial_settings = "{\n  \"theme\": \"default\"\n}\n";
    fs::write(paths.settings_file(), initial_settings).unwrap();

    let backend = GlobalShortcutBackend::memory();
    let ext = cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, paths.settings_file());
        yard_ui::init(cx);
        set_global_shortcuts_backend(cx, backend.clone());
        track_session(cx, paths.session_file());
        Extension::new(cx, "quick_capture").unwrap()
    });

    let _window = open_shell_window(cx);
    let reg = resolve(
        cx.update(|cx| {
            ext.register_global_shortcut(cx, "capture-slot", "ctrl-alt-shift-f9", |_| {})
        }),
        cx,
    )
    .unwrap();
    backend.press_chord("ctrl-alt-shift-f9");
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();

    assert_eq!(
        fs::read_to_string(paths.settings_file()).unwrap(),
        initial_settings,
        "global-shortcuts service must never write anything to settings.json"
    );

    if paths.session_file().exists() {
        fn assert_no_shortcut_state(value: &serde_json::Value) {
            match value {
                serde_json::Value::Object(fields) => {
                    for (key, value) in fields {
                        let lower = key.to_ascii_lowercase();
                        assert!(
                            !["shortcut", "hotkey", "chord", "capture-slot"]
                                .iter()
                                .any(|&forbidden| lower.contains(forbidden)),
                            "session file must not persist global-shortcut field {key:?}"
                        );
                        assert_no_shortcut_state(value);
                    }
                }
                serde_json::Value::Array(items) => items.iter().for_each(assert_no_shortcut_state),
                serde_json::Value::String(text) => assert!(
                    !matches!(text.as_str(), "ctrl-alt-shift-f9" | "capture-slot"),
                    "session file must not persist global-shortcut value {text:?}"
                ),
                serde_json::Value::Number(_)
                | serde_json::Value::Bool(_)
                | serde_json::Value::Null => {}
            }
        }

        let session: serde_json::Value =
            serde_json::from_slice(&fs::read(paths.session_file()).unwrap())
                .expect("session file must contain valid JSON");
        assert_no_shortcut_state(&session);
    }

    drop(reg);
    cx.quit();
    cx.run_until_parked();

    let fresh = GlobalShortcutBackend::memory();
    assert!(fresh.active_chords().is_empty());
    assert!(fresh.operations().is_empty());
}

#[gpui::test]
fn delivery_reaches_only_owner_on_ui_thread_in_fifo_order_and_ignores_repeats_and_releases(
    cx: &mut TestAppContext,
) {
    let ui_thread = thread::current().id();
    let (backend, ext_a) = setup_memory(cx, "quick_capture");
    let ext_b = cx.update(|cx| Extension::new(cx, "clipboard").unwrap());

    let delivered: Rc<RefCell<Vec<(&'static str, &'static str)>>> = Rc::default();

    let make_cb = |owner: &'static str, slot: &'static str| {
        let delivered = delivered.clone();
        move |_: &mut gpui::App| {
            assert_eq!(
                thread::current().id(),
                ui_thread,
                "global shortcut callback for {owner}:{slot} must run on the UI thread"
            );
            delivered.borrow_mut().push((owner, slot));
        }
    };

    let _reg_a8 = resolve(
        cx.update(|cx| {
            ext_a.register_global_shortcut(cx, "slot-f8", "ctrl-alt-shift-f8", make_cb("A", "f8"))
        }),
        cx,
    )
    .unwrap();
    let _reg_a9 = resolve(
        cx.update(|cx| {
            ext_a.register_global_shortcut(cx, "slot-f9", "ctrl-alt-shift-f9", make_cb("A", "f9"))
        }),
        cx,
    )
    .unwrap();
    let _reg_b10 = resolve(
        cx.update(|cx| {
            ext_b.register_global_shortcut(cx, "slot-f8", "ctrl-alt-shift-f10", make_cb("B", "f10"))
        }),
        cx,
    )
    .unwrap();

    // Native event intake only queues the registration's id; callbacks do not run synchronously
    // inside press_chord before the foreground executor runs.
    backend.press_chord("ctrl-alt-shift-f8");
    assert!(
        delivered.borrow().is_empty(),
        "press_chord must queue onto the foreground loop rather than invoking synchronously"
    );
    backend.press_chord("ctrl-alt-shift-f10");
    backend.press_chord("ctrl-alt-shift-f9");
    backend.press_chord("ctrl-alt-shift-f8");
    // Unregistered chords are ignored.
    backend.press_chord("ctrl-alt-shift-f11");

    cx.run_until_parked();
    assert_eq!(
        delivered.borrow().as_slice(),
        &[("A", "f8"), ("B", "f10"), ("A", "f9"), ("A", "f8")],
        "queued presses across extensions must run in strict FIFO order on their owners only"
    );
    delivered.borrow_mut().clear();

    // Simulating a native press from a separate OS thread still dispatches onto the UI thread.
    cx.executor().allow_parking();
    let bg_backend = backend.clone();
    thread::spawn(move || {
        bg_backend.press_chord("ctrl-alt-shift-f10");
    })
    .join()
    .expect("background press thread finishes");
    cx.executor().forbid_parking();
    assert!(
        delivered.borrow().is_empty(),
        "background native thread must never run the callback directly"
    );
    cx.run_until_parked();
    assert_eq!(delivered.borrow().as_slice(), &[("B", "f10")]);
    delivered.borrow_mut().clear();

    // Repeats while holding a key and key-release events do not invoke the callback:
    // press twice and hold once -> exactly 3 callbacks (matching the tour contract).
    backend.press_chord("ctrl-alt-shift-f9");
    backend.release_chord("ctrl-alt-shift-f9");

    backend.press_chord("ctrl-alt-shift-f9");
    backend.release_chord("ctrl-alt-shift-f9");

    backend.press_chord("ctrl-alt-shift-f9");
    backend.repeat_chord("ctrl-alt-shift-f9");
    backend.repeat_chord("ctrl-alt-shift-f9");
    backend.repeat_chord("ctrl-alt-shift-f9");
    backend.release_chord("ctrl-alt-shift-f9");

    cx.run_until_parked();
    assert_eq!(
        delivered.borrow().as_slice(),
        &[("A", "f9"), ("A", "f9"), ("A", "f9")],
        "two presses plus one held press with repeats and releases must fire exactly three times"
    );
}

#[gpui::test]
fn stale_queued_presses_register_drop_register_races_and_pending_cancellations(
    cx: &mut TestAppContext,
) {
    let (backend, ext) = setup_memory(cx, "quick_capture");

    // 1. A press queued before drop(reg) is dropped when reg is released prior to draining.
    let v1_hits = Rc::new(Cell::new(0usize));
    let v1_hits_cb = v1_hits.clone();
    let reg_v1 = resolve(
        cx.update(|cx| {
            ext.register_global_shortcut(cx, "capture", "ctrl-alt-f9", move |_| {
                v1_hits_cb.set(v1_hits_cb.get() + 1);
            })
        }),
        cx,
    )
    .unwrap();
    let native_id_v1 = backend.native_id_for(&chord("ctrl-alt-f9")).unwrap();

    backend.press_chord("ctrl-alt-f9");
    drop(reg_v1);

    // 2. Immediately re-register the exact same id and chord before the stale press drains.
    //    The stale press from reg_v1 must NOT trigger reg_v2!
    let v2_hits = Rc::new(Cell::new(0usize));
    let v2_hits_cb = v2_hits.clone();
    let reg_v2 = resolve(
        cx.update(|cx| {
            ext.register_global_shortcut(cx, "capture", "ctrl-alt-f9", move |_| {
                v2_hits_cb.set(v2_hits_cb.get() + 1);
            })
        }),
        cx,
    )
    .unwrap();
    let native_id_v2 = backend.native_id_for(&chord("ctrl-alt-f9")).unwrap();
    assert_ne!(native_id_v1, native_id_v2);

    // Also emit an explicit late native event carrying reg_v1's old native_id.
    backend.emit_native_event(native_id_v1, GlobalShortcutNativeEvent::Press);
    cx.run_until_parked();
    assert_eq!(v1_hits.get(), 0, "dropped v1 must receive 0 presses");
    assert_eq!(
        v2_hits.get(),
        0,
        "stale press from v1 must never match v2 on the same chord"
    );

    // A fresh press on v2's current native registration delivers to v2.
    backend.press_chord("ctrl-alt-f9");
    cx.run_until_parked();
    assert_eq!(v2_hits.get(), 1);
    drop(reg_v2);
    cx.run_until_parked();

    // 3. Pending registration dropped before native confirm: late grant is released at once,
    //    and a newer registration on the same id and chord stays intact.
    backend.set_manual_register(true);
    let cancelled_task =
        cx.update(|cx| ext.register_global_shortcut(cx, "capture", "ctrl-alt-f9", |_| {}));
    cx.run_until_parked();
    let stale_pending = backend
        .take_pending_register()
        .expect("stale pending registration");

    // While cancelled_task is still in flight, duplicate id and duplicate chord are refused.
    assert_eq!(
        resolve(
            cx.update(|cx| ext.register_global_shortcut(cx, "capture", "ctrl-alt-f10", |_| {})),
            cx,
        )
        .unwrap_err(),
        GlobalShortcutError::DuplicateId
    );
    assert_eq!(
        resolve(
            cx.update(|cx| ext.register_global_shortcut(cx, "other-id", "ctrl-alt-f9", |_| {})),
            cx,
        )
        .unwrap_err(),
        GlobalShortcutError::AlreadyRegistered
    );

    // Drop the pending task, then immediately start a fresh registration for the same id & chord.
    drop(cancelled_task);
    cx.run_until_parked();

    let fresh_hits = Rc::new(Cell::new(0usize));
    let fresh_hits_cb = fresh_hits.clone();
    let fresh_task = cx.update(|cx| {
        ext.register_global_shortcut(cx, "capture", "ctrl-alt-f9", move |_| {
            fresh_hits_cb.set(fresh_hits_cb.get() + 1);
        })
    });
    cx.run_until_parked();

    // Stale native grant arrives late; it must be cleaned up without breaking the fresh request.
    let _stale_id = stale_pending.confirm();
    cx.run_until_parked();

    let fresh_pending = backend
        .take_pending_register()
        .expect("fresh pending registration");
    let _fresh_id = fresh_pending.confirm();
    let fresh_reg = resolve(fresh_task, cx).expect("fresh request after cancelled one succeeds");
    assert_eq!(backend.active_chords(), vec![chord("ctrl-alt-f9")]);

    backend.press_chord("ctrl-alt-f9");
    cx.run_until_parked();
    assert_eq!(fresh_hits.get(), 1);
    drop(fresh_reg);
    cx.run_until_parked();
    assert!(backend.active_chords().is_empty());

    // 4. Both an unconfirmed pending request and a confirmed-but-unawaited request across
    //    committed quit release their native registrations and resolve to Unavailable(ShuttingDown).
    let pending_across_quit =
        cx.update(|cx| ext.register_global_shortcut(cx, "pending-q", "ctrl-alt-f8", |_| {}));
    let ready_before_quit =
        cx.update(|cx| ext.register_global_shortcut(cx, "ready-q", "ctrl-alt-f10", |_| {}));
    cx.run_until_parked();

    let pending_q = backend.take_pending_register().unwrap();
    let ready_q = backend.take_pending_register().unwrap();
    let _ready_id = ready_q.confirm();
    cx.run_until_parked();

    cx.quit();
    cx.run_until_parked();
    assert!(backend.active_chords().is_empty());

    // Late confirm after quit must be cleaned up immediately and never handed to caller.
    let _late_id = pending_q.confirm();
    cx.run_until_parked();
    assert!(backend.active_chords().is_empty());

    assert_eq!(
        resolve(pending_across_quit, cx).unwrap_err(),
        GlobalShortcutError::Unavailable(GlobalShortcutUnavailable::ShuttingDown)
    );
    assert_eq!(
        resolve(ready_before_quit, cx).unwrap_err(),
        GlobalShortcutError::Unavailable(GlobalShortcutUnavailable::ShuttingDown)
    );
}

#[gpui::test]
fn callbacks_can_reentrantly_register_new_shortcuts_drop_self_or_drop_queued_peers(
    cx: &mut TestAppContext,
) {
    let (backend, ext) = setup_memory(cx, "quick_capture");

    let dynamic_slot: Rc<RefCell<Option<TaskHolder>>> = Rc::default();
    struct TaskHolder {
        task: Option<GlobalShortcutRequest>,
        reg: Option<GlobalShortcutRegistration>,
    }
    let dynamic_hits = Rc::new(Cell::new(0usize));

    let oneshot_slot: Rc<RefCell<Option<GlobalShortcutRegistration>>> = Rc::default();
    let oneshot_hits = Rc::new(Cell::new(0usize));

    let peer_slot: Rc<RefCell<Option<GlobalShortcutRegistration>>> = Rc::default();
    let peer_hits = Rc::new(Cell::new(0usize));

    let peer_hits_cb = peer_hits.clone();
    let peer_reg = resolve(
        cx.update(|cx| {
            ext.register_global_shortcut(cx, "peer", "ctrl-alt-f10", move |_| {
                peer_hits_cb.set(peer_hits_cb.get() + 1);
            })
        }),
        cx,
    )
    .unwrap();
    *peer_slot.borrow_mut() = Some(peer_reg);

    // One-shot shortcut drops its own GlobalShortcutRegistration inside its callback.
    let oneshot_slot_cb = oneshot_slot.clone();
    let oneshot_hits_cb = oneshot_hits.clone();
    let oneshot_reg = resolve(
        cx.update(|cx| {
            ext.register_global_shortcut(cx, "oneshot", "ctrl-alt-f9", move |_| {
                oneshot_hits_cb.set(oneshot_hits_cb.get() + 1);
                let self_reg = oneshot_slot_cb.borrow_mut().take();
                drop(self_reg);
            })
        }),
        cx,
    )
    .unwrap();
    *oneshot_slot.borrow_mut() = Some(oneshot_reg);

    // Spawner shortcut drops peer_slot AND starts registering a new shortcut inside its callback.
    let ext_in_cb = ext.clone();
    let peer_slot_cb = peer_slot.clone();
    let dynamic_slot_cb = dynamic_slot.clone();
    let dynamic_hits_cb = dynamic_hits.clone();
    let _spawner_reg = resolve(
        cx.update(|cx| {
            ext.register_global_shortcut(cx, "spawner", "ctrl-alt-f8", move |cx| {
                // Drop peer before its queued press behind ours can run.
                let dropped_peer = peer_slot_cb.borrow_mut().take();
                drop(dropped_peer);

                let dyn_hits = dynamic_hits_cb.clone();
                let task =
                    ext_in_cb.register_global_shortcut(cx, "dynamic", "ctrl-alt-f11", move |_| {
                        dyn_hits.set(dyn_hits.get() + 1);
                    });
                *dynamic_slot_cb.borrow_mut() = Some(TaskHolder {
                    task: Some(task),
                    reg: None,
                });
            })
        }),
        cx,
    )
    .unwrap();

    // Queue presses back-to-back before draining:
    // - spawner (f8) followed by peer (f10): spawner drops peer, so peer must NOT run;
    // - oneshot (f9) twice: first runs and drops itself, second queued press must NOT run.
    backend.press_chord("ctrl-alt-f8");
    backend.press_chord("ctrl-alt-f10");
    backend.press_chord("ctrl-alt-f9");
    backend.press_chord("ctrl-alt-f9");
    cx.run_until_parked();

    assert_eq!(
        peer_hits.get(),
        0,
        "peer dropped by an earlier callback in the same batch must not fire"
    );
    assert_eq!(
        oneshot_hits.get(),
        1,
        "self-dropping callback must run once and drop its second queued press"
    );

    // Finish awaiting the dynamically spawned registration and verify it receives presses.
    let dyn_task = dynamic_slot
        .borrow_mut()
        .as_mut()
        .and_then(|holder| holder.task.take())
        .expect("spawner callback created dynamic registration task");
    let dyn_reg = resolve(dyn_task, cx).expect("reentrant registration succeeds");
    dynamic_slot.borrow_mut().as_mut().unwrap().reg = Some(dyn_reg);

    backend.press_chord("ctrl-alt-f11");
    cx.run_until_parked();
    assert_eq!(dynamic_hits.get(), 1);
}

#[gpui::test]
fn unregister_failure_during_quit_retries_release_and_retires_callback(cx: &mut TestAppContext) {
    let (backend, ext) = setup_memory(cx, "quick_capture");
    let hits = Rc::new(Cell::new(0usize));
    let hits_cb = hits.clone();
    let reg = resolve(
        cx.update(|cx| {
            ext.register_global_shortcut(cx, "capture", "ctrl-alt-f8", move |_| {
                hits_cb.set(hits_cb.get() + 1);
            })
        }),
        cx,
    )
    .unwrap();
    let native_id = backend.native_id_for(&chord("ctrl-alt-f8")).unwrap();

    backend.press_chord("ctrl-alt-f8");
    cx.run_until_parked();
    assert_eq!(hits.get(), 1);

    backend.clear_operations();
    backend.press_chord("ctrl-alt-f8");
    backend.fail_next_unregister();
    cx.quit();
    cx.run_until_parked();

    assert!(
        backend.active_chords().is_empty(),
        "quit retry must release the chord even when the first unregister attempt fails"
    );
    assert_eq!(
        backend.operations(),
        vec![
            GlobalShortcutOp::Unregister {
                native_id,
                chord: chord("ctrl-alt-f8"),
            },
            GlobalShortcutOp::Unregister {
                native_id,
                chord: chord("ctrl-alt-f8"),
            },
        ]
    );

    backend.press_chord("ctrl-alt-f8");
    backend.emit_native_event(native_id, GlobalShortcutNativeEvent::Press);
    cx.run_until_parked();
    assert_eq!(
        hits.get(),
        1,
        "callback must stay retired after quit even when unregister initially failed"
    );

    backend.clear_operations();
    drop(reg);
    cx.run_until_parked();
    assert!(backend.operations().is_empty());
}

#[gpui::test]
fn unregister_failure_on_late_grant_after_request_drop_retries_release_and_retires_callback(
    cx: &mut TestAppContext,
) {
    let (backend, ext) = setup_memory(cx, "quick_capture");
    backend.set_manual_register(true);

    let hits = Rc::new(Cell::new(0usize));
    let hits_cb = hits.clone();
    let request = cx.update(|cx| {
        ext.register_global_shortcut(cx, "capture", "ctrl-alt-f8", move |_| {
            hits_cb.set(hits_cb.get() + 1);
        })
    });
    cx.run_until_parked();
    let pending = backend
        .take_pending_register()
        .expect("pending manual registration");

    drop(request);
    cx.run_until_parked();

    backend.fail_next_unregister();
    let stale_id = pending.confirm();
    cx.run_until_parked();

    assert!(
        backend.active_chords().is_empty(),
        "late grant after dropped request must not stay active when unregister fails once"
    );
    assert_eq!(
        backend.operations(),
        vec![
            GlobalShortcutOp::Register {
                native_id: stale_id,
                chord: chord("ctrl-alt-f8"),
            },
            GlobalShortcutOp::Unregister {
                native_id: stale_id,
                chord: chord("ctrl-alt-f8"),
            },
            GlobalShortcutOp::Unregister {
                native_id: stale_id,
                chord: chord("ctrl-alt-f8"),
            },
        ]
    );

    backend.press_chord("ctrl-alt-f8");
    backend.emit_native_event(stale_id, GlobalShortcutNativeEvent::Press);
    cx.run_until_parked();
    assert_eq!(hits.get(), 0, "dropped request callback must never fire");

    // The released chord and id remain reusable for a fresh registration.
    backend.set_manual_register(false);
    let fresh_hits = Rc::new(Cell::new(0usize));
    let fresh_hits_cb = fresh_hits.clone();
    let fresh = resolve(
        cx.update(|cx| {
            ext.register_global_shortcut(cx, "capture", "ctrl-alt-f8", move |_| {
                fresh_hits_cb.set(fresh_hits_cb.get() + 1);
            })
        }),
        cx,
    )
    .expect("chord should be free after late-grant retry release");
    backend.press_chord("ctrl-alt-f8");
    cx.run_until_parked();
    assert_eq!(fresh_hits.get(), 1);
    assert_eq!(hits.get(), 0);
    drop(fresh);
    cx.run_until_parked();
    assert!(backend.active_chords().is_empty());
}

#[gpui::test]
fn unregister_failure_on_late_grant_after_quit_retries_release_and_retires_callback(
    cx: &mut TestAppContext,
) {
    let (backend, ext) = setup_memory(cx, "quick_capture");
    backend.set_manual_register(true);

    let hits = Rc::new(Cell::new(0usize));
    let hits_cb = hits.clone();
    let request = cx.update(|cx| {
        ext.register_global_shortcut(cx, "capture", "ctrl-alt-f9", move |_| {
            hits_cb.set(hits_cb.get() + 1);
        })
    });
    cx.run_until_parked();
    let pending = backend
        .take_pending_register()
        .expect("pending manual registration");

    cx.quit();
    cx.run_until_parked();

    backend.fail_next_unregister();
    let stale_id = pending.confirm();
    cx.run_until_parked();

    assert!(
        backend.active_chords().is_empty(),
        "late grant after quit must be released by retry even when unregister fails once"
    );
    assert_eq!(
        backend.operations(),
        vec![
            GlobalShortcutOp::Register {
                native_id: stale_id,
                chord: chord("ctrl-alt-f9"),
            },
            GlobalShortcutOp::Unregister {
                native_id: stale_id,
                chord: chord("ctrl-alt-f9"),
            },
            GlobalShortcutOp::Unregister {
                native_id: stale_id,
                chord: chord("ctrl-alt-f9"),
            },
        ]
    );
    assert_eq!(
        resolve(request, cx).unwrap_err(),
        GlobalShortcutError::Unavailable(GlobalShortcutUnavailable::ShuttingDown)
    );

    backend.press_chord("ctrl-alt-f9");
    backend.emit_native_event(stale_id, GlobalShortcutNativeEvent::Press);
    cx.run_until_parked();
    assert_eq!(hits.get(), 0, "post-quit late grant must never fire");
}

#[gpui::test]
fn unregister_failure_on_drop_before_invalid_replacement_and_close_retries_release_and_retires_callback(
    cx: &mut TestAppContext,
) {
    let (backend, ext) = setup_memory(cx, "quick_capture");

    // 1. Armed one-shot unregister failure, drop current registration, then attempt an invalid
    //    replacement: old chord is still released, replacement returns InvalidChord, callback stays retired.
    let drop_hits = Rc::new(Cell::new(0usize));
    let drop_hits_cb = drop_hits.clone();
    let reg = resolve(
        cx.update(|cx| {
            ext.register_global_shortcut(cx, "capture", "ctrl-alt-f8", move |_| {
                drop_hits_cb.set(drop_hits_cb.get() + 1);
            })
        }),
        cx,
    )
    .unwrap();
    let old_id = backend.native_id_for(&chord("ctrl-alt-f8")).unwrap();

    backend.press_chord("ctrl-alt-f8");
    cx.run_until_parked();
    assert_eq!(drop_hits.get(), 1);

    backend.clear_operations();
    backend.press_chord("ctrl-alt-f8");
    backend.fail_next_unregister();
    drop(reg);
    let replacement =
        cx.update(|cx| ext.register_global_shortcut(cx, "capture", "shift-f9", |_| {}));
    assert_eq!(
        resolve(replacement, cx).unwrap_err(),
        GlobalShortcutError::InvalidChord
    );
    assert!(
        backend.active_chords().is_empty(),
        "old chord must be released on retry instead of remaining grabbed after invalid replacement"
    );
    assert_eq!(
        backend.operations(),
        vec![
            GlobalShortcutOp::Unregister {
                native_id: old_id,
                chord: chord("ctrl-alt-f8"),
            },
            GlobalShortcutOp::Unregister {
                native_id: old_id,
                chord: chord("ctrl-alt-f8"),
            },
        ]
    );

    backend.press_chord("ctrl-alt-f8");
    backend.emit_native_event(old_id, GlobalShortcutNativeEvent::Press);
    cx.run_until_parked();
    assert_eq!(
        drop_hits.get(),
        1,
        "callback must never fire after drop even when first unregister failed"
    );

    // 2. close() with one-shot unregister failure armed still reports the first failure,
    //    finishes releasing the chord on retry, and keeps the callback retired.
    let close_hits = Rc::new(Cell::new(0usize));
    let close_hits_cb = close_hits.clone();
    let close_reg = resolve(
        cx.update(|cx| {
            ext.register_global_shortcut(cx, "capture", "ctrl-alt-f10", move |_| {
                close_hits_cb.set(close_hits_cb.get() + 1);
            })
        }),
        cx,
    )
    .unwrap();
    let close_id = backend.native_id_for(&chord("ctrl-alt-f10")).unwrap();

    backend.press_chord("ctrl-alt-f10");
    cx.run_until_parked();
    assert_eq!(close_hits.get(), 1);

    backend.clear_operations();
    backend.press_chord("ctrl-alt-f10");
    backend.fail_next_unregister();
    assert_eq!(
        resolve(close_reg.close(), cx),
        Err(GlobalShortcutError::Failed),
        "close() must still report the first native unregister failure"
    );
    assert!(
        backend.active_chords().is_empty(),
        "close() retry must leave no active grab behind"
    );
    assert_eq!(
        backend.operations(),
        vec![
            GlobalShortcutOp::Unregister {
                native_id: close_id,
                chord: chord("ctrl-alt-f10"),
            },
            GlobalShortcutOp::Unregister {
                native_id: close_id,
                chord: chord("ctrl-alt-f10"),
            },
        ]
    );

    backend.press_chord("ctrl-alt-f10");
    backend.emit_native_event(close_id, GlobalShortcutNativeEvent::Press);
    cx.run_until_parked();
    assert_eq!(
        close_hits.get(),
        1,
        "callback must never fire after close() even when first unregister failed"
    );

    // The released chord can be registered again cleanly.
    let reregistered = resolve(
        cx.update(|cx| ext.register_global_shortcut(cx, "capture", "ctrl-alt-f10", |_| {})),
        cx,
    )
    .expect("chord released via retry after close() must be reusable");
    drop(reregistered);
    cx.run_until_parked();
    assert!(backend.active_chords().is_empty());
}

#[gpui::test]
fn immediate_refusals_first_polled_after_quit_return_shutting_down(cx: &mut TestAppContext) {
    let (backend, ext) = setup_memory(cx, "quick_capture");
    let peer_ext = cx.update(|cx| Extension::new(cx, "clipboard").unwrap());
    let _held = resolve(
        cx.update(|cx| ext.register_global_shortcut(cx, "held", "ctrl-alt-f8", |_| {})),
        cx,
    )
    .unwrap();

    // Create immediately refused requests before quit without polling them yet.
    let invalid_req = cx.update(|cx| ext.register_global_shortcut(cx, "bad", "shift-f9", |_| {}));
    let duplicate_id_req =
        cx.update(|cx| ext.register_global_shortcut(cx, "held", "ctrl-alt-f10", |_| {}));
    let already_registered_req =
        cx.update(|cx| peer_ext.register_global_shortcut(cx, "peer", "ctrl-alt-f8", |_| {}));

    cx.quit();
    cx.run_until_parked();
    assert!(backend.active_chords().is_empty());

    assert_eq!(
        resolve(invalid_req, cx).unwrap_err(),
        GlobalShortcutError::Unavailable(GlobalShortcutUnavailable::ShuttingDown),
        "unpolled InvalidChord request first polled after quit must return ShuttingDown"
    );
    assert_eq!(
        resolve(duplicate_id_req, cx).unwrap_err(),
        GlobalShortcutError::Unavailable(GlobalShortcutUnavailable::ShuttingDown),
        "unpolled DuplicateId request first polled after quit must return ShuttingDown"
    );
    assert_eq!(
        resolve(already_registered_req, cx).unwrap_err(),
        GlobalShortcutError::Unavailable(GlobalShortcutUnavailable::ShuttingDown),
        "unpolled AlreadyRegistered request first polled after quit must return ShuttingDown"
    );

    // Also cover an unpolled NoBackend refusal on an unconfigured app first polled after quit.
    let mut bare_cx = cx.new_app();
    let bare_ext = bare_cx.update(|cx| Extension::new(cx, "bare").unwrap());
    let no_backend_req = bare_cx
        .update(|cx| bare_ext.register_global_shortcut(cx, "bare-id", "ctrl-alt-f9", |_| {}));

    bare_cx.quit();
    bare_cx.run_until_parked();
    assert_eq!(
        resolve(no_backend_req, &mut bare_cx).unwrap_err(),
        GlobalShortcutError::Unavailable(GlobalShortcutUnavailable::ShuttingDown),
        "unpolled NoBackend request first polled after quit must return ShuttingDown"
    );
}

#[gpui::test]
fn live_settings_observer_cancels_in_flight_request_on_delayed_confirmation_races(
    cx: &mut TestAppContext,
) {
    let mut live_cx = cx.new_app();
    let live_backend = GlobalShortcutBackend::memory();
    live_backend.set_manual_register(true);
    let hits = Rc::new(Cell::new(0usize));
    live_cx.update(|cx| {
        cx.set_global(LiveShortcutHits(hits.clone()));
        set_global_shortcuts_backend(cx, live_backend.clone());
    });

    let live_app = TestApp::builder()
        .settings(serde_json::json!({
            "quick_capture": { "global_shortcut": "ctrl-alt-shift-f8" }
        }))
        .extension("quick_capture", init_quick_capture)
        .boot(&mut live_cx);
    live_cx.run_until_parked();

    // 1. Race A -> B (stale A confirms before B confirms): B ends active, A never becomes active.
    let pending_a = live_backend
        .take_pending_register()
        .expect("pending registration for A");
    assert_eq!(pending_a.chord(), &chord("ctrl-alt-shift-f8"));
    assert!(live_backend.active_chords().is_empty());

    live_app.write_settings(
        &mut live_cx,
        serde_json::json!({
            "quick_capture": { "global_shortcut": "ctrl-alt-shift-f9" }
        }),
    );
    let pending_b = live_backend
        .take_pending_register()
        .expect("pending registration for B after cancelling A");
    assert_eq!(pending_b.chord(), &chord("ctrl-alt-shift-f9"));

    let _stale_a_id = pending_a.confirm();
    live_cx.run_until_parked();
    assert!(
        live_backend.active_chords().is_empty(),
        "stale A confirmation must be released immediately and never become active"
    );

    let _b_id = pending_b.confirm();
    live_cx.run_until_parked();
    assert_eq!(
        live_backend.active_chords(),
        vec![chord("ctrl-alt-shift-f9")],
        "B must end active after A -> B race"
    );

    live_backend.press_chord("ctrl-alt-shift-f8");
    live_backend.press_chord("ctrl-alt-shift-f9");
    live_cx.run_until_parked();
    assert_eq!(hits.get(), 1, "only B must deliver presses");

    // 2. Race C -> D (D confirms before stale C confirms): D stays active, C never becomes active.
    live_app.write_settings(
        &mut live_cx,
        serde_json::json!({
            "quick_capture": { "global_shortcut": "ctrl-alt-shift-f10" }
        }),
    );
    let pending_c = live_backend
        .take_pending_register()
        .expect("pending registration for C");
    assert_eq!(pending_c.chord(), &chord("ctrl-alt-shift-f10"));
    assert!(
        live_backend.active_chords().is_empty(),
        "switching away from confirmed B must release B immediately"
    );

    live_app.write_settings(
        &mut live_cx,
        serde_json::json!({
            "quick_capture": { "global_shortcut": "ctrl-alt-shift-f11" }
        }),
    );
    let pending_d = live_backend
        .take_pending_register()
        .expect("pending registration for D");
    assert_eq!(pending_d.chord(), &chord("ctrl-alt-shift-f11"));

    let _d_id = pending_d.confirm();
    live_cx.run_until_parked();
    assert_eq!(
        live_backend.active_chords(),
        vec![chord("ctrl-alt-shift-f11")]
    );

    let _stale_c_id = pending_c.confirm();
    live_cx.run_until_parked();
    assert_eq!(
        live_backend.active_chords(),
        vec![chord("ctrl-alt-shift-f11")],
        "late C confirmation after D is active must leave only D active"
    );

    // 3. Race A -> null: A is cancelled before confirmation, late A grant never becomes active.
    live_app.write_settings(
        &mut live_cx,
        serde_json::json!({
            "quick_capture": { "global_shortcut": "ctrl-alt-shift-f8" }
        }),
    );
    let pending_before_null = live_backend
        .take_pending_register()
        .expect("pending registration before null");
    assert_eq!(pending_before_null.chord(), &chord("ctrl-alt-shift-f8"));
    assert!(live_backend.active_chords().is_empty());

    live_app.write_settings(
        &mut live_cx,
        serde_json::json!({
            "quick_capture": { "global_shortcut": null }
        }),
    );
    assert!(
        live_backend.take_pending_register().is_none(),
        "setting global_shortcut to null must not queue a new registration"
    );

    let stale_null_id = pending_before_null.confirm();
    live_cx.run_until_parked();
    assert!(
        live_backend.active_chords().is_empty(),
        "late confirmation after A -> null must leave no shortcut active"
    );

    live_backend.press_chord("ctrl-alt-shift-f8");
    live_backend.emit_native_event(stale_null_id, GlobalShortcutNativeEvent::Press);
    live_cx.run_until_parked();
    assert_eq!(
        hits.get(),
        1,
        "stale A confirmation after A -> null must never deliver presses"
    );
}

#[gpui::test]
fn native_id_allocator_issues_0xbfff_then_fails_while_keeping_existing_registration_active(
    cx: &mut TestAppContext,
) {
    const MAX_NATIVE_ID: u64 = 0xBFFF;

    let (backend, ext) = setup_memory(cx, "quick_capture");
    let keep_hits = Rc::new(Cell::new(0usize));
    let keep_hits_cb = keep_hits.clone();
    let existing = resolve(
        cx.update(|cx| {
            ext.register_global_shortcut(cx, "existing", "ctrl-alt-f8", move |_| {
                keep_hits_cb.set(keep_hits_cb.get() + 1);
            })
        }),
        cx,
    )
    .expect("initial registration must succeed");
    assert_eq!(backend.native_id_for(&chord("ctrl-alt-f8")), Some(0));

    // Cycle a single chord through native IDs 1..0xBFFF to reach the exact allocator cap.
    cx.update(|cx| {
        for expected_id in 1..MAX_NATIVE_ID {
            let reg = ext
                .register_global_shortcut(cx, "cycle", "ctrl-alt-f9", |_| {})
                .now_or_never()
                .expect("auto-confirmed registration resolves immediately")
                .unwrap_or_else(|err| {
                    panic!("registration for native id {expected_id:#x} failed: {err:?}")
                });
            drop(reg);
            if expected_id & 0x3ff == 0 {
                backend.clear_operations();
            }
        }
    });
    backend.clear_operations();

    // The last valid native ID (0xBFFF) must still be issued and deliver presses.
    let last_hits = Rc::new(Cell::new(0usize));
    let last_hits_cb = last_hits.clone();
    let last_reg = resolve(
        cx.update(|cx| {
            ext.register_global_shortcut(cx, "last-id", "ctrl-alt-f9", move |_| {
                last_hits_cb.set(last_hits_cb.get() + 1);
            })
        }),
        cx,
    )
    .expect("final native id 0xBFFF must be issued");
    assert_eq!(
        backend.native_id_for(&chord("ctrl-alt-f9")),
        Some(MAX_NATIVE_ID),
        "final issued native id must be 0xBFFF"
    );

    backend.press_chord("ctrl-alt-f9");
    cx.run_until_parked();
    assert_eq!(
        last_hits.get(),
        1,
        "registration at native id 0xBFFF must deliver presses"
    );

    // The very next request past 0xBFFF must return Failed without touching active registrations.
    backend.clear_operations();
    assert_eq!(
        resolve(
            cx.update(|cx| ext.register_global_shortcut(cx, "overflow", "ctrl-alt-f10", |_| {})),
            cx,
        )
        .unwrap_err(),
        GlobalShortcutError::Failed,
        "request past native id 0xBFFF must return Failed"
    );
    assert!(
        backend.operations().is_empty(),
        "exhausted allocator must not record a native register op"
    );
    assert_eq!(
        backend.active_chords(),
        vec![chord("ctrl-alt-f8"), chord("ctrl-alt-f9")]
    );

    // Dropping the 0xBFFF registration must not recycle retired native IDs.
    drop(last_reg);
    cx.run_until_parked();
    assert_eq!(
        resolve(
            cx.update(|cx| ext.register_global_shortcut(cx, "after-drop", "ctrl-alt-f9", |_| {})),
            cx,
        )
        .unwrap_err(),
        GlobalShortcutError::Failed,
        "exhausted allocator must remain exhausted after dropping 0xBFFF"
    );

    // The existing registration from id 0 remains active and continues working.
    assert_eq!(backend.active_chords(), vec![chord("ctrl-alt-f8")]);
    backend.press_chord("ctrl-alt-f8");
    cx.run_until_parked();
    assert_eq!(
        keep_hits.get(),
        1,
        "existing registration must still work after native id exhaustion"
    );

    drop(existing);
    cx.run_until_parked();
    assert!(backend.active_chords().is_empty());
}

#[gpui::test]
fn quit_wins_against_extension_quit_observer_installed_after_startup(cx: &mut TestAppContext) {
    type PollResult = Option<Result<(), GlobalShortcutError>>;

    #[derive(Clone, Default)]
    struct QuitObserverState {
        confirmed_req: Rc<RefCell<Option<GlobalShortcutRequest>>>,
        invalid_req: Rc<RefCell<Option<GlobalShortcutRequest>>>,
        pending_req: Rc<RefCell<Option<GlobalShortcutRequest>>>,
        confirmed_seen: Rc<RefCell<PollResult>>,
        invalid_seen: Rc<RefCell<PollResult>>,
        pending_seen: Rc<RefCell<PollResult>>,
        active_during_observer: Rc<RefCell<Option<Vec<GlobalShortcutChord>>>>,
    }

    impl gpui::Global for QuitObserverState {}

    fn init_quit_observer(cx: &mut gpui::App, ext: &Extension) {
        let state = cx.global::<QuitObserverState>().clone();
        let state_in_quit = state.clone();

        // Installed after startup, before any shortcut request is created or polled.
        cx.on_app_quit(move |cx| {
            let active = global_shortcuts_backend(cx)
                .map(|backend| backend.active_chords())
                .unwrap_or_default();
            *state_in_quit.active_during_observer.borrow_mut() = Some(active);

            if let Some(req) = state_in_quit.confirmed_req.borrow_mut().take() {
                *state_in_quit.confirmed_seen.borrow_mut() = std::pin::pin!(req)
                    .now_or_never()
                    .map(|res| res.map(|_| ()));
            }
            if let Some(req) = state_in_quit.invalid_req.borrow_mut().take() {
                *state_in_quit.invalid_seen.borrow_mut() = std::pin::pin!(req)
                    .now_or_never()
                    .map(|res| res.map(|_| ()));
            }
            if let Some(req) = state_in_quit.pending_req.borrow_mut().take() {
                *state_in_quit.pending_seen.borrow_mut() = std::pin::pin!(req)
                    .now_or_never()
                    .map(|res| res.map(|_| ()));
            }
            async {}
        })
        .detach();

        // Create unpolled confirmed and immediately-refused requests after installing the observer.
        *state.confirmed_req.borrow_mut() =
            Some(ext.register_global_shortcut(cx, "confirmed-before-quit", "ctrl-alt-f8", |_| {}));
        *state.invalid_req.borrow_mut() =
            Some(ext.register_global_shortcut(cx, "invalid-before-quit", "shift-f9", |_| {}));
    }

    // 1. Real startup path: TestApp installs the global-shortcuts service before extensions run.
    //    The extension installs its quit observer during init (after startup, before any request
    //    is created or polled) and first-polls confirmed, refused, and pending requests inside
    //    its quit callback synchronously.
    let mut app_cx = cx.new_app();
    let app_state = QuitObserverState::default();
    app_cx.update(|cx| cx.set_global(app_state.clone()));

    let app = TestApp::builder()
        .extension("quit_observer_ext", init_quit_observer)
        .boot(&mut app_cx);

    // Also stage a still-pending manual request before quit.
    app.global_shortcuts_backend().set_manual_register(true);
    let pending_ext = app_cx.update(|cx| Extension::new(cx, "quit_observer_pending").unwrap());
    *app_state.pending_req.borrow_mut() = Some(app_cx.update(|cx| {
        pending_ext.register_global_shortcut(cx, "pending-before-quit", "ctrl-alt-f9", |_| {})
    }));
    app_cx.run_until_parked();
    let pending_native = app
        .global_shortcuts_backend()
        .take_pending_register()
        .expect("pending manual request before quit");

    app_cx.quit();
    app_cx.run_until_parked();

    let expected_shutting_down = Some(Err(GlobalShortcutError::Unavailable(
        GlobalShortcutUnavailable::ShuttingDown,
    )));
    assert_eq!(
        *app_state.active_during_observer.borrow(),
        Some(Vec::new()),
        "global-shortcuts service must observe quit and release active chords before extension quit observers run"
    );
    assert_eq!(
        *app_state.confirmed_seen.borrow(),
        expected_shutting_down,
        "confirmed request first polled inside extension quit observer must return ShuttingDown"
    );
    assert_eq!(
        *app_state.invalid_seen.borrow(),
        expected_shutting_down,
        "refused request first polled inside extension quit observer must return ShuttingDown"
    );
    assert_eq!(
        *app_state.pending_seen.borrow(),
        expected_shutting_down,
        "pending request first polled inside extension quit observer must return ShuttingDown"
    );

    // Late confirmation of the pending request after quit must still clean up immediately.
    let _late_id = pending_native.confirm();
    app_cx.run_until_parked();
    assert!(app.global_shortcuts_backend().active_chords().is_empty());

    // 2. Direct backend install followed by an extension quit observer before creating requests.
    let (backend, ext) = setup_memory(cx, "quick_capture");
    let _held = resolve(
        cx.update(|cx| ext.register_global_shortcut(cx, "held", "ctrl-alt-f10", |_| {})),
        cx,
    )
    .unwrap();

    let direct_confirmed: Rc<RefCell<Option<GlobalShortcutRequest>>> = Rc::default();
    let direct_dup: Rc<RefCell<Option<GlobalShortcutRequest>>> = Rc::default();
    let direct_confirmed_res: Rc<RefCell<PollResult>> = Rc::default();
    let direct_dup_res: Rc<RefCell<PollResult>> = Rc::default();

    let dc_cb = direct_confirmed.clone();
    let dd_cb = direct_dup.clone();
    let dc_out = direct_confirmed_res.clone();
    let dd_out = direct_dup_res.clone();
    cx.update(|cx| {
        cx.on_app_quit(move |_| {
            if let Some(req) = dc_cb.borrow_mut().take() {
                *dc_out.borrow_mut() = std::pin::pin!(req)
                    .now_or_never()
                    .map(|res| res.map(|_| ()));
            }
            if let Some(req) = dd_cb.borrow_mut().take() {
                *dd_out.borrow_mut() = std::pin::pin!(req)
                    .now_or_never()
                    .map(|res| res.map(|_| ()));
            }
            async {}
        })
        .detach();
    });

    *direct_confirmed.borrow_mut() = Some(
        cx.update(|cx| ext.register_global_shortcut(cx, "ready-direct", "ctrl-alt-f11", |_| {})),
    );
    *direct_dup.borrow_mut() =
        Some(cx.update(|cx| ext.register_global_shortcut(cx, "held", "ctrl-alt-f1", |_| {})));

    cx.quit();
    cx.run_until_parked();

    assert_eq!(
        *direct_confirmed_res.borrow(),
        expected_shutting_down,
        "confirmed request first polled in extension quit observer must see ShuttingDown"
    );
    assert_eq!(
        *direct_dup_res.borrow(),
        expected_shutting_down,
        "duplicate-id request first polled in extension quit observer must see ShuttingDown"
    );
    assert!(backend.active_chords().is_empty());
}
