// One tracing subscriber and diagnostic logger own this test binary.
#[allow(dead_code)]
#[path = "support/text_area.rs"]
mod support;

#[allow(dead_code)]
#[path = "support/text_area_text_system.rs"]
mod text_system;

use gpui::{TestAppContext, px};
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use support::Fixture;
use tracing::{Level, Metadata, Subscriber, field::Visit, span, subscriber::Interest};

static TRACE_LOCK: Mutex<()> = Mutex::new(());

type Fields = BTreeMap<String, String>;

#[derive(Default)]
struct Values(Fields);

impl Visit for Values {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().to_owned(), format!("{value:?}"));
    }
}

#[derive(Debug)]
struct Entry {
    name: &'static str,
    target: &'static str,
    level: Level,
    fields: Fields,
    parents: Vec<u64>,
}

impl Entry {
    fn new(metadata: &Metadata<'static>, fields: Values, parents: Vec<u64>) -> Self {
        Self {
            name: metadata.name(),
            target: metadata.target(),
            level: *metadata.level(),
            fields: fields.0,
            parents,
        }
    }
}

#[derive(Default)]
struct Captured {
    spans: BTreeMap<u64, Entry>,
    entered: Vec<u64>,
    events: Vec<Entry>,
}

#[derive(Clone)]
struct Trace {
    captured: Arc<Mutex<Captured>>,
    max_level: Level,
}

impl Default for Trace {
    fn default() -> Self {
        Self::at_level(Level::TRACE)
    }
}

impl Trace {
    fn at_level(max_level: Level) -> Self {
        Self {
            captured: Arc::default(),
            max_level,
        }
    }
}

impl Subscriber for Trace {
    fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
        Interest::sometimes()
    }

    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        *metadata.level() <= self.max_level
    }

    fn new_span(&self, attributes: &span::Attributes<'_>) -> span::Id {
        let mut values = Values::default();
        attributes.record(&mut values);
        let mut data = self.captured.lock().unwrap();
        let id = data.spans.len() as u64 + 1;
        let parents = data.entered.clone();
        data.spans
            .insert(id, Entry::new(attributes.metadata(), values, parents));
        span::Id::from_u64(id)
    }

    fn record(&self, id: &span::Id, values: &span::Record<'_>) {
        let mut fields = Values::default();
        values.record(&mut fields);
        self.captured
            .lock()
            .unwrap()
            .spans
            .get_mut(&id.into_u64())
            .unwrap()
            .fields
            .extend(fields.0);
    }

    fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let mut fields = Values::default();
        event.record(&mut fields);
        let mut data = self.captured.lock().unwrap();
        let parents = data.entered.clone();
        data.events
            .push(Entry::new(event.metadata(), fields, parents));
    }

    fn enter(&self, id: &span::Id) {
        self.captured.lock().unwrap().entered.push(id.into_u64());
    }

    fn exit(&self, id: &span::Id) {
        assert_eq!(
            self.captured.lock().unwrap().entered.pop(),
            Some(id.into_u64())
        );
    }
}

#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&Diagnostics).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

struct Diagnostics;
static DIAGNOSTICS: Mutex<Vec<String>> = Mutex::new(Vec::new());

impl log::Log for Diagnostics {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        DIAGNOSTICS.lock().unwrap().push(record.args().to_string());
    }

    fn flush(&self) {}
}

