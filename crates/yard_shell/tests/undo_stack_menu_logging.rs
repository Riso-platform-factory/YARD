//! undo-stack (#73) part C logging: menu checks, command execution, and privacy.
//!
//! Assumed logging behavior:
//! - Menu availability and title checks log at `TRACE` only (never `DEBUG`, `INFO`, `WARN`, or
//!   `ERROR`) and never open `undo-stack-undo` or `undo-stack-redo` groups.
//! - Missing localized phrases fall back to plain `"Undo"` / `"Redo"` without logging a `WARN`
//!   or leaking the label key.
//! - Running `yard::Undo` / `yard::Redo` through keys or the Edit menu keeps part A's
//!   `undo-stack-undo{scope}` (`DEBUG` `result = "undone"`) and `undo-stack-redo{scope}`
//!   (`DEBUG` `result = "redone"`) groups.
//! - A target gone before an open Edit menu item is chosen logs no `WARN` or `ERROR`.
//! - No edit label key, localized phrase/title, document title, model content, `TextInput` text,
//!   or `TextArea` text appears in any trace group, trace line, or diagnostic record.

mod undo_stack_support;

use gpui::{
    AnyWindowHandle, App, AppContext, Context, Entity, FocusHandle, Focusable, Global,
    InteractiveElement, IntoElement, Modifiers, OsAction, ParentElement, Render, Styled,
    Subscription, Task, TestAppContext, VisualTestContext, Window, WindowId, div, px, size,
};
use serde_json::json;
use std::{cell::RefCell, collections::HashMap, rc::Rc};
use tracing::Level;
use undo_stack_support::{Doc, FakeClock, add, add_keyed, items};
use yard_shell::{Extension, Redo, SaveResult, Undo, UndoStack};
use yard_test::{TestApp, Trace, TraceGroup, capture_logs, press_key};
use yard_ui::{Menu, TextArea, TextInput};

yard_test::install_before_main!();

#[cfg(target_os = "macos")]
const UNDO_KEY: &str = "cmd-z";
#[cfg(not(target_os = "macos"))]
const UNDO_KEY: &str = "ctrl-z";

#[cfg(target_os = "macos")]
const REDO_KEY: &str = "cmd-shift-z";
#[cfg(not(target_os = "macos"))]
const REDO_KEY: &str = "ctrl-y";

const CANARY_LABEL: &str = "private_label_c73a1";
const CANARY_MISSING_LABEL: &str = "private_missing_label_9e4c";
const CANARY_EN_UNDO: &str = "Undo Secret Phrase 8f2b";
const CANARY_EN_REDO: &str = "Redo Secret Phrase 8f2b";
const CANARY_VI_UNDO: &str = "Hoàn tác Cụm bí mật 8f2b";
const CANARY_VI_REDO: &str = "Làm lại Cụm bí mật 8f2b";
const CANARY_TITLE: &str = "private-title-d41e2.list";
const CANARY_ITEM: &str = "private-item-5b8c3";
const CANARY_INPUT: &str = "private-input-6a9d4";
const CANARY_AREA: &str = "private-area-7c1e5";

const APP_EN: &str = r#"{
  "menu.edit": "Edit",
  "menu.undo": "Undo",
  "menu.redo": "Redo"
}"#;

const APP_VI: &str = r#"{
  "menu.edit": "Sửa",
  "menu.undo": "Hoàn tác",
  "menu.redo": "Làm lại"
}"#;

fn register_app_catalogs(cx: &mut App) {
    yard_i18n::register(cx, "app", "en", APP_EN).unwrap();
    yard_i18n::register(cx, "app", "vi", APP_VI).unwrap();
}

fn test_menus(_product: &yard_product::Product, cx: &App) -> Vec<gpui::Menu> {
    vec![
        gpui::Menu::new(yard_i18n::t(cx, "app.menu.edit")).items(vec![
            gpui::MenuItem::os_action(yard_i18n::t(cx, "app.menu.undo"), Undo, OsAction::Undo),
            gpui::MenuItem::os_action(yard_i18n::t(cx, "app.menu.redo"), Redo, OsAction::Redo),
        ]),
    ]
}

struct LogEditor {
    focus: FocusHandle,
    outside_focus: FocusHandle,
    input: Entity<TextInput>,
    area: Entity<TextArea>,
}

