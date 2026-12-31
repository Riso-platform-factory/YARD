// Alone in this binary: captures tracing output and installs a diagnostic
// logger, which would race with any other test reaching the same log lines.
// Run this target in a fresh process for each repetition.
// Note: `yard_ui` sits below `yard_test` in the workspace dependency graph
// (`stages.rs` forbids cyclic workspace/dev features), so this test captures
// tracing and diagnostics directly with `tracing::subscriber::with_default`
// and a single serialized binary lock, matching `virtual_list_logging.rs`.

#[path = "support/virtual_list.rs"]
mod base;
#[path = "support/virtual_list_interaction.rs"]
mod interaction;

use base::{draw_once, open, open_list};
use gpui::{
    AppContext, ElementId, Entity, FocusHandle, Focusable, InteractiveElement, IntoElement,
    KeyBinding, ParentElement, Render, StyleRefinement, Styled, TestAppContext, VisualTestContext,
    Window, div, px, size,
};
use interaction::{click_selector, draw, focus_list, is_list_focused, press_key};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
    sync::{Arc, Mutex},
};
use tracing::{
    Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
    subscriber::Interest,
};
use yard_ui::{Button, Label, Reveal, Space, VirtualList, VirtualListRow, h_flex, v_flex};

gpui::actions!(virtual_list_row_controls_log_test, [NextStop, PreviousStop]);

type RowIds = Rc<RefCell<Vec<u64>>>;
type TraceArc = Arc<Mutex<Capture>>;
type RenderCounter = Rc<Cell<usize>>;
type SharedFlag = Rc<Cell<bool>>;
type RecordedActions = Rc<RefCell<Vec<String>>>;

#[derive(Debug, Default)]
struct Fields(BTreeMap<String, String>);

impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.record_str(field, &format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }
}

#[derive(Debug)]
struct Group {
    id: u64,
    name: &'static str,
    target: &'static str,
    level: Level,
    fields: Fields,
}

#[derive(Debug)]
struct Line {
    group: Option<u64>,
    level: Level,
    target: &'static str,
    fields: Fields,
}

#[derive(Default, Debug)]
struct Capture {
    groups: Vec<Group>,
    entered: Vec<u64>,
    lines: Vec<Line>,
}

#[derive(Debug, PartialEq, Eq)]
struct ControlRecord {
    level: Level,
    index: Option<String>,
    detail: Option<String>,
    fields: BTreeMap<String, String>,
}

impl Capture {
    /// Collects `virtual-list-control-focus` or `virtual-list-control-leave` records
    /// emitted either as a tracing span (group) or as a tracing event.
    fn control_records(&self, name: &str, detail_key: &str) -> Vec<ControlRecord> {
        let mut out = Vec::new();
        for group in &self.groups {
            if group.name == name {
                let has_warn_or_error = self.lines.iter().any(|line| {
                    line.group == Some(group.id) && matches!(line.level, Level::WARN | Level::ERROR)
                });
                assert!(
                    !has_warn_or_error,
                    "group {name} must not emit WARN or ERROR: {group:?}"
                );
                let index = group
                    .fields
                    .0
                    .get("index")
                    .map(|value| value.trim_matches('"').to_owned());
                let detail = group
                    .fields
                    .0
                    .get(detail_key)
                    .map(|value| value.trim_matches('"').to_owned());
                out.push(ControlRecord {
                    level: group.level,
                    index,
                    detail,
                    fields: group.fields.0.clone(),
                });
            }
        }
        if !out.is_empty() {
            return out;
        }
        for line in &self.lines {
            if line
                .fields
                .0
                .get("message")
                .is_some_and(|message| message.trim_matches('"') == name)
            {
                let mut fields = line.fields.0.clone();
                fields.remove("message");
                let index = fields
                    .get("index")
                    .map(|value| value.trim_matches('"').to_owned());
                let detail = fields
                    .get(detail_key)
                    .map(|value| value.trim_matches('"').to_owned());
                out.push(ControlRecord {
                    level: line.level,
                    index,
                    detail,
                    fields,
                });
            }
        }
        out
    }
}

#[derive(Clone, Default)]
struct Trace(TraceArc);

impl Subscriber for Trace {
    fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
        Interest::sometimes()
    }

    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &Attributes<'_>) -> Id {
        let mut capture = self.0.lock().unwrap();
        let mut fields = Fields::default();
        attributes.record(&mut fields);
        let id = capture.groups.len() as u64 + 1;
        capture.groups.push(Group {
            id,
            name: attributes.metadata().name(),
            target: attributes.metadata().target(),
            level: *attributes.metadata().level(),
            fields,
        });
        Id::from_u64(id)
    }

    fn record(&self, span: &Id, values: &Record<'_>) {
        values.record(&mut self.0.lock().unwrap().groups[span.into_u64() as usize - 1].fields);
    }

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut capture = self.0.lock().unwrap();
        let mut fields = Fields::default();
        event.record(&mut fields);
        let group = event
            .parent()
            .map(Id::into_u64)
            .or_else(|| capture.entered.last().copied());
        capture.lines.push(Line {
            group,
            level: *event.metadata().level(),
            target: event.metadata().target(),
            fields,
        });
    }

    fn enter(&self, span: &Id) {
        self.0.lock().unwrap().entered.push(span.into_u64());
    }

    fn exit(&self, span: &Id) {
        assert_eq!(self.0.lock().unwrap().entered.pop(), Some(span.into_u64()));
    }
}

static TRACE_LOCK: Mutex<()> = Mutex::new(());
static DIAGNOSTICS: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&DiagnosticLogger).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

struct DiagnosticLogger;

impl log::Log for DiagnosticLogger {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        DIAGNOSTICS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(format!(
                "{} {} {}",
                record.level(),
                record.target(),
                record.args()
            ));
    }

    fn flush(&self) {}
}

fn init_diagnostics() {
    DIAGNOSTICS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
}

