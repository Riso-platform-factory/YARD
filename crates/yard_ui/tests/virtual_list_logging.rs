#![cfg(feature = "dev")]

// Alone in this binary: captures tracing output and installs a diagnostic
// logger, which would race with any other test reaching the same log lines.
// Run this target in a fresh process for each repetition.

#[path = "support/virtual_list.rs"]
mod support;

use gpui::{
    AppContext, ElementId, InteractiveElement, ParentElement, Styled, TestAppContext, div, px,
};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, Once},
};
use support::{bounds, draw, draw_once, open_list, wheel};
use tracing::{
    Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
    subscriber::Interest,
};
use yard_ui::{Label, VirtualList, VirtualListRow};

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

#[allow(dead_code)]
#[derive(Debug)]
struct Group {
    name: &'static str,
    target: &'static str,
    level: Level,
    fields: Fields,
}

#[allow(dead_code)]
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

impl Capture {
    fn operations(&self, name: &str) -> impl Iterator<Item = (u64, &Group)> {
        self.groups
            .iter()
            .enumerate()
            .filter_map(move |(index, group)| {
                (group.name == name).then_some((index as u64 + 1, group))
            })
    }

    fn has_level(&self, group: u64, level: Level) -> bool {
        self.lines
            .iter()
            .any(|line| line.group == Some(group) && line.level == level)
    }
}

#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Capture>>);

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
        capture.groups.push(Group {
            name: attributes.metadata().name(),
            target: attributes.metadata().target(),
            level: *attributes.metadata().level(),
            fields,
        });
        Id::from_u64(capture.groups.len() as u64)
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
static DIAGNOSTICS_INIT: Once = Once::new();
static DIAGNOSTICS: Mutex<Vec<String>> = Mutex::new(Vec::new());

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
    DIAGNOSTICS_INIT.call_once(|| {
        log::set_logger(&DiagnosticLogger).unwrap();
        log::set_max_level(log::LevelFilter::Trace);
    });
    DIAGNOSTICS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
}

