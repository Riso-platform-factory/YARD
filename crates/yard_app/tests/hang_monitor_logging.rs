//! `yard_log::start_hang_monitor` starts the hang monitor inside a `hang-monitor` group
//! with a `DEBUG` line carrying `threshold_ms` and `frame_budget_ms`
//! (C3 batch 7, YARD #173 item 2).
//!
//! This test captures `tracing` output and installs a process-wide diagnostic
//! logger, so it is alone in its file.

use gpui::TestAppContext;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};

static DIAGNOSTIC_ISSUES: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&Diagnostics).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

struct Diagnostics;

impl log::Log for Diagnostics {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.target().starts_with("yard")
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata())
            && matches!(record.level(), log::Level::Error | log::Level::Warn)
        {
            DIAGNOSTIC_ISSUES
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .push(format!(
                    "[{}:{}] {}",
                    record.level(),
                    record.target(),
                    record.args()
                ));
        }
    }

    fn flush(&self) {}
}

#[derive(Debug)]
enum Record {
    Group {
        id: tracing::span::Id,
        level: tracing::Level,
        name: &'static str,
        fields: Vec<(String, String)>,
    },
    Line {
        group: Option<tracing::span::Id>,
        level: tracing::Level,
        fields: Vec<(String, String)>,
    },
}

#[derive(Default)]
struct Fields(Vec<(String, String)>);

impl tracing::field::Visit for Fields {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.push((field.name().to_owned(), format!("{value:?}")));
    }
}

#[derive(Clone, Default)]
struct Capture {
    next_id: Arc<AtomicU64>,
    records: Arc<Mutex<Vec<Record>>>,
    stack: Arc<Mutex<Vec<tracing::span::Id>>>,
}

impl tracing::Subscriber for Capture {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attrs: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let id = tracing::span::Id::from_u64(self.next_id.fetch_add(1, Ordering::Relaxed) + 1);
        let mut fields = Fields::default();
        attrs.record(&mut fields);
        self.records.lock().unwrap().push(Record::Group {
            id: id.clone(),
            level: *attrs.metadata().level(),
            name: attrs.metadata().name(),
            fields: fields.0,
        });
        id
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        let group = self.stack.lock().unwrap().last().cloned();
        self.records.lock().unwrap().push(Record::Line {
            group,
            level: *event.metadata().level(),
            fields: fields.0,
        });
    }

    fn enter(&self, span: &tracing::span::Id) {
        self.stack.lock().unwrap().push(span.clone());
    }

    fn exit(&self, span: &tracing::span::Id) {
        let mut stack = self.stack.lock().unwrap();
        if let Some(pos) = stack.iter().rposition(|id| id == span) {
            stack.remove(pos);
        }
    }
}

fn has_absolute_path(text: &str) -> bool {
    text.starts_with('/')
        || text.contains(":\\")
        || text.contains("/Users/")
        || text.contains("/home/")
}

#[gpui::test]
fn start_hang_monitor_opens_hang_monitor_group_with_debug_thresholds(cx: &mut TestAppContext) {
    // GPUI waits for the real HangDetection thread to acknowledge its final flush at shutdown.
    cx.executor().allow_parking();
    let capture = Capture::default();
    let records = capture.records.clone();
    tracing::subscriber::with_default(capture, || {
        cx.update(yard_log::start_hang_monitor);
    });

    let records = records.lock().unwrap();
    let group_id = records
        .iter()
        .find_map(|record| match record {
            Record::Group {
                id, level, name, ..
            } if *name == "hang-monitor" => {
                assert_eq!(
                    *level,
                    tracing::Level::INFO,
                    "hang-monitor group must be at INFO"
                );
                Some(id.clone())
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("expected a hang-monitor group, got: {records:#?}"));

    let debug_line = records
        .iter()
        .find_map(|record| match record {
            Record::Line {
                group,
                level,
                fields,
            } if group.as_ref() == Some(&group_id)
                && *level == tracing::Level::DEBUG
                && fields.iter().any(|(k, _)| k == "threshold_ms")
                && fields.iter().any(|(k, _)| k == "frame_budget_ms") =>
            {
                Some(fields)
            }
            _ => None,
        })
        .unwrap_or_else(|| {
            panic!(
                "expected a DEBUG line inside hang-monitor with threshold_ms and frame_budget_ms, got: {records:#?}"
            )
        });

    let expected_threshold = if cfg!(debug_assertions) {
        "5000"
    } else {
        "100"
    };
    let expected_budget = if cfg!(debug_assertions) { "100" } else { "16" };
    let threshold = debug_line
        .iter()
        .find(|(k, _)| k == "threshold_ms")
        .map(|(_, v)| v.as_str())
        .unwrap();
    let budget = debug_line
        .iter()
        .find(|(k, _)| k == "frame_budget_ms")
        .map(|(_, v)| v.as_str())
        .unwrap();
    assert!(
        threshold.contains(expected_threshold),
        "unexpected threshold_ms={threshold:?} in {debug_line:?}"
    );
    assert!(
        budget.contains(expected_budget),
        "unexpected frame_budget_ms={budget:?} in {debug_line:?}"
    );

    for record in records.iter() {
        match record {
            Record::Group { name, fields, .. } => {
                assert!(!has_absolute_path(name), "absolute path in group {name:?}");
                for (k, v) in fields {
                    assert!(
                        !has_absolute_path(v),
                        "absolute path in group field {k}={v:?}"
                    );
                }
            }
            Record::Line { level, fields, .. } => {
                assert!(
                    !matches!(*level, tracing::Level::ERROR | tracing::Level::WARN),
                    "hang-monitor start must not log WARN or ERROR: {record:?}"
                );
                for (k, v) in fields {
                    assert!(
                        !has_absolute_path(v),
                        "absolute path in line field {k}={v:?}"
                    );
                }
            }
        }
    }

    let issues = DIAGNOSTIC_ISSUES.lock().unwrap();
    assert!(
        issues.is_empty(),
        "hang-monitor start emitted diagnostic WARN/ERROR: {issues:#?}"
    );
}
