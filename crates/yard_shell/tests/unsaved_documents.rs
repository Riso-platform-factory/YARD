//! Integration tests for `documents` (#70) part B: unsaved documents and the close check.
//!
//! Assumed APIs and seams in `yard_shell` (kept intentionally small):
//! - `Extension::track_document(&self, window: &mut Window, cx: &mut App, title: impl Into<SharedString>, save: impl Fn(&mut Window, &mut App) -> Task<SaveResult> + 'static) -> TrackedDocument`:
//!   registers a document owned by this extension in `window` (initially clean), lazily wiring
//!   the per-window documents check into `close_guard` and edited-state tracking without a
//!   separate installer. Removed automatically when `window` closes.
//! - `yard_shell::SaveResult` (`Clone + Copy + Debug + Eq + PartialEq`):
//!   `Saved`, `Cancelled`, `Failed`.
//! - `yard_shell::DocumentRevision` (`Clone + Copy + Debug + Eq + PartialEq + Ord + PartialOrd`):
//!   opaque revision token returned by `TrackedDocument::set_dirty`.
//! - `yard_shell::TrackedDocument` (`Clone + Debug`, with redacted `Debug` that never prints
//!   the document title):
//!   - `set_dirty(&self, cx: &mut App) -> DocumentRevision`
//!   - `set_clean(&self, cx: &mut App, revision: DocumentRevision)` (cleans only if the
//!     document's current dirty revision is `<= revision`)
//!   - `set_title(&self, cx: &mut App, title: impl Into<SharedString>)`
//!   - `remove(&self, cx: &mut App)` (idempotent)
//!   - `is_dirty(&self, cx: &App) -> bool`
//! - Edited marker: `yard_shell::is_window_edited(window, cx)` reflects any dirty tracked
//!   document in `window` OR any extension's legacy `ext.set_window_edited(window, true, cx)`.
//! - Close/quit prompt (English locale `"en"`): `PromptLevel::Warning`, listing that window's
//!   dirty document titles, with buttons in order `"Save All"`, `"Discard All"`, `"Cancel"`
//!   (where `"Cancel"` has `PromptButton::cancel`). Tests inspect/answer prompts using GPUI's
//!   `TestAppContext::{has_pending_prompt, pending_prompt, simulate_prompt_answer}`, YARD's
//!   `install_prompt_renderer` (escape, backdrop click, keyboard order), and
//!   `gpui::fallback_prompt_renderer` (dismissal without answer).