impl Render for LogEditor {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .p_4()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .id("log-editor-scope")
                    .track_focus(&self.focus)
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().w(px(240.)).child(self.input.clone()))
                    .child(div().w(px(240.)).child(self.area.clone())),
            )
            .child(
                div()
                    .id("log-editor-outside")
                    .track_focus(&self.outside_focus)
                    .h(px(24.))
                    .w(px(120.))
                    .child("Outside"),
            )
    }
}

#[derive(Clone)]
struct LogEditors {
    focus: FocusHandle,
    outside_focus: FocusHandle,
    stack: Entity<UndoStack<Doc>>,
    clock: FakeClock,
    binding: Rc<RefCell<Option<Subscription>>>,
    input: Entity<TextInput>,
    area: Entity<TextArea>,
    ext: Extension,
}

#[derive(Default)]
struct LogHarnessState {
    windows: HashMap<WindowId, LogEditors>,
}

impl Global for LogHarnessState {}

fn notes_init(cx: &mut App, ext: &Extension) {
    let en = json!({
        format!("{CANARY_LABEL}.undo"): CANARY_EN_UNDO,
        format!("{CANARY_LABEL}.redo"): CANARY_EN_REDO,
    })
    .to_string();
    let vi = json!({
        format!("{CANARY_LABEL}.undo"): CANARY_VI_UNDO,
        format!("{CANARY_LABEL}.redo"): CANARY_VI_REDO,
    })
    .to_string();
    ext.register_strings(cx, "en", &en).unwrap();
    ext.register_strings(cx, "vi", &vi).unwrap();

    let extension = ext.clone();
    ext.register(cx, "notes.log_editor", &[], move |_, _, window, cx| {
        let focus = cx.focus_handle().tab_stop(true);
        let outside_focus = cx.focus_handle().tab_stop(true);
        let clock = FakeClock::default();
        let stack = cx.new(|_| UndoStack::with_clock("document", Doc::default(), clock.reader()));
        let binding = Rc::new(RefCell::new(Some(
            extension.bind_undo_target(window, cx, &focus, &stack),
        )));
        let input = cx.new(|cx| TextInput::new(window, cx));
        let area = cx.new(|cx| TextArea::new(window, cx));

        let view = cx.new(|cx| {
            cx.observe(&stack, |_, _, cx| cx.notify()).detach();
            LogEditor {
                focus: focus.clone(),
                outside_focus: outside_focus.clone(),
                input: input.clone(),
                area: area.clone(),
            }
        });
        cx.default_global::<LogHarnessState>().windows.insert(
            window.window_handle().window_id(),
            LogEditors {
                focus,
                outside_focus,
                stack,
                clock,
                binding,
                input,
                area,
                ext: extension.clone(),
            },
        );
        view.into()
    });
    ext.place_root(cx, "notes-log-root", "notes.log_editor");
}

fn boot(cx: &mut TestAppContext) -> (TestApp, VisualTestContext, LogEditors) {
    cx.update(register_app_catalogs);
    let app = TestApp::builder()
        .extension("notes", notes_init)
        .menus(test_menus)
        .settings(json!({}))
        .boot(cx);
    #[cfg(target_os = "macos")]
    cx.update(|cx| yard_shell::force_menu_bar(cx, true));
    let handle: AnyWindowHandle = app.window().into();
    cx.simulate_window_resize(handle, size(px(1000.), px(640.)));
    let mut visual = app.visual(cx);
    visual.update(|window, _| window.activate_window());
    draw(&mut visual);
    let editors = cx.read(|cx| {
        cx.global::<LogHarnessState>()
            .windows
            .get(&handle.window_id())
            .cloned()
            .expect("log editor mounted")
    });
    (app, visual, editors)
}

fn draw(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    for _ in 0..2 {
        visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();
    }
}

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let at = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} was not drawn"))
        .center();
    visual.simulate_click(at, Modifiers::default());
    draw(visual);
}

fn focus(visual: &mut VisualTestContext, handle: &FocusHandle) {
    visual.update(|window, cx| handle.focus(window, cx));
    draw(visual);
}