#[gpui::test]
fn virtual_list_logging_groups_levels_refusals_trace_and_no_leaks(cx: &mut TestAppContext) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    const SECRET_LIST_ID: &str = "secret-virtual-list-id";
    const SECRET_LIST_NAME: &str = "secret-virtual-list-name";
    const SECRET_ITEM_ID: &str = "secret-row-element-id";
    const SECRET_ROW_TEXT: &str = "secret-row-body-content";
    const SECRET_EMPTY_TEXT: &str = "secret-empty-placeholder";

    let trace = Trace::default();
    init_diagnostics();

    let mut draw_trace_range = 0..0;
    let mut draw_group_range = 0..0;

    tracing::subscriber::with_default(trace.clone(), || {
        let list = cx.update(|cx| {
            yard_ui::init(cx);
            cx.new(|cx| {
                let mut list = VirtualList::new(
                    SECRET_LIST_ID,
                    SECRET_LIST_NAME,
                    0,
                    |index, _| ElementId::Name(format!("{SECRET_ITEM_ID}-{index}").into()),
                    |index, _, _, _| {
                        VirtualListRow::new(
                            div()
                                .w_full()
                                .h(px(30.))
                                .child(Label::new(format!("{SECRET_ROW_TEXT} {index}"))),
                        )
                    },
                    cx,
                );
                list.set_empty_text(SECRET_EMPTY_TEXT, cx);
                list
            })
        });
        let mut visual = open_list(cx, list.clone(), 320., 180.);

        // Empty state renders a muted label.
        let lines_before_empty = trace.0.lock().unwrap().lines.len();
        draw(&mut visual);
        {
            let capture = trace.0.lock().unwrap();
            let labels: Vec<_> = capture.lines[lines_before_empty..]
                .iter()
                .filter(|line| {
                    line.target == "yard_ui::text"
                        && line
                            .fields
                            .0
                            .get("message")
                            .is_some_and(|msg| msg == "rendering label")
                })
                .collect();
            assert!(
                !labels.is_empty(),
                "expected empty-state label to render: {labels:?}"
            );
            assert!(
                labels.iter().all(|line| {
                    line.fields
                        .0
                        .get("color")
                        .is_some_and(|color| color == "Muted")
                }),
                "empty-state label must use the Muted color role: {labels:?}"
            );
        }

        // Valid mutations: push, splice, prepend_keeping_position.
        visual.update(|_, cx| {
            list.update(cx, |list, cx| {
                list.push(5, cx);
                list.splice(1..3, 4, cx).unwrap();
                list.prepend_keeping_position(3, cx);
                assert_eq!(list.count(), 10);

                // Refused ranges: out-of-bounds and reversed.
                assert!(list.splice(2..20, 1, cx).is_err());
                #[allow(clippy::reversed_empty_ranges)]
                let reversed = list.splice(6..3, 2, cx);
                assert!(reversed.is_err());
                assert_eq!(list.count(), 10);

                // Reset to 25 rows.
                list.reset(25, cx);
            });
        });

        // Plain draw frame with 25 rows: built rows log at TRACE only, no lifecycle groups opened.
        let groups_before_draw = trace.0.lock().unwrap().groups.len();
        let lines_before_draw = trace.0.lock().unwrap().lines.len();
        draw(&mut visual);
        draw_group_range = groups_before_draw..trace.0.lock().unwrap().groups.len();
        draw_trace_range = lines_before_draw..trace.0.lock().unwrap().lines.len();

        // scroll_to_end while keep_at_bottom is off: logs scroll-to-end, no follow transition.
        visual.update(|_, cx| list.update(cx, |list, cx| list.scroll_to_end(cx)));
        draw(&mut visual);

        // Follow transitions: only logged on actual changes.
        visual.update(|_, cx| {
            list.update(cx, |list, cx| {
                list.set_keep_at_bottom(true, cx);
                list.set_keep_at_bottom(true, cx);
            });
        });
        draw(&mut visual);

        visual.update(|_, cx| {
            list.update(cx, |list, cx| {
                list.pause_following(cx);
                list.pause_following(cx);
            });
        });
        draw(&mut visual);

        visual.update(|_, cx| list.update(cx, |list, cx| list.scroll_to_end(cx)));
        draw(&mut visual);

        // Upward wheel stops following again.
        let area = bounds(&mut visual, "LIST");
        wheel(&mut visual, area.center(), 0., 90.);
    });

    let capture = trace.0.lock().unwrap();

    // 1. virtual-list-splice{removed, added, total}
    let splices: Vec<_> = capture.operations("virtual-list-splice").collect();
    assert_eq!(
        splices.len(),
        5,
        "expected 3 valid + 2 refused virtual-list-splice groups: {splices:?}"
    );
    let expected_valid = [
        ("0", "5", "5"),  // push(5)
        ("2", "4", "7"),  // splice(1..3, 4)
        ("0", "3", "10"), // prepend_keeping_position(3)
    ];
    for ((id, group), (removed, added, total)) in splices[..3].iter().zip(expected_valid) {
        assert_eq!(group.level, Level::INFO);
        assert_eq!(
            group.fields.0,
            BTreeMap::from([
                ("removed".into(), removed.into()),
                ("added".into(), added.into()),
                ("total".into(), total.into()),
            ]),
            "unexpected fields on valid splice group: {group:?}"
        );
        assert!(
            capture.has_level(*id, Level::DEBUG),
            "valid splice group must log at DEBUG: {capture:?}"
        );
        assert!(
            !capture.has_level(*id, Level::WARN) && !capture.has_level(*id, Level::ERROR),
            "valid splice group must not warn or error: {capture:?}"
        );
    }
    for ((id, group), expected_added) in splices[3..].iter().zip(["1", "2"]) {
        assert_eq!(group.level, Level::INFO);
        assert_eq!(group.fields.0.len(), 3, "{group:?}");
        assert!(group.fields.0.contains_key("removed"), "{group:?}");
        assert_eq!(
            group.fields.0.get("added").map(String::as_str),
            Some(expected_added),
            "{group:?}"
        );
        assert_eq!(
            group.fields.0.get("total").map(String::as_str),
            Some("10"),
            "refused splice keeps previous total: {group:?}"
        );
        assert!(
            capture.has_level(*id, Level::WARN),
            "refused splice range must log WARN inside its group: {capture:?}"
        );
        assert!(
            !capture.has_level(*id, Level::ERROR),
            "refused splice range must be WARN, not ERROR: {capture:?}"
        );
    }

    // 2. virtual-list-reset{total}
    let resets: Vec<_> = capture.operations("virtual-list-reset").collect();
    assert_eq!(resets.len(), 1, "expected one reset group: {resets:?}");
    let (reset_id, reset_group) = resets[0];
    assert_eq!(reset_group.level, Level::INFO);
    assert_eq!(
        reset_group.fields.0,
        BTreeMap::from([("total".into(), "25".into())]),
        "{reset_group:?}"
    );
    assert!(
        capture.has_level(reset_id, Level::DEBUG),
        "reset group must log at DEBUG: {capture:?}"
    );

    // 3. virtual-list-scroll-to-end{total}
    let scroll_ends: Vec<_> = capture.operations("virtual-list-scroll-to-end").collect();
    assert_eq!(
        scroll_ends.len(),
        2,
        "expected two scroll-to-end groups: {scroll_ends:?}"
    );
    for (id, group) in scroll_ends {
        assert_eq!(group.level, Level::INFO);
        assert_eq!(
            group.fields.0,
            BTreeMap::from([("total".into(), "25".into())]),
            "{group:?}"
        );
        assert!(
            capture.has_level(id, Level::DEBUG),
            "scroll-to-end group must log at DEBUG: {capture:?}"
        );
    }

    // 4. virtual-list-follow{following} — only when following state actually changes
    let follows: Vec<_> = capture.operations("virtual-list-follow").collect();
    assert_eq!(
        follows.len(),
        4,
        "expected exactly 4 follow transitions (true, false, true, false): {follows:?}"
    );
    for ((id, group), expected_following) in
        follows.into_iter().zip(["true", "false", "true", "false"])
    {
        assert_eq!(group.level, Level::INFO);
        assert_eq!(
            group.fields.0,
            BTreeMap::from([("following".into(), expected_following.into())]),
            "{group:?}"
        );
        assert!(
            capture.has_level(id, Level::DEBUG),
            "follow group must log at DEBUG: {capture:?}"
        );
    }

    // 5. Built rows log at TRACE only, with no lifecycle group opened during draw.
    let draw_groups: Vec<_> = capture.groups[draw_group_range]
        .iter()
        .filter(|group| group.name.starts_with("virtual-list"))
        .collect();
    assert!(
        draw_groups.is_empty(),
        "plain draw frame must not open virtual-list groups: {draw_groups:?}"
    );
    let draw_vlist_lines: Vec<_> = capture.lines[draw_trace_range]
        .iter()
        .filter(|line| line.target.contains("virtual_list"))
        .collect();
    assert!(
        !draw_vlist_lines.is_empty(),
        "building visible rows must emit at least one TRACE line from virtual_list"
    );
    assert!(
        draw_vlist_lines
            .iter()
            .all(|line| line.level == Level::TRACE && line.group.is_none()),
        "built-row logs must be TRACE outside any lifecycle group: {draw_vlist_lines:?}"
    );

    // 6. Diagnostic log has WARN for refused ranges and zero ERRORs from yard_ui.
    let diagnostics = DIAGNOSTICS.lock().unwrap();
    let yard_errors: Vec<_> = capture
        .lines
        .iter()
        .filter(|line| line.target.starts_with("yard_ui") && line.level == Level::ERROR)
        .collect();
    assert!(
        yard_errors.is_empty(),
        "no ERROR tracing events expected from yard_ui: {yard_errors:?}"
    );
    assert!(
        diagnostics
            .iter()
            .any(|record| record.starts_with("WARN ") && record.contains("yard_ui")),
        "refused splice range should also write a WARN diagnostic record: {diagnostics:?}"
    );
    assert!(
        diagnostics
            .iter()
            .all(|record| !(record.starts_with("ERROR ") && record.contains("yard_ui"))),
        "no ERROR diagnostic records expected from yard_ui: {diagnostics:?}"
    );

    // 7. No row text, empty text, or application id appears in any tracing or diagnostic line.
    let serialized = format!("{capture:?}\n{diagnostics:?}");
    for secret in [
        SECRET_LIST_ID,
        SECRET_LIST_NAME,
        SECRET_ITEM_ID,
        SECRET_ROW_TEXT,
        SECRET_EMPTY_TEXT,
    ] {
        assert!(
            !serialized.contains(secret),
            "secret {secret:?} leaked into logs: {serialized}"
        );
    }
}