use futures::channel::oneshot;
use gpui::{
    AnyWindowHandle, App, PromptLevel, Task, TestAppContext, VisualTestContext, WindowHandle,
    WindowOptions, point, px, size,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use tracing::Level;
use yard_shell::{
    CloseDecision, CloseIntent, DocumentRevision, Extension, JobError, JobResult, JobSpec,
    LastWindowPolicy, Quit, SaveResult, Shell, TrackedDocument, bind_default_keys, dispatch_action,
    handle_quit, install_background_jobs_status, install_prompt_renderer, is_window_edited,
    new_shell, set_last_window_policy,
};
use yard_test::{TestApp, Trace, capture_trace};

yard_test::install_before_main!();

const SAVE_ALL: &str = "Save All";
const DISCARD_ALL: &str = "Discard All";
const CANCEL: &str = "Cancel";
const JOBS_TITLE: &str = "Background jobs are still running";
const JOBS_KEEP: &str = "Keep Open";
const JOBS_WAIT: &str = "Wait and Quit";

fn setup_shell(cx: &TestAppContext, install_jobs: bool) {
    cx.update(|app| {
        yard_settings::init(app);
        yard_i18n::init(app);
        yard_i18n::set_system_locale_for_tests(app, Some("en"));
        yard_ui::init(app);
        bind_default_keys(app);
        handle_quit(app);
        if install_jobs {
            install_background_jobs_status(app);
        }
    });
}

fn startup_with_jobs(cx: &mut TestAppContext) -> (TestApp, Extension, Extension) {
    let app = TestApp::builder()
        .extension("documents-setup", |cx, _| {
            yard_i18n::set_system_locale_for_tests(cx, Some("en"));
            install_background_jobs_status(cx);
        })
        .boot(cx);
    let (alpha, beta) = cx.update(|cx| {
        (
            Extension::new(cx, "alpha").unwrap(),
            Extension::new(cx, "beta").unwrap(),
        )
    });
    (app, alpha, beta)
}

fn open_window(cx: &mut TestAppContext) -> WindowHandle<Shell> {
    let window = {
        let __yard_open = cx.update(|app| app.open_window(WindowOptions::default(), new_shell));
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
    cx.simulate_window_resize(window.into(), size(px(800.), px(600.)));
    AnyWindowHandle::from(window)
        .update(cx, |_, window, app| {
            window.activate_window();
            window.refresh();
            window.draw(app).clear(app);
        })
        .unwrap();
    cx.run_until_parked();
    window
}

fn activate(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
}

fn request_close(window: WindowHandle<Shell>, cx: &TestAppContext) {
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    assert!(
        !visual.simulate_close(),
        "YARD owns the window close commit"
    );
    visual.run_until_parked();
}

fn dispatch_quit(cx: &TestAppContext) {
    cx.update(|app| dispatch_action(app, &Quit));
    cx.run_until_parked();
}

fn answer_prompt(cx: &TestAppContext, label: &str) {
    cx.simulate_prompt_answer(label);
    cx.run_until_parked();
}

fn prompt_text(cx: &TestAppContext) -> String {
    let (message, detail) = cx
        .pending_prompt()
        .expect("expected a pending documents close prompt");
    format!("{message}\n{detail}")
}

fn window_edited(window: WindowHandle<Shell>, cx: &mut TestAppContext) -> bool {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, app| is_window_edited(window, app))
        .unwrap()
}

fn track_doc(
    ext: &Extension,
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    title: impl Into<gpui::SharedString>,
    save: impl Fn(&mut gpui::Window, &mut App) -> Task<SaveResult> + 'static,
) -> TrackedDocument {
    let ext = ext.clone();
    let title = title.into();
    AnyWindowHandle::from(window)
        .update(cx, move |_, window, app| {
            ext.track_document(window, app, title, save)
        })
        .unwrap()
}

fn set_dirty(doc: &TrackedDocument, cx: &TestAppContext) -> DocumentRevision {
    let rev = cx.update(|app| doc.set_dirty(app));
    cx.run_until_parked();
    rev
}

fn set_clean(doc: &TrackedDocument, rev: DocumentRevision, cx: &TestAppContext) {
    cx.update(|app| doc.set_clean(app, rev));
    cx.run_until_parked();
}

fn is_dirty(doc: &TrackedDocument, cx: &TestAppContext) -> bool {
    cx.read(|app| doc.is_dirty(app))
}

fn quit_commits(trace: &Trace, group: &str) -> usize {
    trace
        .groups()
        .iter()
        .filter(|span| span.name == group)
        .flat_map(|span| trace.lines_in(span))
        .filter(|line| line.level == Level::DEBUG && line.message == "quitting")
        .count()
}

fn held_job(cx: &TestAppContext, ext: &Extension) -> oneshot::Sender<()> {
    let (finish, gate) = oneshot::channel();
    cx.update(|app| {
        let _job = ext
            .start_job(app, JobSpec::new("held-job", "Held job"), |_| async {
                gate.await.unwrap();
                JobResult::Ok(())
            })
            .unwrap();
    });
    finish
}

// 1. Handle lifecycle: set_dirty, set_clean (revision-aware), set_title (untitled & Save As),
// remove, and automatic cleanup when the window closes.
#[gpui::test]
fn track_document_lifecycle_revisions_untitled_title_change_and_window_close(
    cx: &mut TestAppContext,
) {
    setup_shell(cx, false);
    let notes = cx.update(|app| Extension::new(app, "notes").unwrap());
    let win_a = open_window(cx);
    let win_b = open_window(cx);

    let save_calls = Rc::new(Cell::new(0usize));
    let calls_in_save = save_calls.clone();
    let doc = track_doc(&notes, win_a, cx, "Untitled", move |_, _| {
        calls_in_save.set(calls_in_save.get() + 1);
        Task::ready(SaveResult::Saved)
    });

    assert!(
        !is_dirty(&doc, cx),
        "a newly tracked document must start clean"
    );
    assert!(!window_edited(win_a, cx));

    // Revisions: cleaning an earlier revision does not clear a newer edit.
    let rev1 = set_dirty(&doc, cx);
    let rev2 = set_dirty(&doc, cx);
    assert!(rev2 > rev1, "each edit must advance the revision");
    assert!(is_dirty(&doc, cx));
    assert!(window_edited(win_a, cx));

    set_clean(&doc, rev1, cx);
    assert!(
        is_dirty(&doc, cx),
        "marking an older revision clean must leave a newer edit dirty"
    );
    assert!(window_edited(win_a, cx));

    set_clean(&doc, rev2, cx);
    assert!(
        !is_dirty(&doc, cx),
        "marking the latest revision clean must clear dirty state"
    );
    assert!(!window_edited(win_a, cx));

    // Untitled document shows its title in the close prompt, and Save As (`set_title`)
    // updates the title without altering dirty state.
    let _rev3 = set_dirty(&doc, cx);
    request_close(win_a, cx);
    let text = prompt_text(cx);
    assert!(
        text.contains("Untitled"),
        "prompt must list untitled document title: {text}"
    );
    answer_prompt(cx, CANCEL);
    assert!(is_dirty(&doc, cx));

    cx.update(|app| doc.set_title(app, "Quarterly Plan.md"));
    assert!(
        is_dirty(&doc, cx),
        "changing a document title must preserve dirty state"
    );
    request_close(win_a, cx);
    let renamed_text = prompt_text(cx);
    assert!(
        renamed_text.contains("Quarterly Plan.md"),
        "prompt must show the updated Save As title: {renamed_text}"
    );
    assert!(
        !renamed_text.contains("Untitled"),
        "prompt must no longer show the old untitled name: {renamed_text}"
    );
    answer_prompt(cx, CANCEL);

    // Explicit `remove` unregisters the document and clears the window's edited state.
    cx.update(|app| doc.remove(app));
    cx.run_until_parked();
    assert!(!is_dirty(&doc, cx));
    assert!(!window_edited(win_a, cx));
    // Idempotent second remove and post-remove calls are safe no-ops.
    cx.update(|app| {
        doc.remove(app);
        let ignored = doc.set_dirty(app);
        doc.set_clean(app, ignored);
        doc.set_title(app, "After Remove.md");
    });
    cx.run_until_parked();
    assert!(!is_dirty(&doc, cx));
    assert!(!window_edited(win_a, cx));

    // Track another dirty document in `win_a`, then close `win_a`: it is removed automatically.
    let auto_doc = track_doc(&notes, win_a, cx, "AutoCleanup.txt", |_, _| {
        Task::ready(SaveResult::Saved)
    });
    let _ = set_dirty(&auto_doc, cx);
    assert!(is_dirty(&auto_doc, cx));

    request_close(win_a, cx);
    assert!(prompt_text(cx).contains("AutoCleanup.txt"));
    answer_prompt(cx, DISCARD_ALL);
    assert_eq!(
        cx.read(|app| app.windows()),
        vec![AnyWindowHandle::from(win_b)],
        "win_a must close after Discard All"
    );
    assert!(
        !is_dirty(&auto_doc, cx),
        "closing a window must remove its tracked documents"
    );
    assert_eq!(save_calls.get(), 0);

    // Calling handle methods after window close is a safe no-op and does not affect `win_b`.
    cx.update(|app| {
        let rev = auto_doc.set_dirty(app);
        auto_doc.set_clean(app, rev);
        auto_doc.remove(app);
    });
    cx.run_until_parked();
    assert!(!is_dirty(&auto_doc, cx));
    assert!(!window_edited(win_b, cx));

    request_close(win_b, cx);
    assert!(!cx.has_pending_prompt());
    assert!(cx.read(|app| app.windows().is_empty()));
}

// 2. The window edited marker shows when any document is dirty OR any extension marked the
// window edited, and clears only when neither is true.
#[gpui::test]
fn window_edited_marker_combines_dirty_documents_and_legacy_extension_markers(
    cx: &mut TestAppContext,
) {
    setup_shell(cx, false);
    let (alpha, beta) = cx.update(|app| {
        (
            Extension::new(app, "alpha").unwrap(),
            Extension::new(app, "beta").unwrap(),
        )
    });
    let win_a = open_window(cx);
    let win_b = open_window(cx);

    let set_legacy =
        |ext: &Extension, window: WindowHandle<Shell>, edited: bool, cx: &mut TestAppContext| {
            let ext = ext.clone();
            AnyWindowHandle::from(window)
                .update(cx, move |_, window, app| {
                    ext.set_window_edited(window, edited, app);
                })
                .unwrap();
            cx.run_until_parked();
        };

    let doc_a = track_doc(&alpha, win_a, cx, "Alpha.md", |_, _| {
        Task::ready(SaveResult::Saved)
    });
    let doc_b = track_doc(&beta, win_a, cx, "Beta.md", |_, _| {
        Task::ready(SaveResult::Saved)
    });

    assert!(!window_edited(win_a, cx));
    assert!(!window_edited(win_b, cx));

    // Dirty document in `win_a` sets marker only on `win_a`.
    let r_a1 = set_dirty(&doc_a, cx);
    assert!(window_edited(win_a, cx));
    assert!(!window_edited(win_b, cx));

    // Second dirty document from a second extension keeps marker set when the first cleans.
    let r_b1 = set_dirty(&doc_b, cx);
    set_clean(&doc_a, r_a1, cx);
    assert!(window_edited(win_a, cx));
    set_clean(&doc_b, r_b1, cx);
    assert!(!window_edited(win_a, cx));

    // Same extension: legacy marker and dirty document are independent.
    set_legacy(&alpha, win_a, true, cx);
    let r_a2 = set_dirty(&doc_a, cx);
    assert!(window_edited(win_a, cx));

    // Clearing the document leaves the same extension's legacy marker active.
    set_clean(&doc_a, r_a2, cx);
    assert!(
        window_edited(win_a, cx),
        "clearing the document must not clear the extension's legacy edited marker"
    );

    // Dirtying again and clearing the legacy marker keeps the window edited for the document.
    let _ = set_dirty(&doc_a, cx);
    set_legacy(&alpha, win_a, false, cx);
    assert!(
        window_edited(win_a, cx),
        "clearing the legacy edited marker must not clear a dirty document's marker"
    );

    // Stale clean does not clear the marker.
    set_clean(&doc_a, r_a2, cx);
    assert!(window_edited(win_a, cx));

    // Removing the last dirty document clears the marker.
    cx.update(|app| doc_a.remove(app));
    cx.run_until_parked();
    assert!(!window_edited(win_a, cx));
    assert!(!window_edited(win_b, cx));
}

// 3. Close runs ONE documents check per window before any extension guard, listing that
// window's unsaved titles across two extensions (excluding clean docs and other windows).
#[gpui::test]
fn close_runs_one_documents_check_before_extension_guards_with_both_extensions_titles(
    cx: &mut TestAppContext,
) {
    setup_shell(cx, false);
    let (alpha, beta) = cx.update(|app| {
        (
            Extension::new(app, "alpha").unwrap(),
            Extension::new(app, "beta").unwrap(),
        )
    });
    let events: Rc<RefCell<Vec<&'static str>>> = Rc::new(RefCell::new(Vec::new()));
    let events_a = events.clone();
    let events_b = events.clone();
    cx.update(|app| {
        alpha.on_close_request(app, move |intent, _, _| {
            assert_eq!(intent, CloseIntent::CloseWindow);
            events_a.borrow_mut().push("guard-alpha");
            CloseDecision::Allow
        });
        beta.on_close_request(app, move |intent, _, _| {
            assert_eq!(intent, CloseIntent::CloseWindow);
            events_b.borrow_mut().push("guard-beta");
            CloseDecision::Allow
        });
    });

    let win_1 = open_window(cx);
    let win_2 = open_window(cx);

    let events_save_a = events.clone();
    let doc_a = track_doc(&alpha, win_1, cx, "Design Spec.md", move |_, _| {
        events_save_a.borrow_mut().push("save-alpha");
        Task::ready(SaveResult::Saved)
    });
    let events_save_b = events.clone();
    let doc_b = track_doc(&beta, win_1, cx, "Budget Sheet.csv", move |_, _| {
        events_save_b.borrow_mut().push("save-beta");
        Task::ready(SaveResult::Saved)
    });
    let _clean_doc = track_doc(&alpha, win_1, cx, "Clean Readme.md", |_, _| {
        panic!("clean document must not be saved");
    });
    let other_win_doc = track_doc(&beta, win_2, cx, "Other Window.txt", |_, _| {
        panic!("other window's document must not be saved when closing win_1");
    });

    let _ = set_dirty(&doc_a, cx);
    let _ = set_dirty(&doc_b, cx);
    let _ = set_dirty(&other_win_doc, cx);

    // First attempt: system close -> one prompt with both win_1 dirty titles, before guards.
    request_close(win_1, cx);
    assert!(cx.has_pending_prompt());
    assert!(
        events.borrow().is_empty(),
        "extension guards must not run before the documents check completes: {:?}",
        events.borrow()
    );
    let text = prompt_text(cx);
    assert!(text.contains("Design Spec.md"), "{text}");
    assert!(text.contains("Budget Sheet.csv"), "{text}");
    assert!(!text.contains("Clean Readme.md"), "{text}");
    assert!(!text.contains("Other Window.txt"), "{text}");

    // Cancel stops close immediately without invoking saves or extension guards.
    answer_prompt(cx, CANCEL);
    assert!(!cx.has_pending_prompt());
    assert!(events.borrow().is_empty());
    assert_eq!(cx.read(|app| app.windows().len()), 2);
    assert!(is_dirty(&doc_a, cx));
    assert!(is_dirty(&doc_b, cx));

    // Second attempt via `yard::CloseWindow`: Save All runs both saves, then extension guards,
    // then closes win_1 while leaving win_2 open with its dirty document untouched.
    activate(win_1, cx);
    AnyWindowHandle::from(win_1)
        .update(cx, |_, window, app| {
            window.dispatch_action(Box::new(yard_ui::CloseWindow), app);
        })
        .unwrap();
    cx.run_until_parked();
    assert!(cx.has_pending_prompt());

    answer_prompt(cx, SAVE_ALL);
    assert!(!cx.has_pending_prompt());
    assert_eq!(
        cx.read(|app| app.windows()),
        vec![AnyWindowHandle::from(win_2)]
    );
    let log = events.borrow();
    let alpha_guard_pos = log.iter().position(|&e| e == "guard-alpha").unwrap();
    let beta_guard_pos = log.iter().position(|&e| e == "guard-beta").unwrap();
    let save_a_pos = log.iter().position(|&e| e == "save-alpha").unwrap();
    let save_b_pos = log.iter().position(|&e| e == "save-beta").unwrap();
    assert!(
        save_a_pos < alpha_guard_pos && save_b_pos < alpha_guard_pos,
        "all document saves must finish before extension guards run: {log:?}"
    );
    assert!(
        alpha_guard_pos < beta_guard_pos,
        "extension guards must keep registration order: {log:?}"
    );
    assert!(is_dirty(&other_win_doc, cx));
    assert!(window_edited(win_2, cx));
}

// 4. YARD's own prompt renderer: Warning icon, Cancel has the typed cancel role (Escape and
// backdrop click both choose Cancel), buttons follow Save All / Discard All / Cancel order,
// and dropping a prompt without an answer (dismissal) counts as Cancel.
#[gpui::test]
fn yard_prompt_cancel_role_escape_backdrop_button_order_and_dismissal(cx: &mut TestAppContext) {
    // 4a. Escape and backdrop click invoke the Cancel role on YARD's prompt renderer.
    for backdrop in [false, true] {
        let mut app = cx.new_app();
        capture_trace(|trace| {
            setup_shell(&app, false);
            app.update(install_prompt_renderer);
            let ext = app.update(|cx| Extension::new(cx, "notes").unwrap());
            let window = open_window(&mut app);
            let doc = track_doc(&ext, window, &mut app, "EscapeNote.md", |_, _| {
                panic!("Cancel must not invoke save");
            });
            let _ = set_dirty(&doc, &app);

            let before = trace.lines().len();
            request_close(window, &app);

            let mut visual = VisualTestContext::from_window(window.into(), &app);
            visual.update(|window, cx| {
                assert!(window.has_active_prompt());
                window.refresh();
                window.draw(cx).clear(cx);
            });
            let warning = yard_ui::IconId::from(yard_ui::IconName::Warning);
            assert!(
                trace.lines()[before..].iter().any(|line| {
                    line.level == Level::TRACE
                        && line.message == "rendering icon"
                        && line
                            .fields
                            .get("id")
                            .is_some_and(|id| id == warning.as_str())
                        && line
                            .fields
                            .get("color")
                            .is_some_and(|color| color == "Warning")
                }),
                "documents prompt must show a Warning icon"
            );

            if backdrop {
                visual.simulate_click(point(px(30.), px(100.)), Default::default());
            } else {
                visual.simulate_keystrokes("escape");
            }
            app.run_until_parked();

            assert!(!visual.update(|window, _| window.has_active_prompt()));
            assert_eq!(app.read(|cx| cx.windows().len()), 1);
            assert!(is_dirty(&doc, &app));
            assert!(
                trace.lines()[before..].iter().any(|line| {
                    line.message == "answered"
                        && line.fields.get("answer").is_some_and(|ix| ix == "2")
                }),
                "escape/backdrop must resolve through the typed Cancel button role (index 2)"
            );
        });
    }

    // 4b. Keyboard navigation confirms Save All (0), Discard All (1), Cancel (2).
    for (keys, index, label) in [
        ("enter", "0", SAVE_ALL),
        ("tab enter", "1", DISCARD_ALL),
        ("tab tab enter", "2", CANCEL),
    ] {
        let mut app = cx.new_app();
        capture_trace(|trace| {
            setup_shell(&app, false);
            app.update(install_prompt_renderer);
            let ext = app.update(|cx| Extension::new(cx, "notes").unwrap());
            let window = open_window(&mut app);
            let doc = track_doc(&ext, window, &mut app, "OrderNote.md", |_, _| {
                Task::ready(SaveResult::Saved)
            });
            let _ = set_dirty(&doc, &app);

            request_close(window, &app);
            let mut visual = VisualTestContext::from_window(window.into(), &app);
            visual.update(|window, cx| {
                assert!(window.has_active_prompt());
                window.refresh();
                window.draw(cx).clear(cx);
            });
            visual.simulate_keystrokes(keys);
            app.run_until_parked();

            assert!(
                trace.lines().iter().any(|line| {
                    line.message == "answered"
                        && line.fields.get("answer").is_some_and(|ix| ix == index)
                }),
                "keys {keys:?} must activate button {index} ({label:?})"
            );
            let should_close = label != CANCEL;
            assert_eq!(app.read(|cx| cx.windows().is_empty()), should_close);
        });
    }

    // 4c. Dismissing the prompt without an answer (`None`) counts as Cancel.
    let mut app = cx.new_app();
    setup_shell(&app, false);
    app.update(|cx| cx.set_prompt_builder(gpui::fallback_prompt_renderer));
    let ext = app.update(|cx| Extension::new(cx, "notes").unwrap());
    let window = open_window(&mut app);
    let doc = track_doc(&ext, window, &mut app, "DismissNote.md", |_, _| {
        Task::ready(SaveResult::Saved)
    });
    let _ = set_dirty(&doc, &app);

    request_close(window, &app);
    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            assert!(window.has_active_prompt());
            // Overwriting the window's active prompt drops the response sender (`None`).
            drop(window.prompt(PromptLevel::Info, "Dismiss", None, &["OK"], cx));
        })
        .unwrap();
    app.run_until_parked();

    assert_eq!(
        app.read(|cx| cx.windows().len()),
        1,
        "dismissing the prompt without an answer must keep the window open"
    );
    assert!(is_dirty(&doc, &app));

    // In-progress state was cleared, so a later close proceeds cleanly.
    app.update(|cx| cx.reset_prompt_builder());
    request_close(window, &app);
    assert!(app.has_pending_prompt());
    answer_prompt(&app, DISCARD_ALL);
    assert!(app.read(|cx| cx.windows().is_empty()));
}

