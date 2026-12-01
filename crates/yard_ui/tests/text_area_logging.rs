#![cfg(feature = "dev")]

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

#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Captured>>);

impl Subscriber for Trace {
    fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
        Interest::sometimes()
    }

    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &span::Attributes<'_>) -> span::Id {
        let mut values = Values::default();
        attributes.record(&mut values);
        let mut data = self.0.lock().unwrap();
        let id = data.spans.len() as u64 + 1;
        let parents = data.entered.clone();
        data.spans
            .insert(id, Entry::new(attributes.metadata(), values, parents));
        span::Id::from_u64(id)
    }

    fn record(&self, id: &span::Id, values: &span::Record<'_>) {
        let mut fields = Values::default();
        values.record(&mut fields);
        self.0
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
        let mut data = self.0.lock().unwrap();
        let parents = data.entered.clone();
        data.events
            .push(Entry::new(event.metadata(), fields, parents));
    }

    fn enter(&self, id: &span::Id) {
        self.0.lock().unwrap().entered.push(id.into_u64());
    }

    fn exit(&self, id: &span::Id) {
        assert_eq!(self.0.lock().unwrap().entered.pop(), Some(id.into_u64()));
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
    const SET: &str = "secretSetJc7";
    const TYPED: &str = "secretTypeQw8";
    const CLIPBOARD: &str = "secretClipboardVp4";
    const PREEDIT: &str = "secretPreeditKd3";
    const COMMIT: &str = "secretCommitFn9";
    const ERROR: &str = "secretRasterizerErrorHt5";

    let mut f = Fixture::new(cx, 240., Some(2), false);
    let trace = Trace::default();
    tracing::subscriber::with_default(trace.clone(), || {});
    log::set_logger(&Diagnostics).unwrap();
    log::set_max_level(log::LevelFilter::Trace);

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
        let data = trace.0.lock().unwrap();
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
                groups.iter().all(|id| data.spans[id].level == Level::INFO),
                "{kind}"
            );
            assert!(
                data.events.iter().any(|event| {
                    event.level == Level::DEBUG
                        && event.parents.iter().any(|id| groups.contains(id))
                        && event.fields.iter().any(|(key, value)| {
                            (key.contains("len") || key.contains("bytes"))
                                && value.parse::<usize>().is_ok()
                        })
                }),
                "missing byte lengths in a debug event for {kind}"
            );
        }
    }

    f.set_text(&format!("{SET}\n{}", "several lines\n".repeat(8)));
    f.wheel(-10_000.);
    let (first_span, first_event) = {
        let data = trace.0.lock().unwrap();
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
        let data = trace.0.lock().unwrap();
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

    let data = trace.0.lock().unwrap();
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
    ] {
        assert!(
            !tracing_output.contains(secret) && !diagnostic_output.contains(secret),
            "{source} leaked to tracing: {}, to diagnostics: {}",
            tracing_output.contains(secret),
            diagnostic_output.contains(secret),
        );
    }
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
                && entry["level"] == "DEBUG"
                && entry["fields"].as_object().is_some_and(|fields| {
                    fields.iter().any(|(key, value)| {
                        (key.contains("len") || key.contains("bytes"))
                            && value.as_u64().or_else(|| value.as_str()?.parse().ok())
                                == Some(SENTINEL.len() as u64)
                    })
                })
        }),
        "SetValue logs the byte length at debug inside the group"
    );
}