fn snapshot_diagnostics() -> Vec<String> {
    DIAGNOSTICS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

fn count_diag_warns(records: &[String]) -> usize {
    records
        .iter()
        .filter(|record| record.starts_with("WARN ") && record.contains("yard_ui"))
        .count()
}

fn count_trace_warns_since(trace: &Trace, start: usize) -> usize {
    trace.0.lock().unwrap().lines[start..]
        .iter()
        .filter(|line| line.target.contains("virtual_list") && line.level == Level::WARN)
        .count()
}

struct LogHost {
    visual: VisualTestContext,
    after: FocusHandle,
}

fn open_host_with_after(
    cx: &mut TestAppContext,
    list: Entity<VirtualList>,
    width: f32,
    height: f32,
) -> LogHost {
    let (before, after) = cx.update(|cx| {
        cx.bind_keys([
            KeyBinding::new("tab", NextStop, Some("LogHost")),
            KeyBinding::new("shift-tab", PreviousStop, Some("LogHost")),
        ]);
        (
            cx.focus_handle().tab_stop(true),
            cx.focus_handle().tab_stop(true),
        )
    });
    let after_for_view = after.clone();
    let visual = open(cx, width + 40., height + 100., move |_, cx| {
        v_flex()
            .size_full()
            .gap(Space::S8.rems(cx))
            .key_context("LogHost")
            .on_action(|_: &NextStop, window, cx| window.focus_next(cx))
            .on_action(|_: &PreviousStop, window, cx| window.focus_prev(cx))
            .child(
                Button::new("log-host-before", "Before")
                    .with_focus_handle(before.clone())
                    .on_click(|_, _| {}),
            )
            .child(
                div()
                    .debug_selector(|| "LIST".into())
                    .w(px(width))
                    .h(px(height))
                    .child(list.clone()),
            )
            .child(
                Button::new("log-host-after", "After")
                    .with_focus_handle(after_for_view.clone())
                    .on_click(|_, _| {}),
            )
            .into_any_element()
    });
    LogHost { visual, after }
}

fn open_host(
    cx: &mut TestAppContext,
    list: Entity<VirtualList>,
    width: f32,
    height: f32,
) -> VisualTestContext {
    open_host_with_after(cx, list, width, height).visual
}

#[gpui::test]
fn virtual_list_row_controls_focus_and_leave_logging_with_no_leaks(cx: &mut TestAppContext) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    const SECRET_LIST_ID: &str = "secret-vlist-ctrl-list-id";
    const SECRET_LIST_NAME: &str = "secret-vlist-ctrl-list-name";
    const SECRET_ROW_ID: &str = "secret-vlist-ctrl-row-id";
    const SECRET_ROW_LABEL: &str = "secret-vlist-ctrl-row-label";
    const SECRET_ROW_TEXT: &str = "secret-vlist-ctrl-row-text";
    const SECRET_CTRL_ID: &str = "secret-vlist-ctrl-control-id";
    const SECRET_CTRL_LABEL: &str = "secret-vlist-ctrl-control-label";

    let trace = Trace::default();
    init_diagnostics();

    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();
        let row_ids: RowIds = Rc::new(RefCell::new((0..120u64).collect()));
        let show_second = Rc::new(Cell::new(true));
        let list = cx.update(|cx| {
            yard_ui::init(cx);
            let ids_for_id = row_ids.clone();
            let ids_for_render = row_ids.clone();
            let second_flag = show_second.clone();
            cx.new(|cx| {
                VirtualList::new(
                    SECRET_LIST_ID,
                    SECRET_LIST_NAME,
                    120,
                    move |index, _| {
                        let id = ids_for_id.borrow()[index];
                        ElementId::Name(format!("{SECRET_ROW_ID}-{id}").into())
                    },
                    move |index, _, _, cx| {
                        let id = ids_for_render.borrow()[index];
                        let mut controls = h_flex()
                            .w_full()
                            .p(Space::S6.rems(cx))
                            .gap(Space::S8.rems(cx))
                            .child(Label::new(format!("{SECRET_ROW_TEXT} {id}")))
                            .child(
                                div().debug_selector(move || format!("LOG-A/{id}")).child(
                                    Button::new(
                                        ElementId::Name(format!("{SECRET_CTRL_ID}-a-{id}").into()),
                                        format!("{SECRET_CTRL_LABEL} A {id}"),
                                    )
                                    .on_click(|_, _| {}),
                                ),
                            );
                        if second_flag.get() {
                            controls = controls.child(
                                div().debug_selector(move || format!("LOG-B/{id}")).child(
                                    Button::new(
                                        ElementId::Name(format!("{SECRET_CTRL_ID}-b-{id}").into()),
                                        format!("{SECRET_CTRL_LABEL} B {id}"),
                                    )
                                    .on_click(|_, _| {}),
                                ),
                            );
                        }
                        VirtualListRow::new(controls).aria_label(format!("{SECRET_ROW_LABEL} {id}"))
                    },
                    cx,
                )
            })
        });

        let mut visual = open_host(cx, list.clone(), 480., 320.);
        draw(&mut visual);
        focus_list(&mut visual, &list);

        // 1. via = "tab" (entering first control, then moving to second control)
        press_key(&mut visual, "tab");
        press_key(&mut visual, "tab");

        // 2. via = "shift-tab" (moving back to first control)
        press_key(&mut visual, "shift-tab");

        // 3. reason = "escape" (returning focus to the list on row 0)
        press_key(&mut visual, "escape");

        // 4. via = "click" (clicking control on row 2)
        click_selector(&mut visual, "LOG-A/2");

        // 5. reason = "arrow" (down from row 2 -> moves to row 3; then up from row 3 -> moves to row 2)
        press_key(&mut visual, "down");
        press_key(&mut visual, "tab");
        press_key(&mut visual, "up");

        // 6. reason = "removed" (remove row 2 while its control has focus)
        press_key(&mut visual, "tab");
        row_ids.borrow_mut().remove(2);
        visual.update(|_, cx| list.update(cx, |list, cx| list.splice(2..3, 0, cx).unwrap()));
        draw(&mut visual);

        // 7. reason = "scrolled-away" (scroll row 0 far out of built range while its control has focus)
        press_key(&mut visual, "home");
        press_key(&mut visual, "tab");
        visual.update(|_, cx| list.update(cx, |list, cx| list.scroll_to_item(90, cx)));
        draw(&mut visual);
        assert!(
            !visual.read(|cx| list.read(cx).built_range().contains(&0)),
            "row 0 must leave the built range to trigger scrolled-away"
        );

        // 8. reason = "gone" (tab brings row 0 back into view, move to second control, then drop it)
        press_key(&mut visual, "tab");
        press_key(&mut visual, "tab");
        show_second.set(false);
        visual.update(|_, cx| list.update(cx, |list, cx| list.remeasure_item(0, cx)));
        draw(&mut visual);
    });

    let capture = trace.0.lock().unwrap();
    let diagnostics = snapshot_diagnostics();

    // Verify virtual-list-control-focus{index, via} at DEBUG.
    let focus_records = capture.control_records("virtual-list-control-focus", "via");
    let expected_focus = [
        ("0", "tab"),
        ("0", "tab"),
        ("0", "shift-tab"),
        ("2", "click"),
        ("3", "tab"),
        ("2", "tab"),
        ("0", "tab"),
        ("0", "tab"),
        ("0", "tab"),
    ];
    assert_eq!(
        focus_records.len(),
        expected_focus.len(),
        "unexpected virtual-list-control-focus count: {focus_records:#?}"
    );
    for (record, (expected_index, expected_via)) in focus_records.iter().zip(expected_focus) {
        assert_eq!(
            record.level,
            Level::DEBUG,
            "virtual-list-control-focus must log at DEBUG: {record:?}"
        );
        assert_eq!(
            record.index.as_deref(),
            Some(expected_index),
            "unexpected index in virtual-list-control-focus: {record:?}"
        );
        assert_eq!(
            record.detail.as_deref(),
            Some(expected_via),
            "unexpected via in virtual-list-control-focus: {record:?}"
        );
        assert_eq!(
            record.fields.len(),
            2,
            "virtual-list-control-focus must carry only index and via: {record:?}"
        );
    }

    // Verify virtual-list-control-leave{index, reason} at DEBUG.
    let leave_records = capture.control_records("virtual-list-control-leave", "reason");
    let expected_leave = [
        ("0", "escape"),
        ("2", "arrow"),
        ("3", "arrow"),
        ("2", "removed"),
        ("0", "scrolled-away"),
        ("0", "gone"),
    ];
    assert_eq!(
        leave_records.len(),
        expected_leave.len(),
        "unexpected virtual-list-control-leave count: {leave_records:#?}"
    );
    for (record, (expected_index, expected_reason)) in leave_records.iter().zip(expected_leave) {
        assert_eq!(
            record.level,
            Level::DEBUG,
            "virtual-list-control-leave must log at DEBUG: {record:?}"
        );
        assert_eq!(
            record.index.as_deref(),
            Some(expected_index),
            "unexpected index in virtual-list-control-leave: {record:?}"
        );
        assert_eq!(
            record.detail.as_deref(),
            Some(expected_reason),
            "unexpected reason in virtual-list-control-leave: {record:?}"
        );
        assert_eq!(
            record.fields.len(),
            2,
            "virtual-list-control-leave must carry only index and reason: {record:?}"
        );
    }

    // No ERROR events in tracing or diagnostics.
    let yard_errors: Vec<_> = capture
        .lines
        .iter()
        .filter(|line| line.target.starts_with("yard_ui") && line.level == Level::ERROR)
        .collect();
    assert!(yard_errors.is_empty(), "unexpected ERRORs: {yard_errors:?}");
    assert!(
        diagnostics
            .iter()
            .all(|record| !(record.starts_with("ERROR ") && record.contains("yard_ui"))),
        "unexpected diagnostic ERRORs: {diagnostics:?}"
    );

    // No control id, label, row id, or row text in any virtual_list line or diagnostic record.
    let vlist_serialized = format!(
        "{:?}\n{:?}\n{:?}",
        capture
            .groups
            .iter()
            .filter(|group| {
                group.target.contains("virtual_list") || group.name.starts_with("virtual-list")
            })
            .collect::<Vec<_>>(),
        capture
            .lines
            .iter()
            .filter(|line| line.target.contains("virtual_list"))
            .collect::<Vec<_>>(),
        diagnostics
            .iter()
            .filter(|record| record.contains("virtual_list"))
            .collect::<Vec<_>>(),
    );
    for secret in [
        SECRET_LIST_ID,
        SECRET_LIST_NAME,
        SECRET_ROW_ID,
        SECRET_ROW_LABEL,
        SECRET_ROW_TEXT,
        SECRET_CTRL_ID,
        SECRET_CTRL_LABEL,
    ] {
        assert!(
            !vlist_serialized.contains(secret),
            "virtual_list logs leaked {secret:?}: {vlist_serialized}"
        );
    }

    // Row text, row labels, and control labels must not appear anywhere across any target.
    let all_serialized = format!("{capture:?}\n{diagnostics:?}");
    for secret in [SECRET_ROW_LABEL, SECRET_ROW_TEXT, SECRET_CTRL_LABEL] {
        assert!(
            !all_serialized.contains(secret),
            "logs leaked {secret:?}: {all_serialized}"
        );
    }
}