#[gpui::test]
fn duplicate_row_ids_log_one_warn_per_list_without_id_and_keep_drawing(cx: &mut TestAppContext) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    const SECRET_DUP_ID: &str = "secret-duplicate-row-element-id";
    const SECRET_UNIQUE_PREFIX: &str = "secret-unique-row-element-id";
    const SECRET_LIST_A: &str = "secret-dup-list-a";
    const SECRET_LIST_B: &str = "secret-dup-list-b";

    let trace = Trace::default();
    init_diagnostics();

    let snapshot_diagnostics = || {
        DIAGNOSTICS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    };
    let count_diag_warns = |records: &[String]| {
        records
            .iter()
            .filter(|record| record.starts_with("WARN ") && record.contains("yard_ui"))
            .count()
    };

    tracing::subscriber::with_default(trace.clone(), || {
        // List A: rows 1 and 3 share `SECRET_DUP_ID` in the same frame across multiple draws.
        let mut app_a = cx.new_app();
        let list_a = app_a.update(|cx| {
            yard_ui::init(cx);
            cx.new(|cx| {
                VirtualList::new(
                    SECRET_LIST_A,
                    "Duplicate IDs A",
                    10,
                    |index, _| {
                        if index == 1 || index == 3 {
                            ElementId::Name(SECRET_DUP_ID.into())
                        } else {
                            ElementId::Name(format!("{SECRET_UNIQUE_PREFIX}-{index}").into())
                        }
                    },
                    |index, _, _, _| {
                        VirtualListRow::new(
                            div()
                                .debug_selector(move || format!("ROW/{index}"))
                                .w_full()
                                .h(px(30.))
                                .child(Label::new(format!("Row {index}"))),
                        )
                    },
                    cx,
                )
            })
        });
        let mut visual_a = open_list(&mut app_a, list_a, 320., 180.);
        draw(&mut visual_a);
        draw(&mut visual_a);

        // The list keeps drawing all visible rows despite duplicate ids.
        for selector in ["ROW/0", "ROW/1", "ROW/2", "ROW/3", "ROW/4"] {
            assert!(
                visual_a.debug_bounds(selector).is_some(),
                "list with duplicate ids must keep drawing {selector}"
            );
        }
        let diag_a = snapshot_diagnostics();
        assert_eq!(
            count_diag_warns(&diag_a),
            1,
            "duplicate row ids across multiple draws of one list must log exactly one WARN: {diag_a:?}"
        );

        // List B: a separate list instance with duplicate ids logs its own single WARN.
        let mut app_b = cx.new_app();
        let list_b = app_b.update(|cx| {
            yard_ui::init(cx);
            cx.new(|cx| {
                VirtualList::new(
                    SECRET_LIST_B,
                    "Duplicate IDs B",
                    10,
                    |index, _| {
                        if index == 0 || index == 2 {
                            ElementId::Name(SECRET_DUP_ID.into())
                        } else {
                            ElementId::Name(format!("{SECRET_UNIQUE_PREFIX}-b-{index}").into())
                        }
                    },
                    |index, _, _, _| {
                        VirtualListRow::new(
                            div()
                                .debug_selector(move || format!("ROW/{index}"))
                                .w_full()
                                .h(px(30.)),
                        )
                    },
                    cx,
                )
            })
        });
        let mut visual_b = open_list(&mut app_b, list_b, 320., 180.);
        draw(&mut visual_b);
        assert!(
            visual_b.debug_bounds("ROW/0").is_some() && visual_b.debug_bounds("ROW/2").is_some(),
            "second list with duplicate ids must keep drawing"
        );
        let diag_b = snapshot_diagnostics();
        assert_eq!(
            count_diag_warns(&diag_b),
            2,
            "each list with duplicate ids must log its own single WARN (one per list): {diag_b:?}"
        );
    });

    let capture = trace.0.lock().unwrap();
    let diagnostics = snapshot_diagnostics();

    let trace_warns: Vec<_> = capture
        .lines
        .iter()
        .filter(|line| line.target.contains("virtual_list") && line.level == Level::WARN)
        .collect();
    assert!(
        trace_warns.len() >= 2,
        "each list with duplicate row ids must also log a WARN in the lifecycle trace: {trace_warns:?}"
    );
    let trace_errors: Vec<_> = capture
        .lines
        .iter()
        .filter(|line| line.target.starts_with("yard_ui") && line.level == Level::ERROR)
        .collect();
    assert!(
        trace_errors.is_empty(),
        "duplicate row ids must be WARN, not ERROR: {trace_errors:?}"
    );
    assert!(
        diagnostics
            .iter()
            .all(|record| !(record.starts_with("ERROR ") && record.contains("yard_ui"))),
        "duplicate row ids must not log diagnostic ERRORs: {diagnostics:?}"
    );

    let serialized = format!("{capture:?}\n{diagnostics:?}");
    for secret in [
        SECRET_DUP_ID,
        SECRET_UNIQUE_PREFIX,
        SECRET_LIST_A,
        SECRET_LIST_B,
    ] {
        assert!(
            !serialized.contains(secret),
            "row/list id {secret:?} must not leak into logs: {serialized}"
        );
    }
}