#[gpui::test]
fn text_area_operations_log_lengths_and_kinds_without_leaking_text(cx: &mut TestAppContext) {
    let _guard = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    const SET: &str = "secretSetJc7";
    const TYPED: &str = "secretTypeQw8";
    const CLIPBOARD: &str = "secretClipboardVp4";
    const PREEDIT: &str = "secretPreeditKd3";
    const COMMIT: &str = "secretCommitFn9";
    const ERROR: &str = "secretRasterizerErrorHt5";
    const SELECTION: &str = "secretAccessibilitySelectionYk6";

    let mut f = Fixture::new(cx, 240., Some(2), false);
    let trace = Trace::default();
    tracing::subscriber::with_default(trace.clone(), || {});
    tracing::subscriber::with_default(trace.clone(), || {
        f.set_text(SET);
        f.type_chunk(TYPED);
        f.keys("enter");
        f.paste(CLIPBOARD);
        f.keys("backspace");
        f.shortcut("a");
        f.shortcut("c");
        f.shortcut("x");
        f.shortcut("z");
        f.shortcut("shift-z");
        f.mark(PREEDIT);
        f.commit(COMMIT);
        f.shortcut("enter");
        assert_eq!(f.text(), COMMIT);
    });

    {
        let data = trace.captured.lock().unwrap();
        for name in ["text-area-set", "text-area-confirm"] {
            let groups: Vec<_> = data
                .spans
                .values()
                .filter(|span| span.name == name)
                .collect();
            assert_eq!(groups.len(), 1, "one {name} group");
            assert_eq!(groups[0].level, Level::INFO);
        }
        for kind in [
            "type", "newline", "paste", "cut", "delete", "undo", "redo", "ime",
        ] {
            let groups: Vec<_> = data
                .spans
                .iter()
                .filter_map(|(id, span)| {
                    (span.name == "text-area-edit"
                        && span
                            .fields
                            .get("kind")
                            .is_some_and(|field| field.trim_matches('"') == kind))
                    .then_some(*id)
                })
                .collect();
            assert!(
                !groups.is_empty(),
                "missing text-area-edit group for {kind}"
            );
            assert!(
                groups.iter().all(|id| data.spans[id].level == Level::TRACE),
                "{kind}"
            );
            assert!(
                data.events.iter().any(|event| {
                    event.level == Level::TRACE
                        && event.parents.iter().any(|id| groups.contains(id))
                        && event.fields.iter().any(|(key, value)| {
                            (key.contains("len") || key.contains("bytes"))
                                && value.parse::<usize>().is_ok()
                        })
                }),
                "missing byte lengths in a trace event for {kind}"
            );
        }
    }

    f.set_text(&format!("{SET}\n{}", "several lines\n".repeat(8)));
    f.wheel(-10_000.);
    let (first_span, first_event) = {
        let data = trace.captured.lock().unwrap();
        (data.spans.len() as u64 + 1, data.events.len())
    };
    tracing::subscriber::with_default(trace.clone(), || {
        f.wheel(80.);
        f.host.update(&mut f.cx, |host, cx| {
            host.width = px(150.);
            cx.notify();
        });
        f.draw();
        for _ in 0..4 {
            f.cx.executor().advance_clock(Duration::from_millis(550));
            f.draw();
        }
    });
    {
        let data = trace.captured.lock().unwrap();
        let mut frame_entries = data
            .spans
            .range(first_span..)
            .map(|(_, span)| span)
            .chain(data.events[first_event..].iter())
            .filter(|entry| entry.target.contains("text_area"))
            .peekable();
        assert!(
            frame_entries.peek().is_some(),
            "frame actions emitted no TextArea trace"
        );
        for entry in frame_entries {
            assert_eq!(
                entry.level,
                Level::TRACE,
                "frame work at elevated level: {entry:?}"
            );
        }
    }

    let backend = Arc::new(text_system::TestTextSystem::BrokenRasterizer {
        private_error: ERROR,
        attempts: AtomicUsize::new(0),
    });
    let mut fault_cx =
        TestAppContext::build_with_text_system(cx.dispatcher.clone(), None, backend.clone());
    let mut fault = Fixture::new(&mut fault_cx, 240., Some(2), false);
    tracing::subscriber::with_default(trace.clone(), || fault.set_text("x"));
    let text_system::TestTextSystem::BrokenRasterizer { attempts, .. } = &*backend else {
        unreachable!();
    };
    assert!(
        attempts.load(Ordering::Relaxed) > 0,
        "paint reached the failing backend"
    );

    f.set_text(SELECTION);
    f.update(|area, window, _| area.a11y_runs(window));
    for (anchor, focus) in [((usize::MAX, 0), (0, 0)), ((0, 0), (0, usize::MAX))] {
        let start = trace.captured.lock().unwrap().events.len();
        tracing::subscriber::with_default(trace.clone(), || {
            assert!(
                !f.update(|area, window, cx| area.set_a11y_selection(anchor, focus, window, cx))
            );
        });
        let data = trace.captured.lock().unwrap();
        assert!(
            data.events[start..]
                .iter()
                .any(|entry| { entry.target.contains("text_area") && entry.level == Level::INFO }),
            "an invalid accessibility selection emits an INFO refusal"
        );
    }

    // Publish IDs for the drawn revision, then replace the value after its
    // old layout is painted. TestPlatform otherwise redraws on each update.
    use gpui::accesskit::{Role, TextPosition, TextSelection};
    f.host.update(&mut f.cx, |host, cx| {
        host.width = px(400.);
        cx.notify();
    });
    f.set_text(&format!("{SELECTION}\nsecond\nthird"));
    let old_tree = f.update(|area, window, _| area.a11y_tree_update(window));
    let old_second = old_tree
        .nodes
        .iter()
        .find_map(|(_, node)| (node.role() == Role::MultilineTextInput).then(|| node.children()[1]))
        .unwrap();
    let request = TextSelection {
        anchor: TextPosition {
            node: old_second,
            character_index: 0,
        },
        focus: TextPosition {
            node: old_second,
            character_index: 6,
        },
    };
    let changed = format!("inserted\n{SELECTION}\nsecond\nthird");
    f.host.update(&mut f.cx, |host, cx| {
        host.replace_during_paint = Some(changed.clone());
        cx.notify();
    });
    assert_eq!(f.text(), changed);
    let before = (
        f.read(yard_ui::TextArea::selection),
        f.caret(),
        f.read(yard_ui::TextArea::scroll_y),
        f.changed.get(),
    );
    let start = trace.captured.lock().unwrap().events.len();
    tracing::subscriber::with_default(trace.clone(), || {
        assert!(!f.update(|area, window, cx| area.set_a11y_selection_by_id(request, window, cx)));
    });
    assert!(
        trace.captured.lock().unwrap().events[start..]
            .iter()
            .any(|entry| { entry.target.contains("text_area") && entry.level == Level::INFO })
    );
    assert_eq!(f.text(), changed);
    assert_eq!(
        (
            f.read(yard_ui::TextArea::selection),
            f.caret(),
            f.read(yard_ui::TextArea::scroll_y),
            f.changed.get()
        ),
        before
    );

    f.draw();
    f.update(|area, window, _| area.a11y_tree_update(window));
    let before = f.read(yard_ui::TextArea::selection);
    if f.update(|area, window, cx| area.set_a11y_selection_by_id(request, window, cx)) {
        let selected = f.read(yard_ui::TextArea::selection);
        assert_eq!(f.text().get(selected), Some("second"));
    } else {
        assert_eq!(f.read(yard_ui::TextArea::selection), before);
    }

    let reflow_text = format!("stable\n{}", "abcdefghijklmnopqrstuvwxyz".repeat(3));
    f.set_text(&reflow_text);
    let published_runs = |f: &mut Fixture| {
        let update = f.update(|area, window, _| area.a11y_tree_update(window));
        let parent = update
            .nodes
            .iter()
            .find(|(_, node)| node.role() == Role::MultilineTextInput)
            .unwrap();
        parent
            .1
            .children()
            .iter()
            .map(|id| {
                let node = &update
                    .nodes
                    .iter()
                    .find(|(candidate, _)| candidate == id)
                    .unwrap()
                    .1;
                (*id, node.value().unwrap().to_owned())
            })
            .collect::<Vec<_>>()
    };
    let old = published_runs(&mut f);
    let old_position = TextPosition {
        node: old[1].0,
        character_index: 3,
    };
    let old_request = TextSelection {
        anchor: old_position,
        focus: old_position,
    };
    f.host.update(&mut f.cx, |host, cx| {
        host.width = px(140.);
        cx.notify();
    });
    f.draw();
    let new = published_runs(&mut f);
    assert_eq!(old[0], new[0], "the unchanged earlier run keeps its ID");
    assert_eq!(old[0].1, "stable\n");
    assert!(old[1].1.starts_with(&new[1].1) && old[1].1.len() > new[1].1.len());
    let state = |f: &mut Fixture| {
        (
            f.read(yard_ui::TextArea::selection),
            f.read(yard_ui::TextArea::selection_reversed),
            f.caret(),
            f.read(yard_ui::TextArea::scroll_y),
            f.read(yard_ui::TextArea::undo_len),
            f.changed.get(),
        )
    };
    let before = state(&mut f);
    let start = trace.captured.lock().unwrap().events.len();
    tracing::subscriber::with_default(trace.clone(), || {
        assert!(
            !f.update(|area, window, cx| area.set_a11y_selection_by_id(old_request, window, cx)),
            "the old second-run ID is stale after republishing a different byte span"
        );
    });
    assert!(
        trace.captured.lock().unwrap().events[start..]
            .iter()
            .any(|entry| { entry.target.contains("text_area") && entry.level == Level::INFO })
    );
    assert_eq!(state(&mut f), before);
    assert_eq!(f.text(), reflow_text);

    let data = trace.captured.lock().unwrap();
    let tracing_output = format!("{:?} {:?}", data.spans, data.events);
    let diagnostic_output = DIAGNOSTICS.lock().unwrap().join("\n");
    assert!(
        diagnostic_output.contains("could not paint text area"),
        "expected a paint diagnostic"
    );
    for (source, secret) in [
        ("set_text", SET),
        ("typing", TYPED),
        ("clipboard", CLIPBOARD),
        ("preedit", PREEDIT),
        ("commit", COMMIT),
        ("backend error", ERROR),
        ("accessibility selection", SELECTION),
    ] {
        assert!(
            !tracing_output.contains(secret) && !diagnostic_output.contains(secret),
            "{source} leaked to tracing: {}, to diagnostics: {}",
            tracing_output.contains(secret),
            diagnostic_output.contains(secret),
        );
    }
    drop(data);

    let info_trace = Trace::at_level(Level::INFO);
    tracing::subscriber::with_default(info_trace.clone(), || {
        f.set_text("info level check");
        f.type_chunk("x");
        f.keys("enter");
        f.paste("y");
        f.keys("backspace");
        f.shortcut("a");
        f.shortcut("x");
        f.shortcut("z");
        f.shortcut("shift-z");
        f.mark("p");
        f.commit("c");
        f.shortcut("enter");
    });
    let info_data = info_trace.captured.lock().unwrap();
    assert!(
        info_data
            .spans
            .values()
            .any(|span| span.name == "text-area-set" && span.level == Level::INFO),
        "info capture must still see text-area-set"
    );
    assert!(
        info_data
            .spans
            .values()
            .any(|span| span.name == "text-area-confirm" && span.level == Level::INFO),
        "info capture must still see text-area-confirm"
    );
    assert!(
        info_data
            .spans
            .values()
            .all(|span| span.name != "text-area-edit"),
        "info capture must not see any text-area-edit group: {:?}",
        info_data.spans
    );
    assert!(
        info_data.events.iter().all(|event| {
            event.level <= Level::INFO
                && !matches!(
                    event.fields.get("message").map(String::as_str),
                    Some("edited" | "history" | "composing" | "composition ended")
                )
        }),
        "info capture must not see text-area-edit step events: {:?}",
        info_data.events
    );
}