#[gpui::test]
fn duplicate_control_ids_log_one_diagnostic_warn_per_list_and_at_most_one_trace_warn_per_frame_without_id(
    cx: &mut TestAppContext,
) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    const SECRET_DUP_SAME_ROW: &str = "secret-dup-ctrl-same-row-id";
    const SECRET_DUP_CROSS_ROW: &str = "secret-dup-ctrl-cross-row-id";
    const SECRET_CTRL_LABEL: &str = "Secret Duplicate Control Label";
    const SECRET_ROW_TEXT: &str = "Secret Duplicate Control Row Text";

    let trace = Trace::default();
    init_diagnostics();

    let count_trace_warns_since = |start: usize| count_trace_warns_since(&trace, start);

    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();

        // 1. List A: two controls in the same row share one id across multiple redraws.
        let mut app_a = cx.new_app();
        let list_a = app_a.update(|cx| {
            yard_ui::init(cx);
            cx.new(|cx| {
                VirtualList::new(
                    "dup-ctrl-same-row-list",
                    "Duplicate same-row controls",
                    4,
                    |index, _| ElementId::Integer(index as u64),
                    |index, _, _, cx| {
                        let content = if index == 0 {
                            h_flex()
                                .debug_selector(|| "DUP-SAME-ROW".into())
                                .w_full()
                                .p(Space::S6.rems(cx))
                                .gap(Space::S8.rems(cx))
                                .child(Label::new(SECRET_ROW_TEXT))
                                .child(
                                    div().debug_selector(|| "DUP-SAME-1".into()).child(
                                        Button::new(SECRET_DUP_SAME_ROW, SECRET_CTRL_LABEL)
                                            .on_click(|_, _| {}),
                                    ),
                                )
                                .child(
                                    div().debug_selector(|| "DUP-SAME-2".into()).child(
                                        Button::new(SECRET_DUP_SAME_ROW, SECRET_CTRL_LABEL)
                                            .on_click(|_, _| {}),
                                    ),
                                )
                                .into_any_element()
                        } else {
                            div()
                                .w_full()
                                .p(Space::S6.rems(cx))
                                .child(Label::new(format!("Row {index}")))
                                .into_any_element()
                        };
                        VirtualListRow::new(content)
                    },
                    cx,
                )
            })
        });

        let start = trace.0.lock().unwrap().lines.len();
        let mut visual_a = open_list(&mut app_a, list_a, 420., 220.);
        let mut total_warns_a = count_trace_warns_since(start);
        assert!(
            total_warns_a <= 1,
            "opening frame with duplicate control ids must emit at most one trace WARN: got {total_warns_a}"
        );
        for frame in 1..=3 {
            let start = trace.0.lock().unwrap().lines.len();
            draw_once(&mut visual_a);
            let warns = count_trace_warns_since(start);
            assert!(
                warns <= 1,
                "redraw frame {frame} with duplicate control ids must emit at most one trace WARN: got {warns}"
            );
            total_warns_a += warns;
        }
        assert!(
            total_warns_a >= 1,
            "same-row duplicate control ids must emit at least one lifecycle trace WARN"
        );
        assert!(
            visual_a.debug_bounds("DUP-SAME-1").is_some()
                && visual_a.debug_bounds("DUP-SAME-2").is_some(),
            "list with same-row duplicate control ids must keep drawing both controls"
        );
        let diag_a = snapshot_diagnostics();
        assert_eq!(
            count_diag_warns(&diag_a),
            1,
            "same-row duplicate control ids across multiple redraws must log exactly one diagnostic WARN: {diag_a:?}"
        );

        // 2. List B: two controls in different built rows share one id across multiple redraws.
        let mut app_b = cx.new_app();
        let list_b = app_b.update(|cx| {
            yard_ui::init(cx);
            cx.new(|cx| {
                VirtualList::new(
                    "dup-ctrl-cross-row-list",
                    "Duplicate cross-row controls",
                    4,
                    |index, _| ElementId::Integer(index as u64),
                    |index, _, _, cx| {
                        let content = if index == 0 || index == 2 {
                            h_flex()
                                .w_full()
                                .p(Space::S6.rems(cx))
                                .gap(Space::S8.rems(cx))
                                .child(Label::new(format!("{SECRET_ROW_TEXT} {index}")))
                                .child(
                                    div()
                                        .debug_selector(move || format!("DUP-CROSS-{index}"))
                                        .child(
                                            Button::new(SECRET_DUP_CROSS_ROW, SECRET_CTRL_LABEL)
                                                .on_click(|_, _| {}),
                                        ),
                                )
                                .into_any_element()
                        } else {
                            div()
                                .w_full()
                                .p(Space::S6.rems(cx))
                                .child(Label::new(format!("Row {index}")))
                                .into_any_element()
                        };
                        VirtualListRow::new(content)
                    },
                    cx,
                )
            })
        });

        let start = trace.0.lock().unwrap().lines.len();
        let mut visual_b = open_list(&mut app_b, list_b, 420., 220.);
        let mut total_warns_b = count_trace_warns_since(start);
        assert!(
            total_warns_b <= 1,
            "opening frame with cross-row duplicate control ids must emit at most one trace WARN: got {total_warns_b}"
        );
        for frame in 1..=3 {
            let start = trace.0.lock().unwrap().lines.len();
            draw_once(&mut visual_b);
            let warns = count_trace_warns_since(start);
            assert!(
                warns <= 1,
                "redraw frame {frame} with cross-row duplicate control ids must emit at most one trace WARN: got {warns}"
            );
            total_warns_b += warns;
        }
        assert!(
            total_warns_b >= 1,
            "cross-row duplicate control ids must emit at least one lifecycle trace WARN"
        );
        assert!(
            visual_b.debug_bounds("DUP-CROSS-0").is_some()
                && visual_b.debug_bounds("DUP-CROSS-2").is_some(),
            "list with cross-row duplicate control ids must keep drawing both controls"
        );
        let diag_b = snapshot_diagnostics();
        assert_eq!(
            count_diag_warns(&diag_b),
            2,
            "second list with duplicate control ids must log its own single diagnostic WARN: {diag_b:?}"
        );
    });

    let capture = trace.0.lock().unwrap();
    let diagnostics = snapshot_diagnostics();

    assert!(
        capture
            .lines
            .iter()
            .all(|line| !(line.target.starts_with("yard_ui") && line.level == Level::ERROR)),
        "duplicate control ids must not log trace ERRORs: {capture:?}"
    );
    assert!(
        diagnostics
            .iter()
            .all(|record| !(record.starts_with("ERROR ") && record.contains("yard_ui"))),
        "duplicate control ids must not log diagnostic ERRORs: {diagnostics:?}"
    );

    let vlist_serialized = format!(
        "{:?}\n{:?}\n{:?}",
        capture
            .groups
            .iter()
            .filter(|group| {
                group.target.contains("virtual_list") || group.name.starts_with("virtual-list")
            })
            .collect::<Vec<_>>(),
        capture
            .lines
            .iter()
            .filter(|line| line.target.contains("virtual_list"))
            .collect::<Vec<_>>(),
        diagnostics,
    );
    for secret in [
        SECRET_DUP_SAME_ROW,
        SECRET_DUP_CROSS_ROW,
        SECRET_CTRL_LABEL,
        SECRET_ROW_TEXT,
    ] {
        assert!(
            !vlist_serialized.contains(secret),
            "duplicate control id WARN leaked {secret:?}: {vlist_serialized}"
        );
    }
}