fn open_and_close_edit_menu(visual: &mut VisualTestContext) {
    click(visual, "app-menu-0");
    let (_, _, rows) = visual.update(|window, cx| {
        Menu::a11y_nodes(window, cx).expect("open Edit menu accessibility nodes")
    });
    assert!(rows.len() >= 2);
    press_key(visual, "escape");
    draw(visual);
    // The first Escape returns to the bar. The second returns to the editor.
    press_key(visual, "escape");
    draw(visual);
}

fn groups_named(trace: &Trace, name: &str) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|group| group.name == name)
        .collect()
}

fn debug_result(trace: &Trace, group: &TraceGroup) -> Option<String> {
    trace
        .lines_in(group)
        .iter()
        .filter(|line| line.level == Level::DEBUG)
        .find_map(|line| line.fields.get("result"))
        .map(|value| value.trim_matches('"').to_owned())
}

fn field(trace: &Trace, group: &TraceGroup, name: &str) -> Option<String> {
    group
        .fields
        .get(name)
        .map(|value| value.trim_matches('"').to_owned())
        .or_else(|| {
            trace
                .lines_in(group)
                .iter()
                .find_map(|line| line.fields.get(name))
                .map(|value| value.trim_matches('"').to_owned())
        })
}

fn dump_trace(trace: &Trace) -> String {
    let mut dump = String::new();
    for group in trace.groups() {
        dump.push_str(&format!(
            "GROUP {} {} {:?}\n",
            group.name, group.target, group.fields
        ));
    }
    for line in trace.lines() {
        dump.push_str(&format!(
            "LINE {:?} {} {} {:?}\n",
            line.level, line.target, line.message, line.fields
        ));
    }
    for record in trace.records() {
        dump.push_str(&format!(
            "RECORD {:?} {} {}\n",
            record.level, record.target, record.message
        ));
    }
    dump
}

#[gpui::test]
fn menu_checks_and_availability_log_at_trace_only_without_undo_groups(cx: &mut TestAppContext) {
    let (_app, mut visual, editors) = boot(cx);

    // Prepare edits (one translated, one missing phrase) before capturing menu checks.
    visual.update(|_, cx| {
        editors.stack.update(cx, |stack, cx| {
            add(stack, CANARY_LABEL, CANARY_ITEM);
            add(stack, CANARY_MISSING_LABEL, CANARY_ITEM);
            cx.notify();
        });
    });
    draw(&mut visual);

    capture_logs(|trace| {
        // 1. Bound stack with missing phrase.
        focus(&mut visual, &editors.focus);
        let avail = visual.update(|window, cx| {
            (
                window.is_action_available(&Undo, cx),
                window.is_action_available(&Redo, cx),
            )
        });
        assert_eq!(avail, (true, false));
        open_and_close_edit_menu(&mut visual);

        // 2. Empty TextInput inside bound stack.
        let input_focus = editors
            .input
            .read_with(&visual, |input, cx| input.focus_handle(cx));
        focus(&mut visual, &input_focus);
        assert_eq!(
            visual.update(|window, cx| (
                window.is_action_available(&Undo, cx),
                window.is_action_available(&Redo, cx),
            )),
            (false, false)
        );
        open_and_close_edit_menu(&mut visual);

        // 3. Empty TextArea inside bound stack.
        let area_focus = editors
            .area
            .read_with(&visual, |area, cx| area.focus_handle(cx));
        focus(&mut visual, &area_focus);
        open_and_close_edit_menu(&mut visual);

        // 4. Outside any bound stack.
        focus(&mut visual, &editors.outside_focus);
        open_and_close_edit_menu(&mut visual);

        assert!(
            groups_named(trace, "undo-stack-undo").is_empty(),
            "menu checks must not open undo-stack-undo"
        );
        assert!(
            groups_named(trace, "undo-stack-redo").is_empty(),
            "menu checks must not open undo-stack-redo"
        );
        for line in trace.lines() {
            if line.target.contains("undo_stack") {
                assert_eq!(
                    line.level,
                    Level::TRACE,
                    "undo-stack menu check line must be TRACE only: {line:?}"
                );
            }
        }
        trace.assert_no_errors();
        assert!(
            trace.warnings().is_empty(),
            "menu checks (including missing phrase fallback) must emit no warnings: {:?}",
            trace.warnings()
        );
        assert!(
            trace
                .records()
                .iter()
                .all(|record| record.level > log::Level::Warn),
            "no diagnostic WARN/ERROR records during menu checks: {:?}",
            trace.records()
        );
    });
}

