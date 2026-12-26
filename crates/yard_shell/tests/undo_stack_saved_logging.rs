//! undo-stack (#73) part B logging: the save step.
//!
//! Assumed lines, in the style of part A's `undo_stack_logging.rs`:
//! - `begin_save` opens `undo-stack-save{scope}` (`INFO`) and logs a `DEBUG` line with
//!   `result = "begun"`.
//! - `saved` opens `undo-stack-save{scope}` and logs a `DEBUG` line with `result = "saved"`.
//! - Neither logs a `WARN` or an `ERROR`. A failed save never calls `saved`, so it logs nothing
//!   here (the document's own `document-save` group reports the failure).
//! - No label, item, title, path, or model content appears in any group, field, line, or
//!   diagnostic record.

mod undo_stack_support;

use gpui::{AnyWindowHandle, Task, TestAppContext, WindowOptions, px, size};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use tracing::Level;
use undo_stack_support::{add, stack};
use yard_shell::{Extension, SaveResult, bind_default_keys, handle_quit, new_shell};
use yard_test::{Trace, capture_logs};

yard_test::install_before_main!();

const LABEL: &str = "private-label-b7e21";
const ITEM: &str = "private-item-3fa90";
const CANARY_TITLE: &str = "private-title-c84d2.list";

fn debug_result(trace: &Trace, group: &yard_test::TraceGroup) -> Option<String> {
    trace
        .lines_in(group)
        .iter()
        .filter(|line| line.level == Level::DEBUG)
        .find_map(|line| line.fields.get("result"))
        .map(|value| value.trim_matches('"').to_owned())
}

fn saves(trace: &Trace) -> Vec<yard_test::TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|group| group.name == "undo-stack-save")
        .collect()
}

#[test]
fn beginning_and_finishing_a_save_each_log_a_group_with_the_scope() {
    let (mut stack, _) = stack();
    add(&mut stack, LABEL, ITEM);
    capture_logs(|trace| {
        let revision = stack.begin_save();
        stack.saved(revision);
        let groups = saves(trace);
        assert_eq!(groups.len(), 2, "one group per step");
        for group in &groups {
            assert_eq!(group.level, Level::INFO);
            assert_eq!(
                group.fields.get("scope").map(|s| s.trim_matches('"')),
                Some("document")
            );
        }
        assert_eq!(debug_result(trace, &groups[0]).as_deref(), Some("begun"));
        assert_eq!(debug_result(trace, &groups[1]).as_deref(), Some("saved"));
        trace.assert_no_errors();
        assert!(trace.warnings().is_empty(), "{:?}", trace.warnings());
    });
}

#[test]
fn a_failed_save_logs_no_saved_line() {
    let (mut stack, _) = stack();
    add(&mut stack, LABEL, ITEM);
    capture_logs(|trace| {
        let _failed = stack.begin_save();
        let groups = saves(trace);
        assert_eq!(groups.len(), 1);
        assert_eq!(debug_result(trace, &groups[0]).as_deref(), Some("begun"));
        trace.assert_no_errors();
    });
}

#[test]
fn no_save_line_carries_a_label_an_item_or_model_content() {
    let (mut stack, _) = stack();
    capture_logs(|trace| {
        add(&mut stack, LABEL, ITEM);
        let revision = stack.begin_save();
        add(&mut stack, LABEL, ITEM);
        stack.saved(revision);
        assert!(!stack.is_saved());
        stack.undo();
        stack.reset();

        let mut everything = String::new();
        for group in trace.groups() {
            everything.push_str(&format!("{group:?}\n"));
        }
        for line in trace.lines() {
            everything.push_str(&format!("{line:?}\n"));
        }
        for record in trace.records() {
            everything.push_str(&format!("{record:?}\n"));
        }
        assert!(!everything.contains(LABEL), "{everything}");
        assert!(!everything.contains(ITEM), "{everything}");
        trace.assert_no_errors();
    });
}

