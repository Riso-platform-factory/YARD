#[path = "support/file_drop.rs"]
#[expect(
    dead_code,
    reason = "the shared fixture also defines the accessible refusal text"
)]
mod support;

use gpui::{FileDropEvent, TestAppContext};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use support::{LABEL, Target, draw, enter, init, submit};
use tracing::{Event, Level, Metadata, Subscriber, field, span};
use yard_ui::drag_drop::FileDropTarget;
static DIAGNOSTICS: Mutex<Vec<(log::Level, String)>> = Mutex::new(Vec::new());

#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&Diagnostics).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

struct Diagnostics;

impl log::Log for Diagnostics {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        DIAGNOSTICS.lock().unwrap().push((
            record.level(),
            format!("{} {}", record.target(), record.args()),
        ));
    }

    fn flush(&self) {}
}

#[derive(Default, Debug)]
struct Fields(BTreeMap<String, String>);

impl field::Visit for Fields {
    fn record_str(&mut self, field: &field::Field, value: &str) {
        self.0.insert(field.name().into(), value.into());
    }

    fn record_debug(&mut self, field: &field::Field, value: &dyn std::fmt::Debug) {
        self.record_str(field, &format!("{value:?}"));
    }
}

#[derive(Debug)]
struct Group {
    name: String,
    target: String,
    level: Level,
    fields: Fields,
}

#[derive(Debug)]
struct Line {
    group: Option<span::Id>,
    target: String,
    level: Level,
    fields: Fields,
}

#[derive(Default)]
struct Captured {
    groups: Vec<Group>,
    entered: Vec<span::Id>,
    lines: Vec<Line>,
}

#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Captured>>);

impl Subscriber for Trace {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attrs: &span::Attributes<'_>) -> span::Id {
        let mut fields = Fields::default();
        attrs.record(&mut fields);
        let mut trace = self.0.lock().unwrap();
        let metadata = attrs.metadata();
        trace.groups.push(Group {
            name: metadata.name().into(),
            target: metadata.target().into(),
            level: *metadata.level(),
            fields,
        });
        span::Id::from_u64(trace.groups.len() as u64)
    }

    // The lifecycle trace snapshots fields when a group opens.
    fn record(&self, _: &span::Id, _: &span::Record<'_>) {}

    fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        let mut trace = self.0.lock().unwrap();
        let group = event.parent().cloned().or_else(|| {
            if event.is_contextual() {
                trace.entered.last().cloned()
            } else {
                None
            }
        });
        trace.lines.push(Line {
            group,
            target: event.metadata().target().into(),
            level: *event.metadata().level(),
            fields,
        });
    }

    fn enter(&self, id: &span::Id) {
        self.0.lock().unwrap().entered.push(id.clone());
    }

    fn exit(&self, id: &span::Id) {
        assert_eq!(self.0.lock().unwrap().entered.pop().as_ref(), Some(id));
    }
}

// This binary contains the only test that installs the diagnostic logger.
#[gpui::test]
fn file_drop_logs_counts_fixed_results_and_hover_without_paths(cx: &mut TestAppContext) {
    init(cx);
    let fixture = tempfile::Builder::new()
        .prefix("private-drop-directory-67bd")
        .tempdir()
        .unwrap();
    let accepted = fixture.path().join("private-drop-accepted-328a.png");
    let refused = fixture
        .path()
        .join("private-drop-refused-e251.private-suffix");
    for path in [&accepted, &refused] {
        std::fs::write(path, []).unwrap();
    }
    let target = Target::new(
        cx,
        FileDropTarget::new("artwork", LABEL).with_suffixes([".png"]),
    );
    let mut visual = target.show(cx);

    let trace = Trace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        enter(&mut visual, std::slice::from_ref(&accepted));
        visual.simulate_event(FileDropEvent::Exited);
        draw(&mut visual);
        enter(&mut visual, std::slice::from_ref(&accepted));
        submit(&mut visual);
        enter(&mut visual, &[accepted.clone(), refused.clone()]);
        submit(&mut visual);
        assert_eq!(
            target.batches.borrow().as_slice(),
            &[vec![accepted.clone()]]
        );
    });

    let capture = trace.0.lock().unwrap();
    let groups: Vec<_> = capture
        .groups
        .iter()
        .enumerate()
        .filter(|(_, group)| group.name == "file-drop")
        .collect();
    let expected = [
        ("1", "ok", None),
        ("2", "refused", Some("unsupported-suffix")),
    ];
    assert_eq!(groups.len(), expected.len(), "one group per submission");
    for ((index, group), (files, result, reason)) in groups.into_iter().zip(expected) {
        assert_eq!(group.level, Level::INFO);
        assert_eq!(group.fields.0.get("files").map(String::as_str), Some(files));
        let id = span::Id::from_u64(index as u64 + 1);
        let mut lines = capture
            .lines
            .iter()
            .filter(|line| line.group.as_ref() == Some(&id));
        let end = lines.next_back().expect("file-drop completion line");
        assert_eq!(end.level, Level::DEBUG);
        assert_eq!(end.fields.0.get("result").map(String::as_str), Some(result));
        let reasons: Vec<_> = lines
            .filter_map(|line| {
                line.fields
                    .0
                    .get("reason")
                    .map(|reason| (line.level, reason.as_str()))
            })
            .collect();
        assert_eq!(
            reasons,
            reason
                .map(|reason| (Level::INFO, reason))
                .into_iter()
                .collect::<Vec<_>>()
        );
    }

    let hover: Vec<_> = capture
        .lines
        .iter()
        .filter(|line| {
            line.target.starts_with("yard_ui")
                && line
                    .fields
                    .0
                    .get("message")
                    .is_some_and(|message| message.contains("hover"))
        })
        .collect();
    assert!(hover.len() >= 2, "hover must log entering and leaving");
    assert!(hover.iter().all(|line| line.level == Level::TRACE));

    let private = [
        "private-drop-directory-67bd",
        "private-drop-accepted-328a.png",
        "private-drop-refused-e251.private-suffix",
        ".private-suffix",
        accepted.to_str().unwrap(),
        refused.to_str().unwrap(),
    ];
    let check = |record: &str| {
        for sentinel in private {
            assert!(
                !record.contains(sentinel),
                "private file information in log output"
            );
        }
    };
    for group in &capture.groups {
        check(&format!(
            "{} {} {:?}",
            group.target, group.name, group.fields
        ));
    }
    for line in &capture.lines {
        check(&format!("{} {:?}", line.target, line.fields));
    }
    for (_, record) in DIAGNOSTICS.lock().unwrap().iter() {
        check(record);
    }
}