// 5. Save All keeps the window open when any save fails or is cancelled; partial success
// cleans only the document that actually saved.
#[gpui::test]
fn save_all_keeps_window_open_on_failed_or_cancelled_save_and_partial_success(
    cx: &mut TestAppContext,
) {
    // 5a. Partial failure across two extensions.
    {
        let mut app = cx.new_app();
        setup_shell(&app, false);
        let (alpha, beta) = app.update(|cx| {
            (
                Extension::new(cx, "alpha").unwrap(),
                Extension::new(cx, "beta").unwrap(),
            )
        });
        let guard_calls = Rc::new(Cell::new(0usize));
        let guard_calls_cb = guard_calls.clone();
        app.update(|cx| {
            alpha.on_close_request(cx, move |_, _, _| {
                guard_calls_cb.set(guard_calls_cb.get() + 1);
                CloseDecision::Allow
            });
        });

        let window = open_window(&mut app);
        let fail_beta = Rc::new(Cell::new(true));
        let fail_beta_cb = fail_beta.clone();

        let doc_a = track_doc(&alpha, window, &mut app, "Good.md", |_, _| {
            Task::ready(SaveResult::Saved)
        });
        let doc_b = track_doc(&beta, window, &mut app, "Failing.md", move |_, _| {
            if fail_beta_cb.get() {
                Task::ready(SaveResult::Failed)
            } else {
                Task::ready(SaveResult::Saved)
            }
        });

        let _ = set_dirty(&doc_a, &app);
        let _ = set_dirty(&doc_b, &app);

        request_close(window, &app);
        let text = prompt_text(&app);
        assert!(text.contains("Good.md") && text.contains("Failing.md"));
        answer_prompt(&app, SAVE_ALL);

        assert_eq!(
            app.read(|cx| cx.windows().len()),
            1,
            "a failing save must keep the window open"
        );
        assert_eq!(
            guard_calls.get(),
            0,
            "extension guards must not run when Save All fails"
        );
        assert!(
            !is_dirty(&doc_a, &app),
            "the document whose save succeeded must be marked clean"
        );
        assert!(
            is_dirty(&doc_b, &app),
            "the document whose save failed must stay dirty"
        );
        assert!(window_edited(window, &mut app));

        // Next close lists only the still-dirty document; once it succeeds, the window closes.
        fail_beta.set(false);
        request_close(window, &app);
        let retry_text = prompt_text(&app);
        assert!(retry_text.contains("Failing.md"), "{retry_text}");
        assert!(!retry_text.contains("Good.md"), "{retry_text}");
        answer_prompt(&app, SAVE_ALL);

        assert!(app.read(|cx| cx.windows().is_empty()));
        assert_eq!(guard_calls.get(), 1);
    }

    // 5b. Untitled Save As cancelled on first attempt, then titled & saved on second attempt.
    {
        let mut app = cx.new_app();
        setup_shell(&app, false);
        let notes = app.update(|cx| Extension::new(cx, "notes").unwrap());
        let window = open_window(&mut app);

        let cancel_save_as = Rc::new(Cell::new(true));
        let cancel_cb = cancel_save_as.clone();
        let doc_slot: Rc<RefCell<Option<TrackedDocument>>> = Rc::new(RefCell::new(None));
        let doc_in_save = doc_slot.clone();
        let doc = track_doc(&notes, window, &mut app, "Untitled", move |_, cx| {
            if cancel_cb.get() {
                Task::ready(SaveResult::Cancelled)
            } else {
                if let Some(handle) = doc_in_save.borrow().as_ref() {
                    handle.set_title(cx, "ChosenName.md");
                }
                Task::ready(SaveResult::Saved)
            }
        });
        *doc_slot.borrow_mut() = Some(doc.clone());
        let _ = set_dirty(&doc, &app);

        request_close(window, &app);
        assert!(prompt_text(&app).contains("Untitled"));
        answer_prompt(&app, SAVE_ALL);

        assert_eq!(app.read(|cx| cx.windows().len()), 1);
        assert!(is_dirty(&doc, &app));
        assert!(window_edited(window, &mut app));

        cancel_save_as.set(false);
        request_close(window, &app);
        answer_prompt(&app, SAVE_ALL);
        assert!(app.read(|cx| cx.windows().is_empty()));
    }
}