#[test]
fn an_ignored_save_token_logs_result_ignored_without_warnings_or_errors() {
    // Foreign token from stack A given to stack B.
    let (mut stack_a, _) = stack();
    let (mut stack_b, _) = stack();
    add(&mut stack_a, LABEL, ITEM);
    add(&mut stack_b, LABEL, ITEM);
    capture_logs(|trace| {
        let foreign = stack_a.begin_save();
        stack_b.saved(foreign);
        let groups = saves(trace);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[1].level, Level::INFO);
        assert_eq!(
            groups[1].fields.get("scope").map(|s| s.trim_matches('"')),
            Some("document")
        );
        assert_eq!(debug_result(trace, &groups[0]).as_deref(), Some("begun"));
        assert_eq!(debug_result(trace, &groups[1]).as_deref(), Some("ignored"));
        trace.assert_no_errors();
        assert!(trace.warnings().is_empty(), "{:?}", trace.warnings());
    });

    // Stale token from before `replace`.
    let (mut stack, _) = stack();
    add(&mut stack, LABEL, ITEM);
    capture_logs(|trace| {
        let stale = stack.begin_save();
        stack.replace(Default::default());
        stack.saved(stale);
        let groups = saves(trace);
        assert_eq!(groups.len(), 2);
        assert_eq!(debug_result(trace, &groups[0]).as_deref(), Some("begun"));
        assert_eq!(debug_result(trace, &groups[1]).as_deref(), Some("ignored"));
        trace.assert_no_errors();
        assert!(trace.warnings().is_empty(), "{:?}", trace.warnings());
    });
}

#[gpui::test]
fn a_token_from_before_track_logs_result_ignored(cx: &mut TestAppContext) {
    cx.update(|app| {
        yard_settings::init(app);
        yard_i18n::init(app);
        yard_ui::init(app);
        bind_default_keys(app);
        handle_quit(app);
    });
    let notes = cx.update(|app| Extension::new(app, "notes").unwrap());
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
    let doc = AnyWindowHandle::from(window)
        .update(cx, |_, window, app| {
            notes.track_document(window, app, CANARY_TITLE, |_, _| {
                Task::ready(SaveResult::Saved)
            })
        })
        .unwrap();

    let (mut stack, _) = stack();
    add(&mut stack, LABEL, ITEM);
    capture_logs(|trace| {
        let stale = stack.begin_save();
        stack.track(doc.clone());
        stack.saved(stale);
        let groups = saves(trace);
        assert_eq!(groups.len(), 2);
        assert_eq!(debug_result(trace, &groups[0]).as_deref(), Some("begun"));
        assert_eq!(debug_result(trace, &groups[1]).as_deref(), Some("ignored"));
        trace.assert_no_errors();
        assert!(trace.warnings().is_empty(), "{:?}", trace.warnings());
        let dump = format!("{:?}\n{:?}", trace.groups(), trace.lines());
        assert!(!dump.contains(CANARY_TITLE), "{dump}");
    });
}

#[gpui::test]
fn set_dirty_and_set_clean_after_track_log_info_refusal(cx: &mut TestAppContext) {
    cx.update(|app| {
        yard_settings::init(app);
        yard_i18n::init(app);
        yard_ui::init(app);
        bind_default_keys(app);
        handle_quit(app);
    });
    let notes = cx.update(|app| Extension::new(app, "notes").unwrap());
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
    let doc = AnyWindowHandle::from(window)
        .update(cx, |_, window, app| {
            notes.track_document(window, app, CANARY_TITLE, |_, _| {
                Task::ready(SaveResult::Saved)
            })
        })
        .unwrap();

    let (mut stack, _) = stack();
    stack.track(doc.clone());
    cx.update(|app| stack.sync(app));

    capture_logs(|trace| {
        cx.update(|app| {
            let token = doc.set_dirty(app);
            doc.set_clean(app, token);
        });
        let lines = trace.lines();
        assert!(
            lines.iter().any(|line| {
                line.level == Level::INFO
                    && line.message == "document edit refused"
                    && line.fields.get("reason").map(|s| s.trim_matches('"')) == Some("stack-owned")
            }),
            "{lines:?}"
        );
        assert!(
            lines.iter().any(|line| {
                line.level == Level::INFO
                    && line.message == "document clean refused"
                    && line.fields.get("reason").map(|s| s.trim_matches('"')) == Some("stack-owned")
            }),
            "{lines:?}"
        );
        trace.assert_no_errors();
        assert!(trace.warnings().is_empty(), "{:?}", trace.warnings());
        let dump = format!(
            "{:?}\n{:?}\n{:?}",
            trace.groups(),
            trace.lines(),
            trace.records()
        );
        assert!(!dump.contains(CANARY_TITLE), "{dump}");
    });
}