struct CachedLogButtons {
    renders: RenderCounter,
}

impl Render for CachedLogButtons {
    fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        self.renders.set(self.renders.get() + 1);
        h_flex()
            .size_full()
            .items_center()
            .gap(Space::S8.rems(cx))
            .child(Button::new("cached-log-btn-a", "Cached A").on_click(|_, _| {}))
            .child(Button::new("cached-log-btn-b", "Cached B").on_click(|_, _| {}))
    }
}

struct CachedLogHost {
    tick: usize,
    host_renders: RenderCounter,
    list: Entity<VirtualList>,
}

impl Render for CachedLogHost {
    fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        self.host_renders.set(self.host_renders.get() + 1);
        let _tick = self.tick;
        v_flex()
            .size_full()
            .gap(Space::S8.rems(cx))
            .p(Space::S8.rems(cx))
            .child(
                div()
                    .debug_selector(|| "LIST".into())
                    .w(px(480.))
                    .h(px(240.))
                    .child(self.list.clone()),
            )
    }
}

#[gpui::test]
fn cached_child_view_replay_does_not_log_control_leave_gone(cx: &mut TestAppContext) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let trace = Trace::default();
    init_diagnostics();

    let result = tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();
        let host_renders: RenderCounter = Rc::new(Cell::new(0));
        let row_renders: RenderCounter = Rc::new(Cell::new(0));
        let cached_renders: RenderCounter = Rc::new(Cell::new(0));

        let (list, host_slot) = cx.update(|cx| {
            yard_ui::init(cx);
            let cached = cx.new(|_| CachedLogButtons {
                renders: cached_renders.clone(),
            });
            let render_row_counter = row_renders.clone();
            let list = cx.new(|cx| {
                VirtualList::new(
                    "cached-log-list",
                    "Cached log list",
                    2,
                    |index, _| ElementId::Integer(index as u64),
                    move |index, _, _, cx| {
                        if index == 0 {
                            render_row_counter.set(render_row_counter.get() + 1);
                            VirtualListRow::new(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .p(Space::S6.rems(cx))
                                    .child(
                                        cached.clone().cached(
                                            StyleRefinement::default()
                                                .w(px(260.))
                                                .h(px(40.))
                                                .flex_none(),
                                        ),
                                    ),
                            )
                        } else {
                            VirtualListRow::new(
                                div()
                                    .w_full()
                                    .p(Space::S6.rems(cx))
                                    .child(Label::new(format!("Plain row {index}"))),
                            )
                        }
                    },
                    cx,
                )
            });
            let host_task = cx.open_window(
                gpui::WindowOptions {
                    window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds::new(
                        gpui::Point::default(),
                        size(px(560.), px(320.)),
                    ))),
                    ..Default::default()
                },
                {
                    let (host_renders, list) = (host_renders.clone(), list.clone());
                    move |_, cx| {
                        cx.new(|_| CachedLogHost {
                            tick: 0,
                            host_renders,
                            list,
                        })
                    }
                },
            );
            let host_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
            let host_out = host_slot.clone();
            cx.spawn(async move |_| {
                *host_out.borrow_mut() = Some(host_task.await);
            })
            .detach();
            (list, host_slot)
        });
        cx.run_until_parked();
        let host_window = host_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap();

        let host_entity = host_window.entity(cx).unwrap();
        let mut visual = VisualTestContext::from_window(host_window.into(), cx);
        visual.update(|window, cx| {
            window.activate_window();
            list.read(cx).focus_handle(cx).focus(window, cx);
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        visual.run_until_parked();

        // Focus the first control inside the cached view.
        press_key(&mut visual, "tab");
        let cached_focus = visual
            .update(|window, cx| window.focused(cx))
            .expect("focused button inside cached view");
        assert!(!is_list_focused(&mut visual, &list));

        // Settle the focus-induced refresh, then notify the host so the list re-renders
        // while GPUI replays the cached view without rendering it again.
        visual.update(|window, cx| window.draw(cx).clear(cx));
        visual.run_until_parked();

        let host_before = host_renders.get();
        let row_before = row_renders.get();
        let cached_before = cached_renders.get();

        visual.update(|_, cx| {
            host_entity.update(cx, |host, cx| {
                host.tick += 1;
                cx.notify();
            });
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        visual.run_until_parked();

        assert!(
            host_renders.get() > host_before && row_renders.get() > row_before,
            "host and list must re-render on host notify"
        );
        assert_eq!(
            cached_renders.get(),
            cached_before,
            "cached child view must be replayed without rendering again"
        );
        let focused_after_replay = visual.update(|window, cx| window.focused(cx));
        let list_focused_after_replay = is_list_focused(&mut visual, &list);
        (
            cached_focus,
            focused_after_replay,
            list_focused_after_replay,
        )
    });

    let (cached_focus, focused_after_replay, list_focused_after_replay) = result;
    let capture = trace.0.lock().unwrap();
    let leave_records = capture.control_records("virtual-list-control-leave", "reason");
    assert!(
        leave_records.is_empty(),
        "replaying a cached child view must not emit virtual-list-control-leave (e.g. reason=gone): {leave_records:#?}"
    );
    assert_eq!(
        focused_after_replay,
        Some(cached_focus),
        "focused button inside cached child view must keep focus across replayed frame"
    );
    assert!(
        !list_focused_after_replay,
        "list must not reclaim focus when a cached child view is replayed"
    );
}

struct CachedDupButton {
    id: &'static str,
    label: &'static str,
    renders: RenderCounter,
}

impl Render for CachedDupButton {
    fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        self.renders.set(self.renders.get() + 1);
        h_flex()
            .size_full()
            .items_center()
            .gap(Space::S8.rems(cx))
            .child(
                div()
                    .debug_selector(|| "CACHED-DUP-1".into())
                    .child(Button::new(self.id, self.label).on_click(|_, _| {})),
            )
    }
}