#[gpui::test]
fn each_new_deletion_key_logs_text_area_edit_delete_with_lengths(cx: &mut TestAppContext) {
    let _guard = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    const SECRET: &str = "secretDeleteMn2";
    #[cfg(target_os = "macos")]
    let keys: &[(&str, &str)] = &[
        ("shift-backspace", "alpha beta"),
        ("alt-backspace", "alpha beta"),
        ("alt-delete", "alpha beta"),
        ("cmd-backspace", "alpha\nbeta"),
    ];
    #[cfg(not(target_os = "macos"))]
    let keys: &[(&str, &str)] = &[
        ("shift-backspace", "alpha beta"),
        ("ctrl-backspace", "alpha beta"),
        ("ctrl-delete", "alpha beta"),
    ];

    let mut f = Fixture::new(cx, 240., Some(4), false);
    let mut failures = Vec::new();
    for &(key, sample) in keys {
        let initial = format!("{SECRET} {sample}");
        f.set_text(&initial);
        if key.ends_with("delete") {
            f.update(|area, window, cx| {
                use gpui::EntityInputHandler as _;
                area.set_selected_text_range(0..0, window, cx);
            });
        }
        let trace = Trace::default();
        tracing::subscriber::with_default(trace.clone(), || {
            f.keys(key);
        });
        if f.text() == initial {
            failures.push(format!("{key}: did not delete text"));
            continue;
        }
        let data = trace.captured.lock().unwrap();
        let groups: Vec<_> = data
            .spans
            .iter()
            .filter_map(|(id, span)| {
                (span.name == "text-area-edit"
                    && span
                        .fields
                        .get("kind")
                        .is_some_and(|field| field.trim_matches('"') == "delete"))
                .then_some(*id)
            })
            .collect();
        if groups.is_empty() {
            failures.push(format!(
                "{key}: missing text-area-edit{{kind=delete}} group"
            ));
            continue;
        }
        if !groups.iter().all(|id| data.spans[id].level == Level::TRACE) {
            failures.push(format!(
                "{key}: text-area-edit{{kind=delete}} must be TRACE"
            ));
        }
        if !data.events.iter().any(|event| {
            event.level == Level::TRACE
                && event.parents.iter().any(|id| groups.contains(id))
                && event.fields.iter().any(|(name, value)| {
                    (name.contains("len") || name.contains("bytes"))
                        && value.parse::<usize>().is_ok()
                })
        }) {
            failures.push(format!(
                "{key}: missing byte length trace event inside text-area-edit{{kind=delete}}"
            ));
        }
        let output = format!("{:?} {:?}", data.spans, data.events);
        if output.contains(SECRET) {
            failures.push(format!("{key}: leaked text into tracing output"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
#[ignore = "GPUI's test platform cannot dispatch AccessKit SetValue"]
fn native_set_value_trace_uses_the_a11y_kind_and_excludes_the_value() {
    // Capture lifecycle.jsonl from a native adapter SetValue to this exact
    // sentinel, after the editable TextArea has been drawn.
    const SENTINEL: &str = "secretNativeSetterXf2";
    let dir = std::env::var_os("TEXT_AREA_A11Y_DUMPS").expect("set TEXT_AREA_A11Y_DUMPS");
    let path = std::path::PathBuf::from(dir).join("lifecycle.jsonl");
    let trace = std::fs::read_to_string(&path).expect("read native lifecycle trace");
    assert!(
        !trace.contains(SENTINEL),
        "an accessibility value reached the trace"
    );
    let entries: Vec<serde_json::Value> = trace
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("one lifecycle JSON entry per line"))
        .collect();
    let group = entries
        .iter()
        .find(|entry| {
            entry["kind"] == "group-start"
                && entry["name"] == "text-area-edit"
                && entry["fields"]["kind"] == "a11y"
        })
        .expect("SetValue opens a text-area-edit group with kind a11y");
    assert!(
        entries.iter().any(|entry| {
            entry["kind"] == "line"
                && entry["group"] == group["id"]
                && entry["level"] == "TRACE"
                && entry["fields"].as_object().is_some_and(|fields| {
                    fields.iter().any(|(key, value)| {
                        (key.contains("len") || key.contains("bytes"))
                            && value.as_u64().or_else(|| value.as_str()?.parse().ok())
                                == Some(SENTINEL.len() as u64)
                    })
                })
        }),
        "SetValue logs the byte length at trace inside the group"
    );
}