#[gpui::test]
fn undo_and_redo_through_keys_and_edit_menu_keep_part_a_groups(cx: &mut TestAppContext) {
    let (_app, mut visual, editors) = boot(cx);
    focus(&mut visual, &editors.focus);
    visual.update(|_, cx| {
        editors.stack.update(cx, |stack, cx| {
            add(stack, CANARY_LABEL, "one");
            add(stack, CANARY_LABEL, "two");
            cx.notify();
        });
    });
    draw(&mut visual);

    capture_logs(|trace| {
        // Keyboard Undo -> part A `undo-stack-undo{scope="document"}` with `result="undone"`.
        press_key(&mut visual, UNDO_KEY);
        draw(&mut visual);

        // Drawn Edit menu Redo -> part A `undo-stack-redo{scope="document"}` with `result="redone"`.
        click(&mut visual, "app-menu-0");
        click(&mut visual, "menu-row-1");

        // Drawn Edit menu Undo -> second `undo-stack-undo`.
        click(&mut visual, "app-menu-0");
        click(&mut visual, "menu-row-0");

        // Keyboard Redo -> second `undo-stack-redo`.
        press_key(&mut visual, REDO_KEY);
        draw(&mut visual);

        let undos = groups_named(trace, "undo-stack-undo");
        assert_eq!(undos.len(), 2, "expected 2 undo groups: {undos:?}");
        for group in &undos {
            assert_eq!(group.level, Level::INFO);
            assert_eq!(
                group.fields.get("scope").map(|s| s.trim_matches('"')),
                Some("document")
            );
            assert_eq!(debug_result(trace, group).as_deref(), Some("undone"));
            assert_eq!(field(trace, group, "entries").as_deref(), Some("1"));
        }

        let redos = groups_named(trace, "undo-stack-redo");
        assert_eq!(redos.len(), 2, "expected 2 redo groups: {redos:?}");
        for group in &redos {
            assert_eq!(group.level, Level::INFO);
            assert_eq!(
                group.fields.get("scope").map(|s| s.trim_matches('"')),
                Some("document")
            );
            assert_eq!(debug_result(trace, group).as_deref(), Some("redone"));
            assert_eq!(field(trace, group, "entries").as_deref(), Some("2"));
        }

        // Vanished target before choosing an open Edit menu item logs no warnings or errors.
        click(&mut visual, "app-menu-0");
        editors.binding.borrow_mut().take();
        visual.run_until_parked();
        click(&mut visual, "menu-row-0");

        trace.assert_no_errors();
        assert!(trace.warnings().is_empty(), "{:?}", trace.warnings());
    });
}