const PATH: &str = "/private/path-9d1f3/secret-file.list";

/// Drives a real Save All on a stack-linked document whose callback "writes" `PATH` and
/// either succeeds or fails; returns every group, line and record the run produced.
fn save_all_dump(succeed: bool, cx: &mut TestAppContext) -> String {
    cx.update(|app| {
        yard_settings::init(app);
        yard_i18n::init(app);
        yard_i18n::set_system_locale_for_tests(app, Some("en"));
        yard_ui::init(app);
        bind_default_keys(app);
        handle_quit(app);
    });
    let notes = cx.update(|app| Extension::new(app, "notes").unwrap());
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
    let (raw, _) = stack();
    let shared = Rc::new(RefCell::new(raw));
    let written: Rc<RefCell<Vec<String>>> = Rc::default();
    let (stack_cb, written_cb, succeed_cb) =
        (shared.clone(), written.clone(), Rc::new(Cell::new(succeed)));
    let doc = AnyWindowHandle::from(window)
        .update(cx, |_, window, app| {
            notes.track_document(window, app, CANARY_TITLE, move |_, cx| {
                let token = stack_cb.borrow_mut().begin_save();
                written_cb.borrow_mut().push(format!("{PATH}:{ITEM}"));
                if !succeed_cb.get() {
                    return Task::ready(SaveResult::Failed);
                }
                let done = stack_cb.clone();
                cx.spawn(async move |cx| {
                    done.borrow_mut().saved(token);
                    cx.update(|app| done.borrow().sync(app));
                    SaveResult::Saved
                })
            })
        })
        .unwrap();
    shared.borrow_mut().track(doc);
    capture_logs(|trace| {
        add(&mut shared.borrow_mut(), LABEL, ITEM);
        cx.update(|app| shared.borrow().sync(app));
        cx.run_until_parked();
        let any = AnyWindowHandle::from(window);
        let mut visual = gpui::VisualTestContext::from_window(any, cx);
        visual.simulate_close();
        visual.run_until_parked();
        assert!(cx.has_pending_prompt());
        cx.simulate_prompt_answer("Save All");
        cx.run_until_parked();
        assert_eq!(written.borrow().len(), 1, "the save callback ran");
        assert_eq!(shared.borrow().is_saved(), succeed);
        format!(
            "{:?}\n{:?}\n{:?}",
            trace.groups(),
            trace.lines(),
            trace.records()
        )
    })
}

#[gpui::test]
fn a_real_save_all_success_logs_no_title_path_label_or_content(cx: &mut TestAppContext) {
    let dump = save_all_dump(true, cx);
    for canary in [CANARY_TITLE, PATH, "secret-file", LABEL, ITEM] {
        assert!(!dump.contains(canary), "{canary} leaked: {dump}");
    }
}

#[gpui::test]
fn a_real_save_all_failure_logs_no_title_path_label_or_content(cx: &mut TestAppContext) {
    let dump = save_all_dump(false, cx);
    for canary in [CANARY_TITLE, PATH, "secret-file", LABEL, ITEM] {
        assert!(!dump.contains(canary), "{canary} leaked: {dump}");
    }
}