// 6. Save All keeps the window open if an edit happens during the save (same document
// advances revision) OR if another document becomes dirty while the save is in flight.
#[gpui::test]
fn save_all_keeps_window_open_when_edited_or_new_document_becomes_dirty_during_save(
    cx: &mut TestAppContext,
) {
    // 6a. Edit to the same document while its save is pending.
    {
        let mut app = cx.new_app();
        setup_shell(&app, false);
        let notes = app.update(|cx| Extension::new(cx, "notes").unwrap());
        let guard_calls = Rc::new(Cell::new(0usize));
        let guard_calls_cb = guard_calls.clone();
        app.update(|cx| {
            notes.on_close_request(cx, move |_, _, _| {
                guard_calls_cb.set(guard_calls_cb.get() + 1);
                CloseDecision::Allow
            });
        });

        let window = open_window(&mut app);
        let pending: Rc<RefCell<Option<oneshot::Sender<SaveResult>>>> = Rc::new(RefCell::new(None));
        let pending_cb = pending.clone();
        let doc = track_doc(&notes, window, &mut app, "LiveEdit.md", move |_, cx| {
            let (tx, rx) = oneshot::channel();
            *pending_cb.borrow_mut() = Some(tx);
            cx.spawn(async move |_| rx.await.unwrap_or(SaveResult::Failed))
        });

        let _ = set_dirty(&doc, &app);
        request_close(window, &app);
        answer_prompt(&app, SAVE_ALL);
        assert!(pending.borrow().is_some(), "Save All must start the save");
        assert_eq!(app.read(|cx| cx.windows().len()), 1);

        // User edits the document while the save of the earlier revision is still running.
        let _ = set_dirty(&doc, &app);

        pending
            .borrow_mut()
            .take()
            .unwrap()
            .send(SaveResult::Saved)
            .unwrap();
        app.run_until_parked();

        assert_eq!(
            app.read(|cx| cx.windows().len()),
            1,
            "an edit during save must keep the window open"
        );
        assert!(
            is_dirty(&doc, &app),
            "only the saved revision was cleaned; the newer edit must remain unsaved"
        );
        assert!(window_edited(window, &mut app));
        assert_eq!(guard_calls.get(), 0);

        // Saving again without a concurrent edit cleans the newer revision and closes.
        request_close(window, &app);
        assert!(prompt_text(&app).contains("LiveEdit.md"));
        answer_prompt(&app, SAVE_ALL);
        pending
            .borrow_mut()
            .take()
            .unwrap()
            .send(SaveResult::Saved)
            .unwrap();
        app.run_until_parked();

        assert!(app.read(|cx| cx.windows().is_empty()));
        assert_eq!(guard_calls.get(), 1);
    }

    // 6b. Another document in the same window becomes dirty while the first save is running.
    {
        let mut app = cx.new_app();
        setup_shell(&app, false);
        let notes = app.update(|cx| Extension::new(cx, "notes").unwrap());
        let guard_calls = Rc::new(Cell::new(0usize));
        let guard_calls_cb = guard_calls.clone();
        app.update(|cx| {
            notes.on_close_request(cx, move |_, _, _| {
                guard_calls_cb.set(guard_calls_cb.get() + 1);
                CloseDecision::Allow
            });
        });

        let window = open_window(&mut app);
        let pending: Rc<RefCell<Option<oneshot::Sender<SaveResult>>>> = Rc::new(RefCell::new(None));
        let pending_cb = pending.clone();
        let doc_a = track_doc(&notes, window, &mut app, "First.md", move |_, cx| {
            let (tx, rx) = oneshot::channel();
            *pending_cb.borrow_mut() = Some(tx);
            cx.spawn(async move |_| rx.await.unwrap_or(SaveResult::Failed))
        });
        let doc_b = track_doc(&notes, window, &mut app, "Second.md", |_, _| {
            Task::ready(SaveResult::Saved)
        });

        let _ = set_dirty(&doc_a, &app);
        request_close(window, &app);
        let text = prompt_text(&app);
        assert!(text.contains("First.md") && !text.contains("Second.md"));
        answer_prompt(&app, SAVE_ALL);

        // `doc_b` becomes dirty while `doc_a` is saving.
        let _ = set_dirty(&doc_b, &app);
        pending
            .borrow_mut()
            .take()
            .unwrap()
            .send(SaveResult::Saved)
            .unwrap();
        app.run_until_parked();

        assert_eq!(
            app.read(|cx| cx.windows().len()),
            1,
            "a newly dirty document during save must keep the window open"
        );
        assert!(!is_dirty(&doc_a, &app));
        assert!(is_dirty(&doc_b, &app));
        assert!(window_edited(window, &mut app));
        assert_eq!(guard_calls.get(), 0);

        request_close(window, &app);
        let second_text = prompt_text(&app);
        assert!(second_text.contains("Second.md") && !second_text.contains("First.md"));
        answer_prompt(&app, SAVE_ALL);
        assert!(app.read(|cx| cx.windows().is_empty()));
        assert_eq!(guard_calls.get(), 1);
    }
}