#[gpui::test]
fn duplicate_control_id_beside_replayed_cached_view_logs_warn_once(cx: &mut TestAppContext) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    const SECRET_CACHED_DUP_ID: &str = "secret-dup-ctrl-cached-id";
    const SECRET_CACHED_DUP_LABEL: &str = "Secret Cached Duplicate Button";

    let trace = Trace::default();
    init_diagnostics();

    let total_trace_warns = tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();
        let host_renders: RenderCounter = Rc::new(Cell::new(0));
        let row0_renders: RenderCounter = Rc::new(Cell::new(0));
        let row1_renders: RenderCounter = Rc::new(Cell::new(0));
        let cached_renders: RenderCounter = Rc::new(Cell::new(0));
        let show_second: SharedFlag = Rc::new(Cell::new(false));

        let host_slot = cx.update(|cx| {
            yard_ui::init(cx);
            let cached = cx.new(|_| CachedDupButton {
                id: SECRET_CACHED_DUP_ID,
                label: SECRET_CACHED_DUP_LABEL,
                renders: cached_renders.clone(),
            });
            let render_row0 = row0_renders.clone();
            let render_row1 = row1_renders.clone();
            let render_show_second = show_second.clone();
            let list = cx.new(|cx| {
                VirtualList::new(
                    "cached-dup-ctrl-list",
                    "Cached duplicate controls list",
                    2,
                    |index, _| ElementId::Integer(index as u64),
                    move |index, _, _, cx| {
                        if index == 0 {
                            render_row0.set(render_row0.get() + 1);
                            VirtualListRow::new(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .p(Space::S6.rems(cx))
                                    .child(
                                        cached.clone().cached(
                                            StyleRefinement::default()
                                                .w(px(260.))
                                                .h(px(40.))
                                                .flex_none(),
                                        ),
                                    ),
                            )
                        } else {
                            render_row1.set(render_row1.get() + 1);
                            let content = if render_show_second.get() {
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .p(Space::S6.rems(cx))
                                    .gap(Space::S8.rems(cx))
                                    .child(Label::new("Row 1"))
                                    .child(
                                        div().debug_selector(|| "CACHED-DUP-2".into()).child(
                                            Button::new(
                                                SECRET_CACHED_DUP_ID,
                                                SECRET_CACHED_DUP_LABEL,
                                            )
                                            .on_click(|_, _| {}),
                                        ),
                                    )
                                    .into_any_element()
                            } else {
                                div()
                                    .w_full()
                                    .p(Space::S6.rems(cx))
                                    .child(Label::new("Row 1"))
                                    .into_any_element()
                            };
                            VirtualListRow::new(content)
                        }
                    },
                    cx,
                )
            });
            let host_task = cx.open_window(
                gpui::WindowOptions {
                    window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds::new(
                        gpui::Point::default(),
                        size(px(560.), px(320.)),
                    ))),
                    ..Default::default()
                },
                {
                    let (host_renders, list) = (host_renders.clone(), list.clone());
                    move |_, cx| {
                        cx.new(|_| CachedLogHost {
                            tick: 0,
                            host_renders,
                            list,
                        })
                    }
                },
            );
            let host_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
            let host_out = host_slot.clone();
            cx.spawn(async move |_| {
                *host_out.borrow_mut() = Some(host_task.await);
            })
            .detach();
            host_slot
        });
        cx.run_until_parked();
        let host_window = host_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap();

        let host_entity = host_window.entity(cx).unwrap();
        let mut visual = VisualTestContext::from_window(host_window.into(), cx);
        visual.update(|window, cx| window.draw(cx).clear(cx));
        visual.run_until_parked();

        assert!(
            cached_renders.get() >= 1,
            "cached child view must render on the opening frame"
        );
        assert!(
            visual.debug_bounds("CACHED-DUP-1").is_some(),
            "cached button must draw on the opening frame"
        );
        assert_eq!(
            count_diag_warns(&snapshot_diagnostics()),
            0,
            "opening frame with a single cached control must not log a diagnostic WARN"
        );
        assert_eq!(
            count_trace_warns_since(&trace, 0),
            0,
            "opening frame with a single cached control must not log a trace WARN"
        );

        // Add a second Button with the same id in row 1 while row 0 replays its cached
        // child view without rendering it again.
        show_second.set(true);
        let cached_before = cached_renders.get();
        let mut total_warns = 0;
        for frame in 0..3 {
            let host_before = host_renders.get();
            let row0_before = row0_renders.get();
            let row1_before = row1_renders.get();
            let start = trace.0.lock().unwrap().lines.len();

            visual.update(|_, cx| {
                host_entity.update(cx, |host, cx| {
                    host.tick += 1;
                    cx.notify();
                });
            });
            visual.run_until_parked();

            assert!(
                host_renders.get() > host_before
                    && row0_renders.get() > row0_before
                    && row1_renders.get() > row1_before,
                "replay frame {frame}: host and both rows must re-render"
            );
            assert_eq!(
                cached_renders.get(),
                cached_before,
                "replay frame {frame}: GPUI must replay the cached child view without rendering it again"
            );
            assert!(
                visual.debug_bounds("CACHED-DUP-2").is_some(),
                "replay frame {frame}: newly added duplicate button must draw"
            );
            let warns = count_trace_warns_since(&trace, start);
            assert!(
                warns <= 1,
                "replay frame {frame}: duplicate control beside cached view must emit at most one trace WARN: got {warns}"
            );
            total_warns += warns;
        }
        total_warns
    });

    let capture = trace.0.lock().unwrap();
    let diagnostics = snapshot_diagnostics();
    assert!(
        total_trace_warns >= 1,
        "adding a duplicate control beside a replayed cached control must emit a lifecycle trace WARN"
    );
    assert_eq!(
        count_diag_warns(&diagnostics),
        1,
        "duplicate control beside a replayed cached control across redraws must log exactly one diagnostic WARN: {diagnostics:?}"
    );
    assert!(
        capture
            .lines
            .iter()
            .all(|line| !(line.target.starts_with("yard_ui") && line.level == Level::ERROR)),
        "duplicate control beside cached view must not log trace ERRORs: {capture:?}"
    );
    assert!(
        diagnostics
            .iter()
            .all(|record| !(record.starts_with("ERROR ") && record.contains("yard_ui"))),
        "duplicate control beside cached view must not log diagnostic ERRORs: {diagnostics:?}"
    );
    let vlist_serialized = format!(
        "{:?}\n{:?}",
        capture
            .lines
            .iter()
            .filter(|line| line.target.contains("virtual_list"))
            .collect::<Vec<_>>(),
        diagnostics,
    );
    for secret in [SECRET_CACHED_DUP_ID, SECRET_CACHED_DUP_LABEL] {
        assert!(
            !vlist_serialized.contains(secret),
            "duplicate control id WARN leaked {secret:?}: {vlist_serialized}"
        );
    }
}