#[gpui::test]
fn duplicate_row_ids_log_at_most_one_trace_warn_per_frame_and_one_diagnostic_per_list(
    cx: &mut TestAppContext,
) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    const SECRET_DUP_TWO: &str = "secret-dup-two-rows-id";
    const SECRET_DUP_MULTI_A: &str = "secret-dup-multi-a-id";
    const SECRET_DUP_MULTI_B: &str = "secret-dup-multi-b-id";
    const SECRET_UNIQUE_PREFIX: &str = "secret-unique-per-frame-id";
    const SECRET_LIST_TWO: &str = "secret-dup-two-list";
    const SECRET_LIST_MULTI: &str = "secret-dup-multi-list";

    let trace = Trace::default();
    init_diagnostics();

    let snapshot_diagnostics = || {
        DIAGNOSTICS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    };
    let count_diag_warns = |records: &[String]| {
        records
            .iter()
            .filter(|record| record.starts_with("WARN ") && record.contains("yard_ui"))
            .count()
    };
    let count_trace_warns_since = |start: usize| {
        trace.0.lock().unwrap().lines[start..]
            .iter()
            .filter(|line| line.target.contains("virtual_list") && line.level == Level::WARN)
            .count()
    };

    tracing::subscriber::with_default(trace.clone(), || {
        // 1. Two built rows sharing an id, redrawn several frames:
        //    diagnostic log has exactly one WARN for the list, and each frame emits at most
        //    one lifecycle trace WARN.
        let mut app_a = cx.new_app();
        let list_a = app_a.update(|cx| {
            yard_ui::init(cx);
            cx.new(|cx| {
                VirtualList::new(
                    SECRET_LIST_TWO,
                    "Two duplicate rows",
                    10,
                    |index, _| {
                        if index == 1 || index == 3 {
                            ElementId::Name(SECRET_DUP_TWO.into())
                        } else {
                            ElementId::Name(format!("{SECRET_UNIQUE_PREFIX}-a-{index}").into())
                        }
                    },
                    |index, _, _, _| {
                        VirtualListRow::new(
                            div()
                                .debug_selector(move || format!("ROW/{index}"))
                                .w_full()
                                .h(px(30.)),
                        )
                    },
                    cx,
                )
            })
        });

        let start = trace.0.lock().unwrap().lines.len();
        let mut visual_a = open_list(&mut app_a, list_a, 320., 180.);
        let open_warns_a = count_trace_warns_since(start);
        assert!(
            open_warns_a <= 1,
            "opening frame with two duplicate rows must emit at most one trace WARN: got {open_warns_a}"
        );
        let mut total_warns_a = open_warns_a;

        for frame in 1..=3 {
            let start = trace.0.lock().unwrap().lines.len();
            draw_once(&mut visual_a);
            let warns = count_trace_warns_since(start);
            assert!(
                warns <= 1,
                "redraw frame {frame} with two duplicate rows must emit at most one trace WARN: got {warns}"
            );
            total_warns_a += warns;
        }
        assert!(
            total_warns_a >= 1,
            "list with two duplicate rows must emit duplicate WARN in the lifecycle trace"
        );
        assert!(
            visual_a.debug_bounds("ROW/1").is_some() && visual_a.debug_bounds("ROW/3").is_some(),
            "list with two duplicate rows must keep drawing both rows"
        );
        let diag_after_a = snapshot_diagnostics();
        assert_eq!(
            count_diag_warns(&diag_after_a),
            1,
            "list with two duplicate rows redrawn several frames must log exactly one diagnostic WARN: {diag_after_a:?}"
        );

        // 2. Multiple duplicates in the same frame (two pairs + a third sharing one id),
        //    redrawn several frames: still one diagnostic WARN for this list, and at most one
        //    lifecycle trace WARN per frame (not one per duplicate).
        let mut app_b = cx.new_app();
        let list_b = app_b.update(|cx| {
            yard_ui::init(cx);
            cx.new(|cx| {
                VirtualList::new(
                    SECRET_LIST_MULTI,
                    "Multiple duplicate rows",
                    10,
                    |index, _| match index {
                        0 | 1 | 4 => ElementId::Name(SECRET_DUP_MULTI_A.into()),
                        2 | 3 => ElementId::Name(SECRET_DUP_MULTI_B.into()),
                        _ => ElementId::Name(format!("{SECRET_UNIQUE_PREFIX}-b-{index}").into()),
                    },
                    |index, _, _, _| {
                        VirtualListRow::new(
                            div()
                                .debug_selector(move || format!("ROW/{index}"))
                                .w_full()
                                .h(px(30.)),
                        )
                    },
                    cx,
                )
            })
        });

        let start = trace.0.lock().unwrap().lines.len();
        let mut visual_b = open_list(&mut app_b, list_b, 320., 180.);
        let open_warns_b = count_trace_warns_since(start);
        assert!(
            open_warns_b <= 1,
            "opening frame with multiple duplicate rows must emit at most one trace WARN (not one per duplicate): got {open_warns_b}"
        );
        let mut total_warns_b = open_warns_b;

        for frame in 1..=3 {
            let start = trace.0.lock().unwrap().lines.len();
            draw_once(&mut visual_b);
            let warns = count_trace_warns_since(start);
            assert!(
                warns <= 1,
                "redraw frame {frame} with multiple duplicate rows must emit at most one trace WARN (not one per duplicate): got {warns}"
            );
            total_warns_b += warns;
        }
        assert!(
            total_warns_b >= 1,
            "list with multiple duplicate rows must emit duplicate WARN in the lifecycle trace"
        );
        for selector in ["ROW/0", "ROW/1", "ROW/2", "ROW/3", "ROW/4"] {
            assert!(
                visual_b.debug_bounds(selector).is_some(),
                "list with multiple duplicate rows must keep drawing {selector}"
            );
        }
        let diag_after_b = snapshot_diagnostics();
        assert_eq!(
            count_diag_warns(&diag_after_b),
            2,
            "second list with duplicate rows must add exactly one diagnostic WARN (one per list): {diag_after_b:?}"
        );
    });

    let capture = trace.0.lock().unwrap();
    let diagnostics = snapshot_diagnostics();
    let trace_errors: Vec<_> = capture
        .lines
        .iter()
        .filter(|line| line.target.starts_with("yard_ui") && line.level == Level::ERROR)
        .collect();
    assert!(
        trace_errors.is_empty(),
        "duplicate row ids must be WARN, not ERROR: {trace_errors:?}"
    );
    assert!(
        diagnostics
            .iter()
            .all(|record| !(record.starts_with("ERROR ") && record.contains("yard_ui"))),
        "duplicate row ids must not log diagnostic ERRORs: {diagnostics:?}"
    );

    let serialized = format!("{capture:?}\n{diagnostics:?}");
    for secret in [
        SECRET_DUP_TWO,
        SECRET_DUP_MULTI_A,
        SECRET_DUP_MULTI_B,
        SECRET_UNIQUE_PREFIX,
        SECRET_LIST_TWO,
        SECRET_LIST_MULTI,
    ] {
        assert!(
            !serialized.contains(secret),
            "row/list id {secret:?} must not leak into logs: {serialized}"
        );
    }
}