// 7. Discard All followed by a refusing extension guard leaves every document dirty as it was.
#[gpui::test]
fn discard_all_followed_by_refusing_extension_guard_leaves_documents_dirty(
    cx: &mut TestAppContext,
) {
    setup_shell(cx, false);
    let (alpha, beta) = cx.update(|app| {
        (
            Extension::new(app, "alpha").unwrap(),
            Extension::new(app, "beta").unwrap(),
        )
    });
    let refuse = Rc::new(Cell::new(true));
    let refuse_cb = refuse.clone();
    let guard_calls = Rc::new(Cell::new(0usize));
    let guard_calls_cb = guard_calls.clone();
    cx.update(|app| {
        beta.on_close_request(app, move |_, _, _| {
            guard_calls_cb.set(guard_calls_cb.get() + 1);
            if refuse_cb.get() {
                CloseDecision::Cancel
            } else {
                CloseDecision::Allow
            }
        });
    });

    let window = open_window(cx);
    let doc_a = track_doc(&alpha, window, cx, "Chapter1.md", |_, _| {
        panic!("Discard All must not invoke save");
    });
    let doc_b = track_doc(&beta, window, cx, "Chapter2.md", |_, _| {
        panic!("Discard All must not invoke save");
    });
    let _ = set_dirty(&doc_a, cx);
    let _ = set_dirty(&doc_b, cx);

    request_close(window, cx);
    let text = prompt_text(cx);
    assert!(text.contains("Chapter1.md") && text.contains("Chapter2.md"));
    answer_prompt(cx, DISCARD_ALL);

    assert_eq!(guard_calls.get(), 1);
    assert_eq!(cx.read(|app| app.windows().len()), 1);
    assert!(
        is_dirty(&doc_a, cx) && is_dirty(&doc_b, cx),
        "refusing extension guard must leave discarded documents dirty as they were"
    );
    assert!(window_edited(window, cx));

    // A later close must still prompt for both dirty documents.
    refuse.set(false);
    request_close(window, cx);
    let retry_text = prompt_text(cx);
    assert!(retry_text.contains("Chapter1.md") && retry_text.contains("Chapter2.md"));
    answer_prompt(cx, DISCARD_ALL);

    assert_eq!(guard_calls.get(), 2);
    assert!(cx.read(|app| app.windows().is_empty()));
}