#[gpui::test]
fn unique_last_row_control_measured_during_reveal_is_not_duplicate_and_tab_reaches_it_once(
    cx: &mut TestAppContext,
) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    const ROW_COUNT: usize = 60;
    const LAST_ROW: usize = ROW_COUNT - 1;

    let trace = Trace::default();
    init_diagnostics();

    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();
        let actions: RecordedActions = Rc::new(RefCell::new(Vec::new()));
        let last_row_builds: RenderCounter = Rc::new(Cell::new(0));

        let list = cx.update(|cx| {
            yard_ui::init(cx);
            let render_actions = actions.clone();
            let render_last_builds = last_row_builds.clone();
            cx.new(|cx| {
                let mut list = VirtualList::new(
                    "reveal-last-unique-ctrl-list",
                    "Reveal last unique control list",
                    ROW_COUNT,
                    |index, _| ElementId::Integer(index as u64),
                    move |index, _, _, cx| {
                        if index == LAST_ROW {
                            render_last_builds.set(render_last_builds.get() + 1);
                            let clicked = render_actions.clone();
                            VirtualListRow::new(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .p(Space::S6.rems(cx))
                                    .gap(Space::S8.rems(cx))
                                    .child(Label::new("Last row"))
                                    .child(
                                        div().debug_selector(|| "LAST-UNIQUE-BTN".into()).child(
                                            Button::new("unique-last-row-btn", "Last Action")
                                                .on_click(move |_, _| {
                                                    clicked.borrow_mut().push("last-action".into());
                                                }),
                                        ),
                                    ),
                            )
                            .aria_label("Last row")
                        } else {
                            VirtualListRow::new(
                                div()
                                    .w_full()
                                    .h(px(36.))
                                    .p(Space::S6.rems(cx))
                                    .child(Label::new(format!("Row {index}"))),
                            )
                        }
                    },
                    cx,
                );
                list.set_keep_at_bottom(true, cx);
                list.scroll_to_item(0, cx);
                list.set_active(Some(0), Reveal::Nearest, cx);
                list
            })
        });

        let mut host = open_host_with_after(cx, list.clone(), 480., 240.);
        draw(&mut host.visual);
        focus_list(&mut host.visual, &list);

        assert_eq!(host.visual.read(|cx| list.read(cx).active_index()), Some(0));
        assert!(
            !host
                .visual
                .read(|cx| list.read(cx).built_range().contains(&LAST_ROW)),
            "last row must not be built before pressing End"
        );
        assert_eq!(
            last_row_builds.get(),
            0,
            "last row must not be measured before pressing End"
        );
        assert_eq!(
            count_diag_warns(&snapshot_diagnostics()),
            0,
            "opening frame before End must not log a diagnostic WARN"
        );
        assert_eq!(
            count_trace_warns_since(&trace, 0),
            0,
            "opening frame before End must not log a trace WARN"
        );

        // End makes the unmeasured last row active and follows the tail, so RevealRow
        // measures the last row before ListViewport builds it again in the same frame.
        press_key(&mut host.visual, "end");
        assert_eq!(
            host.visual.read(|cx| list.read(cx).active_index()),
            Some(LAST_ROW),
            "End must make the last row active"
        );
        assert!(
            host.visual
                .read(|cx| list.read(cx).built_range().contains(&LAST_ROW)),
            "End must build the last row"
        );
        assert!(
            host.visual.debug_bounds("LAST-UNIQUE-BTN").is_some(),
            "last row unique button must be drawn after End"
        );
        assert!(
            is_list_focused(&mut host.visual, &list),
            "focus must stay on the list after End"
        );

        // Tab from the list reaches the unique Button once, then leaves to After.
        press_key(&mut host.visual, "tab");
        assert!(
            !is_list_focused(&mut host.visual, &list)
                && host.visual.update(|window, cx| list
                    .read(cx)
                    .focus_handle(cx)
                    .contains_focused(window, cx)),
            "first Tab from the list must focus the last row's unique button"
        );
        press_key(&mut host.visual, "space");
        assert_eq!(
            *actions.borrow(),
            vec!["last-action"],
            "Space on the focused last-row button must activate it once"
        );
        press_key(&mut host.visual, "tab");
        assert!(
            host.visual
                .update(|window, _| host.after.is_focused(window)),
            "second Tab must leave the list after visiting the unique button once"
        );
    });

    let diagnostics = snapshot_diagnostics();
    let diag_warns = count_diag_warns(&diagnostics);
    let trace_warns = count_trace_warns_since(&trace, 0);
    let capture = trace.0.lock().unwrap();
    assert_eq!(
        diag_warns, 0,
        "measuring a unique last-row control during reveal must not log a diagnostic WARN: {diagnostics:?}"
    );
    assert_eq!(
        trace_warns,
        0,
        "measuring a unique last-row control during reveal must not log a trace WARN: {:?}",
        capture
            .lines
            .iter()
            .filter(|line| line.target.contains("virtual_list") && line.level == Level::WARN)
            .collect::<Vec<_>>()
    );
    assert!(
        capture
            .lines
            .iter()
            .all(|line| !(line.target.starts_with("yard_ui") && line.level == Level::ERROR)),
        "revealing a unique last-row control must not log trace ERRORs: {capture:?}"
    );
    assert!(
        diagnostics
            .iter()
            .all(|record| !(record.starts_with("ERROR ") && record.contains("yard_ui"))),
        "revealing a unique last-row control must not log diagnostic ERRORs: {diagnostics:?}"
    );
}

fn assert_no_errors_or_leaks(
    capture: &Capture,
    diagnostics: &[String],
    secrets: &[&str],
    context: &str,
) {
    assert!(
        capture
            .lines
            .iter()
            .all(|line| !(line.target.starts_with("yard_ui") && line.level == Level::ERROR)),
        "{context}: must not log trace ERRORs: {capture:?}"
    );
    assert!(
        diagnostics
            .iter()
            .all(|record| !(record.starts_with("ERROR ") && record.contains("yard_ui"))),
        "{context}: must not log diagnostic ERRORs: {diagnostics:?}"
    );
    let vlist_serialized = format!(
        "{:?}\n{:?}\n{:?}",
        capture
            .groups
            .iter()
            .filter(|group| {
                group.target.contains("virtual_list") || group.name.starts_with("virtual-list")
            })
            .collect::<Vec<_>>(),
        capture
            .lines
            .iter()
            .filter(|line| line.target.contains("virtual_list"))
            .collect::<Vec<_>>(),
        diagnostics,
    );
    for secret in secrets {
        assert!(
            !vlist_serialized.contains(secret),
            "{context}: duplicate control id WARN leaked {secret:?}: {vlist_serialized}"
        );
    }
}