#[gpui::test]
fn no_label_phrase_title_or_content_appears_in_any_menu_or_command_log(cx: &mut TestAppContext) {
    let (app, mut visual, editors) = boot(cx);

    visual.update(|window, cx| {
        let doc = editors
            .ext
            .track_document(window, cx, CANARY_TITLE, |_, _| {
                Task::ready(SaveResult::Saved)
            });
        editors.stack.update(cx, |stack, cx| {
            stack.track(doc);
            stack.sync(cx);
        });
    });
    draw(&mut visual);

    capture_logs(|trace| {
        // Bound stack edits (translated label + missing label), menu open in English, undo, redo.
        focus(&mut visual, &editors.focus);
        visual.update(|_, cx| {
            editors.stack.update(cx, |stack, cx| {
                add(stack, CANARY_LABEL, CANARY_ITEM);
                stack.sync(cx);
                cx.notify();
            });
        });
        draw(&mut visual);
        open_and_close_edit_menu(&mut visual);
        press_key(&mut visual, UNDO_KEY);
        draw(&mut visual);
        open_and_close_edit_menu(&mut visual);
        click(&mut visual, "app-menu-0");
        click(&mut visual, "menu-row-1");

        // Switch to Vietnamese and open Edit menu again.
        app.write_settings(cx, json!({ "language": { "locale": "vi" } }));
        draw(&mut visual);
        focus(&mut visual, &editors.focus);
        open_and_close_edit_menu(&mut visual);

        // Missing label fallback in Vietnamese.
        visual.update(|_, cx| {
            editors.stack.update(cx, |stack, cx| {
                add(stack, CANARY_MISSING_LABEL, CANARY_ITEM);
                stack.sync(cx);
                cx.notify();
            });
        });
        draw(&mut visual);
        open_and_close_edit_menu(&mut visual);
        press_key(&mut visual, UNDO_KEY);
        draw(&mut visual);

        // TextInput with private content through Edit menu and keys.
        let input_focus = editors
            .input
            .read_with(&visual, |input, cx| input.focus_handle(cx));
        focus(&mut visual, &input_focus);
        visual.simulate_input(CANARY_INPUT);
        draw(&mut visual);
        click(&mut visual, "app-menu-0");
        click(&mut visual, "menu-row-0");
        press_key(&mut visual, REDO_KEY);
        draw(&mut visual);

        // TextArea with private content through Edit menu and keys.
        let area_focus = editors
            .area
            .read_with(&visual, |area, cx| area.focus_handle(cx));
        focus(&mut visual, &area_focus);
        visual.simulate_input(CANARY_AREA);
        draw(&mut visual);
        press_key(&mut visual, UNDO_KEY);
        draw(&mut visual);
        click(&mut visual, "app-menu-0");
        click(&mut visual, "menu-row-1");

        // Target gone before choosing Edit -> Undo.
        focus(&mut visual, &editors.focus);
        click(&mut visual, "app-menu-0");
        editors.binding.borrow_mut().take();
        visual.run_until_parked();
        click(&mut visual, "menu-row-0");

        let dump = dump_trace(trace);
        assert!(dump.contains("undo-stack-undo"), "{dump}");
        assert!(dump.contains("undo-stack-redo"), "{dump}");
        for canary in [
            CANARY_LABEL,
            CANARY_MISSING_LABEL,
            CANARY_EN_UNDO,
            CANARY_EN_REDO,
            CANARY_VI_UNDO,
            CANARY_VI_REDO,
            CANARY_TITLE,
            CANARY_ITEM,
            CANARY_INPUT,
            CANARY_AREA,
            "private",
            "8f2b",
        ] {
            assert!(!dump.contains(canary), "`{canary}` leaked:\n{dump}");
        }
        trace.assert_no_errors();
        assert!(trace.warnings().is_empty(), "{:?}", trace.warnings());
    });
}

#[gpui::test]
fn empty_redo_key_breaks_open_group_without_logging_redone(cx: &mut TestAppContext) {
    let (_app, mut visual, editors) = boot(cx);
    focus(&mut visual, &editors.focus);

    visual.update(|_, cx| {
        editors.stack.update(cx, |stack, cx| {
            add_keyed(stack, CANARY_LABEL, 7, "first");
            cx.notify();
        });
    });
    draw(&mut visual);
    editors.clock.advance_ms(100);

    capture_logs(|trace| {
        press_key(&mut visual, REDO_KEY);
        draw(&mut visual);

        for group in groups_named(trace, "undo-stack-redo") {
            assert_ne!(
                debug_result(trace, &group).as_deref(),
                Some("redone"),
                "empty Redo key must not log a successful redo: {}",
                dump_trace(trace)
            );
            assert_eq!(
                debug_result(trace, &group).as_deref(),
                Some("nothing"),
                "empty Redo key logs result=nothing if a redo span opens"
            );
        }
        trace.assert_no_errors();
        assert!(trace.warnings().is_empty(), "{:?}", trace.warnings());
    });

    editors.clock.advance_ms(100);
    visual.update(|_, cx| {
        editors.stack.update(cx, |stack, cx| {
            add_keyed(stack, CANARY_LABEL, 7, "second");
            cx.notify();
        });
    });
    draw(&mut visual);

    press_key(&mut visual, UNDO_KEY);
    draw(&mut visual);
    let remaining: Vec<String> = editors.stack.read_with(&visual, |stack, _| {
        items(stack).into_iter().map(str::to_owned).collect()
    });
    assert_eq!(
        remaining,
        ["first"],
        "empty Redo key broke the open group so one Undo removes only the second edit"
    );
}