// 8. Closing one of two windows closes only that window (no quit / no jobs check); closing
// the last window runs documents check -> extension guard (CloseWindow) -> background jobs
// check (when policy quits) and quits once without a second Quit pass.
#[gpui::test]
fn closing_one_of_two_windows_and_closing_the_last_window(cx: &mut TestAppContext) {
    // 8a. Quit policy on last window.
    {
        let mut cx = cx.new_app();
        let (app, alpha, beta) = startup_with_jobs(&mut cx);
        capture_trace(|trace| {
            cx.update(|cx| set_last_window_policy(cx, LastWindowPolicy::Quit));
            let intents: Rc<RefCell<Vec<(AnyWindowHandle, CloseIntent)>>> =
                Rc::new(RefCell::new(Vec::new()));
            let intents_cb = intents.clone();
            cx.update(|cx| {
                alpha.on_close_request(cx, move |intent, window, _| {
                    intents_cb
                        .borrow_mut()
                        .push((window.window_handle(), intent));
                    CloseDecision::Allow
                });
            });

            let win_1 = app.window();
            let win_2 = open_window(&mut cx);
            let doc_1 = track_doc(&alpha, win_1, &mut cx, "WinOne.md", |_, _| {
                Task::ready(SaveResult::Saved)
            });
            let doc_2 = track_doc(&beta, win_2, &mut cx, "WinTwo.md", |_, _| {
                Task::ready(SaveResult::Saved)
            });
            let _ = set_dirty(&doc_1, &cx);
            let _ = set_dirty(&doc_2, &cx);
            let finish_job = held_job(&cx, &alpha);

            // Closing one of two windows: only win_1's documents check runs; no jobs prompt.
            request_close(win_1, &cx);
            let text = prompt_text(&cx);
            assert!(text.contains("WinOne.md") && !text.contains("WinTwo.md"));
            answer_prompt(&cx, SAVE_ALL);

            assert_eq!(
                cx.read(|cx| cx.windows()),
                vec![AnyWindowHandle::from(win_2)]
            );
            assert!(!cx.has_pending_prompt());
            assert_eq!(quit_commits(trace, "last-window-closed"), 0);
            assert!(trace.group("job-quit-check").is_none());
            assert!(is_dirty(&doc_2, &cx));

            // Closing the last window: Cancel stops before extension guard and jobs check.
            request_close(win_2, &cx);
            assert!(prompt_text(&cx).contains("WinTwo.md"));
            answer_prompt(&cx, CANCEL);
            assert_eq!(
                cx.read(|cx| cx.windows()),
                vec![AnyWindowHandle::from(win_2)]
            );
            assert!(trace.group("job-quit-check").is_none());
            assert_eq!(
                *intents.borrow(),
                vec![(AnyWindowHandle::from(win_1), CloseIntent::CloseWindow)]
            );

            // Save All on the last window -> extension guard (CloseWindow) -> jobs check last.
            request_close(win_2, &cx);
            answer_prompt(&cx, SAVE_ALL);
            assert_eq!(
                cx.pending_prompt().expect("jobs quit prompt last").0,
                JOBS_TITLE
            );
            assert_eq!(
                *intents.borrow(),
                vec![
                    (AnyWindowHandle::from(win_1), CloseIntent::CloseWindow),
                    (AnyWindowHandle::from(win_2), CloseIntent::CloseWindow),
                ]
            );
            assert_eq!(quit_commits(trace, "last-window-closed"), 0);

            answer_prompt(&cx, JOBS_WAIT);
            finish_job.send(()).unwrap();
            cx.run_until_parked();

            assert!(cx.read(|cx| cx.windows().is_empty()));
            assert_eq!(quit_commits(trace, "last-window-closed"), 1);
            assert!(
                trace.group("app-quit").is_none(),
                "closing the last window must not run a second app-quit pass"
            );
        });
    }

    // 8b. KeepAlive policy on last window: still checks dirty documents, closes without quitting.
    {
        let mut cx = cx.new_app();
        let (app, alpha, _) = startup_with_jobs(&mut cx);
        capture_trace(|trace| {
            cx.update(|cx| set_last_window_policy(cx, LastWindowPolicy::KeepAlive));
            let window = app.window();
            let doc = track_doc(&alpha, window, &mut cx, "ResidentDoc.md", |_, _| {
                Task::ready(SaveResult::Saved)
            });
            let _ = set_dirty(&doc, &cx);
            let finish_job = held_job(&cx, &alpha);

            request_close(window, &cx);
            assert!(prompt_text(&cx).contains("ResidentDoc.md"));
            answer_prompt(&cx, SAVE_ALL);

            assert!(cx.read(|cx| cx.windows().is_empty()));
            assert!(!cx.has_pending_prompt());
            assert!(trace.group("job-quit-check").is_none());
            assert_eq!(quit_commits(trace, "last-window-closed"), 0);
            finish_job.send(()).unwrap();
            cx.run_until_parked();
        });
    }
}

// 9. Quit over several windows: each window's documents check runs in turn (active first),
// Cancel stops the quit (leaving earlier Discard All docs dirty), and the background jobs
// quit check runs last.
#[gpui::test]
fn quit_checks_each_window_in_turn_cancel_stops_quit_and_jobs_check_runs_last(
    cx: &mut TestAppContext,
) {
    capture_trace(|trace| {
        setup_shell(cx, true);
        let (alpha, beta) = cx.update(|app| {
            (
                Extension::new(app, "alpha").unwrap(),
                Extension::new(app, "beta").unwrap(),
            )
        });

        let win_1 = open_window(cx);
        let win_2 = open_window(cx);
        let win_1_handle = AnyWindowHandle::from(win_1);
        let win_2_handle = AnyWindowHandle::from(win_2);
        activate(win_2, cx);
        assert_eq!(cx.read(|app| app.active_window()), Some(win_2_handle));

        let order: Rc<RefCell<Vec<&'static str>>> = Rc::new(RefCell::new(Vec::new()));
        let order_guard = order.clone();
        cx.update(|app| {
            alpha.on_close_request(app, move |intent, window, _| {
                assert_eq!(intent, CloseIntent::Quit);
                let tag = if window.window_handle() == win_2_handle {
                    "guard-win2"
                } else {
                    "guard-win1"
                };
                order_guard.borrow_mut().push(tag);
                CloseDecision::Allow
            });
        });

        let order_s1 = order.clone();
        let doc_1 = track_doc(&alpha, win_1, cx, "WindowOne.md", move |_, _| {
            order_s1.borrow_mut().push("save-win1");
            Task::ready(SaveResult::Saved)
        });
        let order_s2 = order.clone();
        let doc_2 = track_doc(&beta, win_2, cx, "WindowTwo.md", move |_, _| {
            order_s2.borrow_mut().push("save-win2");
            Task::ready(SaveResult::Saved)
        });
        let _ = set_dirty(&doc_1, cx);
        let _ = set_dirty(&doc_2, cx);
        let finish_job = held_job(cx, &alpha);

        // Pass 1: Cancel on active window (win_2) stops immediately before win_1 or jobs check.
        dispatch_quit(cx);
        let text = prompt_text(cx);
        assert!(text.contains("WindowTwo.md") && !text.contains("WindowOne.md"));
        answer_prompt(cx, CANCEL);
        assert!(!cx.has_pending_prompt());
        assert!(order.borrow().is_empty());
        assert!(trace.group("job-quit-check").is_none());
        assert_eq!(quit_commits(trace, "app-quit"), 0);
        assert_eq!(cx.read(|app| app.windows().len()), 2);

        // Pass 2: Discard All on win_2 -> win_2 guard -> Cancel on win_1 stops quit and leaves
        // win_2's document dirty because the quit did not commit.
        dispatch_quit(cx);
        assert!(prompt_text(cx).contains("WindowTwo.md"));
        answer_prompt(cx, DISCARD_ALL);
        assert_eq!(*order.borrow(), vec!["guard-win2"]);
        let text = prompt_text(cx);
        assert!(text.contains("WindowOne.md") && !text.contains("WindowTwo.md"));
        answer_prompt(cx, CANCEL);

        assert!(!cx.has_pending_prompt());
        assert!(trace.group("job-quit-check").is_none());
        assert_eq!(quit_commits(trace, "app-quit"), 0);
        assert_eq!(cx.read(|app| app.windows().len()), 2);
        assert!(
            is_dirty(&doc_2, cx),
            "cancelling Quit on a later window must leave win_2's discarded document dirty"
        );
        assert!(window_edited(win_2, cx));

        // Pass 3: Save All on win_2 -> guard-win2 -> Save All on win_1 -> guard-win1 ->
        // background jobs check runs LAST; choosing Keep Open cancels quit.
        order.borrow_mut().clear();
        activate(win_2, cx);
        dispatch_quit(cx);
        assert!(prompt_text(cx).contains("WindowTwo.md"));
        answer_prompt(cx, SAVE_ALL);
        assert_eq!(*order.borrow(), vec!["save-win2", "guard-win2"]);

        assert!(prompt_text(cx).contains("WindowOne.md"));
        answer_prompt(cx, SAVE_ALL);
        assert_eq!(
            *order.borrow(),
            vec!["save-win2", "guard-win2", "save-win1", "guard-win1"]
        );

        assert_eq!(
            cx.pending_prompt().expect("background jobs prompt last").0,
            JOBS_TITLE
        );
        assert_eq!(quit_commits(trace, "app-quit"), 0);
        answer_prompt(cx, JOBS_KEEP);
        assert!(!cx.has_pending_prompt());
        assert_eq!(quit_commits(trace, "app-quit"), 0);
        assert_eq!(cx.read(|app| app.windows().len()), 2);
        assert!(!is_dirty(&doc_1, cx) && !is_dirty(&doc_2, cx));

        // Pass 4: documents are now clean; Quit goes straight through guards to jobs check,
        // then commits after the job finishes.
        order.borrow_mut().clear();
        activate(win_2, cx);
        dispatch_quit(cx);
        assert_eq!(*order.borrow(), vec!["guard-win2", "guard-win1"]);
        assert_eq!(cx.pending_prompt().expect("jobs quit prompt").0, JOBS_TITLE);
        answer_prompt(cx, JOBS_WAIT);
        assert_eq!(quit_commits(trace, "app-quit"), 0);

        finish_job.send(()).unwrap();
        cx.run_until_parked();
        assert_eq!(quit_commits(trace, "app-quit"), 1);
        assert_eq!(cx.read(|app| app.windows().len()), 2);
        assert!(cx.read(|app| app.windows().contains(&win_1_handle)));
    });
}