#[gpui::test]
fn duplicate_control_ids_in_same_row_emit_trace_warn_in_every_frame_and_one_diagnostic_warn(
    cx: &mut TestAppContext,
) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    const SECRET_DUP_ID: &str = "secret-dup-ctrl-every-frame-same-row-id";
    const SECRET_CTRL_LABEL: &str = "Secret Duplicate Every-Frame Label";
    const SECRET_ROW_TEXT: &str = "Secret Duplicate Every-Frame Row Text";

    let trace = Trace::default();
    init_diagnostics();

    let per_frame_warns = tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();
        let row0_renders: RenderCounter = Rc::new(Cell::new(0));
        let render_row0 = row0_renders.clone();

        let list = cx.update(|cx| {
            yard_ui::init(cx);
            cx.new(|cx| {
                VirtualList::new(
                    "dup-ctrl-every-frame-list",
                    "Duplicate controls every frame",
                    4,
                    |index, _| ElementId::Integer(index as u64),
                    move |index, _, _, cx| {
                        let content = if index == 0 {
                            render_row0.set(render_row0.get() + 1);
                            h_flex()
                                .w_full()
                                .p(Space::S6.rems(cx))
                                .gap(Space::S8.rems(cx))
                                .child(Label::new(SECRET_ROW_TEXT))
                                .child(
                                    div().debug_selector(|| "DUP-EVERY-1".into()).child(
                                        Button::new(SECRET_DUP_ID, SECRET_CTRL_LABEL)
                                            .on_click(|_, _| {}),
                                    ),
                                )
                                .child(
                                    div().debug_selector(|| "DUP-EVERY-2".into()).child(
                                        Button::new(SECRET_DUP_ID, SECRET_CTRL_LABEL)
                                            .on_click(|_, _| {}),
                                    ),
                                )
                                .into_any_element()
                        } else {
                            div()
                                .w_full()
                                .p(Space::S6.rems(cx))
                                .child(Label::new(format!("Row {index}")))
                                .into_any_element()
                        };
                        VirtualListRow::new(content)
                    },
                    cx,
                )
            })
        });

        let mut per_frame_warns = Vec::with_capacity(4);
        let start = trace.0.lock().unwrap().lines.len();
        let mut visual = open_list(cx, list, 420., 220.);
        visual.run_until_parked();
        assert_eq!(
            row0_renders.get(),
            1,
            "opening frame must render row 0 exactly once"
        );
        assert!(
            visual.debug_bounds("DUP-EVERY-1").is_some()
                && visual.debug_bounds("DUP-EVERY-2").is_some(),
            "opening frame must draw both duplicate controls"
        );
        per_frame_warns.push(count_trace_warns_since(&trace, start));

        for frame in 1..=3 {
            let renders_before = row0_renders.get();
            let start = trace.0.lock().unwrap().lines.len();
            draw_once(&mut visual);
            visual.run_until_parked();
            assert_eq!(
                row0_renders.get(),
                renders_before + 1,
                "redraw frame {frame} must run a single real render of row 0"
            );
            assert!(
                visual.debug_bounds("DUP-EVERY-1").is_some()
                    && visual.debug_bounds("DUP-EVERY-2").is_some(),
                "redraw frame {frame} must keep drawing both duplicate controls"
            );
            per_frame_warns.push(count_trace_warns_since(&trace, start));
        }
        per_frame_warns
    });

    let capture = trace.0.lock().unwrap();
    let diagnostics = snapshot_diagnostics();
    assert_no_errors_or_leaks(
        &capture,
        &diagnostics,
        &[SECRET_DUP_ID, SECRET_CTRL_LABEL, SECRET_ROW_TEXT],
        "same-row duplicate control ids every frame",
    );
    assert_eq!(
        count_diag_warns(&diagnostics),
        1,
        "same-row duplicate control ids across 4 frames must log exactly one diagnostic WARN: {diagnostics:?}"
    );
    assert_eq!(
        per_frame_warns,
        vec![1, 1, 1, 1],
        "opening frame and each of 3 subsequent frames must emit exactly one lifecycle trace WARN"
    );
}

#[gpui::test]
fn duplicate_control_id_beside_replayed_cached_view_emits_trace_warn_in_every_frame(
    cx: &mut TestAppContext,
) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    const SECRET_CACHED_DUP_ID: &str = "secret-dup-ctrl-cached-every-frame-id";
    const SECRET_CACHED_DUP_LABEL: &str = "Secret Cached Duplicate Every-Frame Button";

    let trace = Trace::default();
    init_diagnostics();

    let per_frame_warns = tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();
        let host_renders: RenderCounter = Rc::new(Cell::new(0));
        let row0_renders: RenderCounter = Rc::new(Cell::new(0));
        let row1_renders: RenderCounter = Rc::new(Cell::new(0));
        let cached_renders: RenderCounter = Rc::new(Cell::new(0));
        let show_second: SharedFlag = Rc::new(Cell::new(false));

        let list = cx.update(|cx| {
            yard_ui::init(cx);
            let cached = cx.new(|_| CachedDupButton {
                id: SECRET_CACHED_DUP_ID,
                label: SECRET_CACHED_DUP_LABEL,
                renders: cached_renders.clone(),
            });
            let render_row0 = row0_renders.clone();
            let render_row1 = row1_renders.clone();
            let render_show_second = show_second.clone();
            cx.new(|cx| {
                VirtualList::new(
                    "cached-dup-every-frame-list",
                    "Cached duplicate controls every frame",
                    2,
                    |index, _| ElementId::Integer(index as u64),
                    move |index, _, _, cx| {
                        if index == 0 {
                            render_row0.set(render_row0.get() + 1);
                            VirtualListRow::new(
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .p(Space::S6.rems(cx))
                                    .child(
                                        cached.clone().cached(
                                            StyleRefinement::default()
                                                .w(px(260.))
                                                .h(px(40.))
                                                .flex_none(),
                                        ),
                                    ),
                            )
                        } else {
                            render_row1.set(render_row1.get() + 1);
                            let content = if render_show_second.get() {
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .p(Space::S6.rems(cx))
                                    .gap(Space::S8.rems(cx))
                                    .child(Label::new("Row 1"))
                                    .child(
                                        div().debug_selector(|| "CACHED-DUP-2".into()).child(
                                            Button::new(
                                                SECRET_CACHED_DUP_ID,
                                                SECRET_CACHED_DUP_LABEL,
                                            )
                                            .on_click(|_, _| {}),
                                        ),
                                    )
                                    .into_any_element()
                            } else {
                                div()
                                    .w_full()
                                    .p(Space::S6.rems(cx))
                                    .child(Label::new("Row 1"))
                                    .into_any_element()
                            };
                            VirtualListRow::new(content)
                        }
                    },
                    cx,
                )
            })
        });
        let host_window = cx.open_window(size(px(560.), px(320.)), {
            let (host_renders, list) = (host_renders.clone(), list.clone());
            move |_, _| CachedLogHost {
                tick: 0,
                host_renders,
                list,
            }
        });

        let host_entity = host_window.entity(cx).unwrap();
        let mut visual = VisualTestContext::from_window(host_window.into(), cx);
        visual.run_until_parked();

        assert_eq!(
            cached_renders.get(),
            1,
            "cached child view must render once on the opening frame"
        );
        assert!(
            visual.debug_bounds("CACHED-DUP-1").is_some(),
            "cached button must draw on the opening frame"
        );
        assert_eq!(
            count_diag_warns(&snapshot_diagnostics()),
            0,
            "opening frame with a single cached control must not log a diagnostic WARN"
        );
        assert_eq!(
            count_trace_warns_since(&trace, 0),
            0,
            "opening frame with a single cached control must not log a trace WARN"
        );

        // Bring in the duplicate beside the replayed cached view (frame 0), then
        // draw 3 more separate frames (frames 1..=3) while the cached view replays.
        show_second.set(true);
        let cached_before = cached_renders.get();
        let mut per_frame_warns = Vec::with_capacity(4);
        for frame in 0..4 {
            let host_before = host_renders.get();
            let row0_before = row0_renders.get();
            let row1_before = row1_renders.get();
            let start = trace.0.lock().unwrap().lines.len();

            visual.update(|_, cx| {
                host_entity.update(cx, |host, cx| {
                    host.tick += 1;
                    cx.notify();
                });
            });
            visual.run_until_parked();

            assert_eq!(
                host_renders.get(),
                host_before + 1,
                "replay frame {frame}: host must render once"
            );
            assert_eq!(
                row0_renders.get(),
                row0_before + 1,
                "replay frame {frame}: row 0 must render once"
            );
            assert_eq!(
                row1_renders.get(),
                row1_before + 1,
                "replay frame {frame}: row 1 must render once"
            );
            assert_eq!(
                cached_renders.get(),
                cached_before,
                "replay frame {frame}: GPUI must replay the cached child view without rendering it again"
            );
            assert!(
                visual.debug_bounds("CACHED-DUP-1").is_some()
                    && visual.debug_bounds("CACHED-DUP-2").is_some(),
                "replay frame {frame}: both cached and non-cached duplicate buttons must draw"
            );
            per_frame_warns.push(count_trace_warns_since(&trace, start));
        }
        per_frame_warns
    });

    let capture = trace.0.lock().unwrap();
    let diagnostics = snapshot_diagnostics();
    assert_no_errors_or_leaks(
        &capture,
        &diagnostics,
        &[SECRET_CACHED_DUP_ID, SECRET_CACHED_DUP_LABEL],
        "duplicate control id beside replayed cached view every frame",
    );
    assert_eq!(
        count_diag_warns(&diagnostics),
        1,
        "duplicate control id beside replayed cached view across 4 frames must log exactly one diagnostic WARN: {diagnostics:?}"
    );
    assert_eq!(
        per_frame_warns,
        vec![1, 1, 1, 1],
        "duplicate appearing beside replayed cached view and each of 3 subsequent replayed frames must emit exactly one lifecycle trace WARN"
    );
}