fn submit_probe_job(cx: &TestAppContext, ext: &Extension) -> Result<(), JobError> {
    cx.update(|app| {
        ext.start_job(app, JobSpec::new("probe", "Probe job"), |_| async {
            JobResult::Ok(())
        })
        .map(|_| ())
    })
}

fn assert_job_admission_frozen(cx: &TestAppContext, ext: &Extension) {
    assert!(
        matches!(submit_probe_job(cx, ext), Err(JobError::Quitting)),
        "job admission must remain frozen while the jobs quit check is pending"
    );
}

fn assert_job_admission_released(cx: &TestAppContext, ext: &Extension) {
    submit_probe_job(cx, ext).expect("job admission must be released once close/quit is cancelled");
    cx.run_until_parked();
}

// 10. Discard All with a pending Wait extension guard: editing a shown document before the
// guard resolves keeps the window open with the newer revision still dirty.
#[gpui::test]
fn discard_all_with_pending_wait_guard_keeps_window_when_shown_document_is_edited(
    cx: &mut TestAppContext,
) {
    setup_shell(cx, false);
    let (alpha, beta) = cx.update(|app| {
        (
            Extension::new(app, "alpha").unwrap(),
            Extension::new(app, "beta").unwrap(),
        )
    });

    let pending_guard: Rc<RefCell<Option<oneshot::Sender<bool>>>> = Rc::new(RefCell::new(None));
    let pending_guard_cb = pending_guard.clone();
    cx.update(|app| {
        beta.on_close_request(app, move |intent, _, cx| {
            assert_eq!(intent, CloseIntent::CloseWindow);
            let (tx, rx) = oneshot::channel();
            *pending_guard_cb.borrow_mut() = Some(tx);
            CloseDecision::Wait(cx.spawn(async move |_| rx.await.unwrap_or(false)))
        });
    });

    let window = open_window(cx);
    let doc = track_doc(&alpha, window, cx, "PendingGuard.md", |_, _| {
        panic!("Discard All must not invoke save");
    });
    let rev1 = set_dirty(&doc, cx);

    request_close(window, cx);
    assert!(prompt_text(cx).contains("PendingGuard.md"));
    answer_prompt(cx, DISCARD_ALL);
    assert!(
        pending_guard.borrow().is_some(),
        "extension Wait guard must be pending after Discard All"
    );
    assert_eq!(cx.read(|app| app.windows().len()), 1);

    // Edit the shown document again while the Wait guard is still pending.
    let rev2 = set_dirty(&doc, cx);
    assert!(rev2 > rev1);

    // Resolving the guard with `true` must still refuse the close on the newer revision.
    pending_guard
        .borrow_mut()
        .take()
        .unwrap()
        .send(true)
        .unwrap();
    cx.run_until_parked();

    assert_eq!(
        cx.read(|app| app.windows()),
        vec![AnyWindowHandle::from(window)],
        "window must stay open when a discarded document was edited while a guard waited"
    );
    assert!(is_dirty(&doc, cx));
    assert!(window_edited(window, cx));
    // Confirm the newer revision (not only rev1) is dirty.
    set_clean(&doc, rev1, cx);
    assert!(
        is_dirty(&doc, cx),
        "newer revision must remain dirty after cleaning rev1"
    );
    assert!(window_edited(window, cx));

    // Retrying Close without a further edit closes once the guard allows.
    request_close(window, cx);
    assert!(prompt_text(cx).contains("PendingGuard.md"));
    answer_prompt(cx, DISCARD_ALL);
    pending_guard
        .borrow_mut()
        .take()
        .unwrap()
        .send(true)
        .unwrap();
    cx.run_until_parked();
    assert!(cx.read(|app| app.windows().is_empty()));
}