#[gpui::test]
fn duplicate_control_ids_cleared_then_restored_emit_trace_warn_again_without_extra_diagnostic(
    cx: &mut TestAppContext,
) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    const SECRET_DUP_ID: &str = "secret-dup-ctrl-cleared-restored-id";
    const SECRET_CTRL_LABEL: &str = "Secret Duplicate Cleared-Restored Label";
    const SECRET_ROW_TEXT: &str = "Secret Duplicate Cleared-Restored Row Text";

    let trace = Trace::default();
    init_diagnostics();

    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();
        let row0_renders: RenderCounter = Rc::new(Cell::new(0));
        let show_duplicate: SharedFlag = Rc::new(Cell::new(true));
        let render_row0 = row0_renders.clone();
        let render_show_duplicate = show_duplicate.clone();

        let list = cx.update(|cx| {
            yard_ui::init(cx);
            cx.new(|cx| {
                VirtualList::new(
                    "dup-ctrl-cleared-restored-list",
                    "Duplicate controls cleared then restored",
                    4,
                    |index, _| ElementId::Integer(index as u64),
                    move |index, _, _, cx| {
                        let content = if index == 0 {
                            render_row0.set(render_row0.get() + 1);
                            let mut row = h_flex()
                                .w_full()
                                .p(Space::S6.rems(cx))
                                .gap(Space::S8.rems(cx))
                                .child(Label::new(SECRET_ROW_TEXT))
                                .child(
                                    div().debug_selector(|| "DUP-CYCLE-1".into()).child(
                                        Button::new(SECRET_DUP_ID, SECRET_CTRL_LABEL)
                                            .on_click(|_, _| {}),
                                    ),
                                );
                            if render_show_duplicate.get() {
                                row = row.child(
                                    div().debug_selector(|| "DUP-CYCLE-2".into()).child(
                                        Button::new(SECRET_DUP_ID, SECRET_CTRL_LABEL)
                                            .on_click(|_, _| {}),
                                    ),
                                );
                            }
                            row.into_any_element()
                        } else {
                            div()
                                .w_full()
                                .p(Space::S6.rems(cx))
                                .child(Label::new(format!("Row {index}")))
                                .into_any_element()
                        };
                        VirtualListRow::new(content)
                    },
                    cx,
                )
            })
        });

        // 1. Opening frame has the duplicate control id.
        let start = trace.0.lock().unwrap().lines.len();
        let mut visual = open_list(cx, list, 420., 220.);
        visual.run_until_parked();
        assert_eq!(
            row0_renders.get(),
            1,
            "opening frame must render row 0 exactly once"
        );
        assert!(
            visual.debug_bounds("DUP-CYCLE-1").is_some()
                && visual.debug_bounds("DUP-CYCLE-2").is_some(),
            "opening frame must draw both duplicate controls"
        );
        assert_eq!(
            count_trace_warns_since(&trace, start),
            1,
            "opening frame with duplicate control id must emit exactly one trace WARN"
        );
        assert_eq!(
            count_diag_warns(&snapshot_diagnostics()),
            1,
            "opening frame with duplicate control id must log one diagnostic WARN"
        );

        // 2. Remove the duplicate and draw 2 clean frames with no trace WARN.
        show_duplicate.set(false);
        for frame in 1..=2 {
            let renders_before = row0_renders.get();
            let start = trace.0.lock().unwrap().lines.len();
            draw_once(&mut visual);
            visual.run_until_parked();
            assert_eq!(
                row0_renders.get(),
                renders_before + 1,
                "cleared frame {frame} must run a single real render of row 0"
            );
            assert!(
                visual.debug_bounds("DUP-CYCLE-1").is_some()
                    && visual.debug_bounds("DUP-CYCLE-2").is_none(),
                "cleared frame {frame} must draw only the remaining control"
            );
            assert_eq!(
                count_trace_warns_since(&trace, start),
                0,
                "cleared frame {frame} without duplicate control ids must emit no trace WARN"
            );
        }
        assert_eq!(
            count_diag_warns(&snapshot_diagnostics()),
            1,
            "clearing the duplicate must keep diagnostic WARN count at one"
        );

        // 3. Bring the duplicate back: that frame emits exactly one trace WARN,
        //    and the diagnostic WARN count remains one.
        show_duplicate.set(true);
        let renders_before = row0_renders.get();
        let start = trace.0.lock().unwrap().lines.len();
        draw_once(&mut visual);
        visual.run_until_parked();
        assert_eq!(
            row0_renders.get(),
            renders_before + 1,
            "restored frame must run a single real render of row 0"
        );
        assert!(
            visual.debug_bounds("DUP-CYCLE-1").is_some()
                && visual.debug_bounds("DUP-CYCLE-2").is_some(),
            "restored frame must draw both duplicate controls again"
        );
        assert_eq!(
            count_trace_warns_since(&trace, start),
            1,
            "frame where duplicate control id returns must emit exactly one trace WARN"
        );
        assert_eq!(
            count_diag_warns(&snapshot_diagnostics()),
            1,
            "returning duplicate control id in the same list must keep diagnostic WARN count at one"
        );
    });

    let capture = trace.0.lock().unwrap();
    let diagnostics = snapshot_diagnostics();
    assert_no_errors_or_leaks(
        &capture,
        &diagnostics,
        &[SECRET_DUP_ID, SECRET_CTRL_LABEL, SECRET_ROW_TEXT],
        "cleared then restored duplicate control ids",
    );
}