// 11. Last-window Close: a newly dirty window or an edit to a discarded document while the
// background jobs check is pending keeps the window open, leaves the newer revision dirty,
// and releases job admission for the retry.
#[gpui::test]
fn last_window_close_rechecks_dirty_documents_after_pending_jobs_check_and_releases_admission(
    cx: &mut TestAppContext,
) {
    // 11a. Clean window becomes newly dirty while the jobs check is waiting on last-window Close.
    {
        let mut cx = cx.new_app();
        let (app, alpha, _) = startup_with_jobs(&mut cx);
        capture_trace(|trace| {
            cx.update(|cx| set_last_window_policy(cx, LastWindowPolicy::Quit));
            let window = app.window();
            let doc = track_doc(&alpha, window, &mut cx, "NewlyDirtyLast.md", |_, _| {
                Task::ready(SaveResult::Saved)
            });
            let finish_job = held_job(&cx, &alpha);

            request_close(window, &cx);
            assert_eq!(cx.pending_prompt().expect("jobs quit prompt").0, JOBS_TITLE);
            answer_prompt(&cx, JOBS_WAIT);
            assert_job_admission_frozen(&cx, &alpha);

            // Window becomes dirty while the jobs check is pending.
            let _rev = set_dirty(&doc, &cx);

            finish_job.send(()).unwrap();
            cx.run_until_parked();

            assert_eq!(
                cx.read(|cx| cx.windows()),
                vec![AnyWindowHandle::from(window)],
                "newly dirty last window must stay open when the pending jobs check resolves"
            );
            assert_eq!(quit_commits(trace, "last-window-closed"), 0);
            assert!(is_dirty(&doc, &cx));
            assert!(window_edited(window, &mut cx));
            assert_job_admission_released(&cx, &alpha);

            // Retry closes and commits last-window quit cleanly.
            request_close(window, &cx);
            assert!(prompt_text(&cx).contains("NewlyDirtyLast.md"));
            answer_prompt(&cx, DISCARD_ALL);
            assert!(cx.read(|cx| cx.windows().is_empty()));
            assert_eq!(quit_commits(trace, "last-window-closed"), 1);
        });
    }

    // 11b. Discard All on last-window Close, then shown document edited again while jobs check waits.
    {
        let mut cx = cx.new_app();
        let (app, alpha, _) = startup_with_jobs(&mut cx);
        capture_trace(|trace| {
            cx.update(|cx| set_last_window_policy(cx, LastWindowPolicy::Quit));
            let window = app.window();
            let doc = track_doc(&alpha, window, &mut cx, "EditedDuringJobs.md", |_, _| {
                panic!("Discard All must not invoke save");
            });
            let rev1 = set_dirty(&doc, &cx);
            let finish_job = held_job(&cx, &alpha);

            request_close(window, &cx);
            assert!(prompt_text(&cx).contains("EditedDuringJobs.md"));
            answer_prompt(&cx, DISCARD_ALL);
            assert_eq!(cx.pending_prompt().expect("jobs quit prompt").0, JOBS_TITLE);
            answer_prompt(&cx, JOBS_WAIT);
            assert_job_admission_frozen(&cx, &alpha);

            // Edit the shown document again while the jobs check is pending.
            let rev2 = set_dirty(&doc, &cx);
            assert!(rev2 > rev1);

            finish_job.send(()).unwrap();
            cx.run_until_parked();

            assert_eq!(
                cx.read(|cx| cx.windows()),
                vec![AnyWindowHandle::from(window)],
                "editing a discarded document during last-window jobs check must keep window open"
            );
            assert_eq!(quit_commits(trace, "last-window-closed"), 0);
            set_clean(&doc, rev1, &cx);
            assert!(
                is_dirty(&doc, &cx),
                "newer revision must remain dirty after cleaning rev1"
            );
            assert!(window_edited(window, &mut cx));
            assert_job_admission_released(&cx, &alpha);

            // Retry closes and commits last-window quit cleanly.
            request_close(window, &cx);
            assert!(prompt_text(&cx).contains("EditedDuringJobs.md"));
            answer_prompt(&cx, DISCARD_ALL);
            assert!(cx.read(|cx| cx.windows().is_empty()));
            assert_eq!(quit_commits(trace, "last-window-closed"), 1);
        });
    }
}

// 12. Multi-window Quit: a newly dirty window or an edit to a discarded document while the
// background jobs check is pending cancels Quit, keeps all windows and newer dirty state,
// and releases job admission for the retry.
#[gpui::test]
fn multi_window_quit_rechecks_dirty_documents_after_pending_jobs_check_and_releases_admission(
    cx: &mut TestAppContext,
) {
    // 12a. A clean second window becomes newly dirty while the jobs check is pending during Quit.
    {
        let mut app = cx.new_app();
        capture_trace(|trace| {
            setup_shell(&app, true);
            let (alpha, beta) = app.update(|cx| {
                (
                    Extension::new(cx, "alpha").unwrap(),
                    Extension::new(cx, "beta").unwrap(),
                )
            });
            let win_1 = open_window(&mut app);
            let win_2 = open_window(&mut app);
            let doc_1 = track_doc(&alpha, win_1, &mut app, "QuitWin1.md", |_, _| {
                panic!("Discard All must not invoke save");
            });
            let doc_2 = track_doc(&beta, win_2, &mut app, "QuitWin2Clean.md", |_, _| {
                panic!("Discard All must not invoke save");
            });
            let _rev1 = set_dirty(&doc_1, &app);
            let finish_job = held_job(&app, &alpha);

            activate(win_1, &mut app);
            dispatch_quit(&app);
            assert!(prompt_text(&app).contains("QuitWin1.md"));
            answer_prompt(&app, DISCARD_ALL);
            assert_eq!(
                app.pending_prompt().expect("jobs quit prompt").0,
                JOBS_TITLE
            );
            answer_prompt(&app, JOBS_WAIT);
            assert_job_admission_frozen(&app, &alpha);

            // `win_2` (previously clean) becomes dirty while the jobs check is waiting.
            let _rev2 = set_dirty(&doc_2, &app);

            finish_job.send(()).unwrap();
            app.run_until_parked();

            assert_eq!(
                quit_commits(trace, "app-quit"),
                0,
                "newly dirty window during pending jobs check must prevent Quit from committing"
            );
            assert_eq!(app.read(|cx| cx.windows().len()), 2);
            assert!(is_dirty(&doc_1, &app));
            assert!(is_dirty(&doc_2, &app));
            assert!(window_edited(win_1, &mut app));
            assert!(window_edited(win_2, &mut app));
            assert_job_admission_released(&app, &alpha);

            // Retry Quit prompts for both dirty windows and commits cleanly.
            activate(win_1, &mut app);
            dispatch_quit(&app);
            assert!(prompt_text(&app).contains("QuitWin1.md"));
            answer_prompt(&app, DISCARD_ALL);
            assert!(prompt_text(&app).contains("QuitWin2Clean.md"));
            answer_prompt(&app, DISCARD_ALL);
            assert_eq!(quit_commits(trace, "app-quit"), 1);
        });
    }

    // 12b. A discarded document in win_1 is edited again while the jobs check is pending during Quit.
    {
        let mut app = cx.new_app();
        capture_trace(|trace| {
            setup_shell(&app, true);
            let alpha = app.update(|cx| Extension::new(cx, "alpha").unwrap());
            let win_1 = open_window(&mut app);
            let win_2 = open_window(&mut app);
            let doc_1 = track_doc(&alpha, win_1, &mut app, "QuitEditedAgain.md", |_, _| {
                panic!("Discard All must not invoke save");
            });
            let _clean_2 = track_doc(&alpha, win_2, &mut app, "QuitOtherClean.md", |_, _| {
                panic!("clean document must not be saved");
            });
            let rev1 = set_dirty(&doc_1, &app);
            let finish_job = held_job(&app, &alpha);

            activate(win_1, &mut app);
            dispatch_quit(&app);
            assert!(prompt_text(&app).contains("QuitEditedAgain.md"));
            answer_prompt(&app, DISCARD_ALL);
            assert_eq!(
                app.pending_prompt().expect("jobs quit prompt").0,
                JOBS_TITLE
            );
            answer_prompt(&app, JOBS_WAIT);
            assert_job_admission_frozen(&app, &alpha);

            // Edit the shown document again while the jobs check is waiting.
            let rev2 = set_dirty(&doc_1, &app);
            assert!(rev2 > rev1);

            finish_job.send(()).unwrap();
            app.run_until_parked();

            assert_eq!(
                quit_commits(trace, "app-quit"),
                0,
                "editing a discarded document during pending jobs check must cancel Quit"
            );
            assert_eq!(app.read(|cx| cx.windows().len()), 2);
            set_clean(&doc_1, rev1, &app);
            assert!(
                is_dirty(&doc_1, &app),
                "newer revision must remain dirty after cleaning rev1"
            );
            assert!(window_edited(win_1, &mut app));
            assert_job_admission_released(&app, &alpha);

            // Retry Quit prompts for win_1 and commits cleanly.
            activate(win_1, &mut app);
            dispatch_quit(&app);
            assert!(prompt_text(&app).contains("QuitEditedAgain.md"));
            answer_prompt(&app, DISCARD_ALL);
            assert_eq!(quit_commits(trace, "app-quit"), 1);
        });
    }
}
