//! One test owns every captured callsite; no subscriber is installed globally.
use std::sync::{Arc, Mutex};
use std::time::Duration;
use yard_paths::{Paths, ProfileLockError, take_profile_lock, take_profile_lock_waiting};

type Lines = Arc<Mutex<Vec<String>>>;
type Groups = Arc<Mutex<Vec<(u64, String)>>>;

#[derive(Clone, Default)]
struct Trace {
    lines: Lines,
    groups: Groups,
}

#[derive(Default)]
struct Fields(String);
impl tracing::field::Visit for Fields {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        use std::fmt::Write as _;
        write!(self.0, " {}={value:?}", field.name()).unwrap();
    }
}

impl Trace {
    fn event_line(&self, level: impl std::fmt::Display, fields: &str) {
        let group = self.groups.lock().unwrap().last().cloned();
        self.lines.lock().unwrap().push(format!(
            "{}: {level}{fields}",
            group.map(|(_, name)| name).unwrap_or_default(),
        ));
    }
}

// Capture log records using the same thread-local subscriber as tracing events,
// preserving both their actual level and the entered profile-lock group.
struct CaptureLog;
impl log::Log for CaptureLog {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }
    fn log(&self, record: &log::Record<'_>) {
        tracing::dispatcher::get_default(|dispatch| {
            if let Some(trace) = dispatch.downcast_ref::<Trace>() {
                trace.event_line(record.level(), &format!(" message={}", record.args()));
            }
        });
    }
    fn flush(&self) {}
}

impl tracing::Subscriber for Trace {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, attributes: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let mut fields = Fields::default();
        attributes.record(&mut fields);
        let mut lines = self.lines.lock().unwrap();
        lines.push(format!("{}{}", attributes.metadata().name(), fields.0));
        tracing::span::Id::from_u64(lines.len() as u64)
    }
    fn record(&self, _: &tracing::span::Id, values: &tracing::span::Record<'_>) {
        let mut fields = Fields::default();
        values.record(&mut fields);
        self.lines.lock().unwrap().push(fields.0);
    }
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        self.event_line(event.metadata().level(), &fields.0);
    }
    fn enter(&self, id: &tracing::span::Id) {
        let name = self.lines.lock().unwrap()[id.into_u64() as usize - 1].clone();
        self.groups.lock().unwrap().push((id.into_u64(), name));
    }
    fn exit(&self, id: &tracing::span::Id) {
        assert_eq!(self.groups.lock().unwrap().pop().unwrap().0, id.into_u64());
    }
}

#[test]
fn profile_lock_logs_taken_held_and_unavailable_in_its_group_without_the_data_path() {
    log::set_logger(&CaptureLog).unwrap();
    log::set_max_level(log::LevelFilter::Trace);
    let home = tempfile::tempdir().unwrap();
    let paths = Paths::under(home.path().join("private-profile-s10"));
    let trace = Trace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        let first = take_profile_lock(&paths).unwrap();
        assert!(matches!(
            take_profile_lock(&paths),
            Err(ProfileLockError::Held)
        ));
        let mut attempts = 0;
        let before = trace.lines.lock().unwrap().len();
        assert!(matches!(
            take_profile_lock_waiting(&paths, Duration::from_millis(200), || {
                attempts += 1;
                false
            }),
            Err(ProfileLockError::Held)
        ));
        assert_retries(&trace, before, attempts, "INFO message=held");

        let mut owner = Some(first);
        let before = trace.lines.lock().unwrap().len();
        let next = take_profile_lock_waiting(&paths, Duration::from_secs(2), || {
            drop(owner.take());
            false
        })
        .unwrap();
        assert_retries(&trace, before, 1, "DEBUG message=taken");
        drop(next);
        std::fs::remove_file(paths.data_dir().join("profile.lock")).unwrap();
        std::fs::create_dir(paths.data_dir().join("profile.lock")).unwrap();
        let before = trace.lines.lock().unwrap().len();
        assert!(matches!(
            take_profile_lock_waiting(&paths, Duration::from_secs(2), || panic!(
                "unexpected retry"
            )),
            Err(ProfileLockError::Unavailable(_))
        ));
        let lines = trace.lines.lock().unwrap();
        let unavailable = &lines[before..];
        assert_eq!(unavailable.len(), 2, "{unavailable:#?}");
        assert_eq!(unavailable[0], "profile-lock");
        assert!(
            unavailable[1].starts_with("profile-lock: WARN message="),
            "{unavailable:#?}"
        );
    });
    let lines = trace.lines.lock().unwrap();
    assert_eq!(
        lines
            .iter()
            .filter(|line| line.as_str() == "profile-lock")
            .count(),
        5,
        "{lines:#?}"
    );
    assert!(
        lines
            .iter()
            .any(|line| line == "profile-lock: DEBUG message=taken"),
        "{lines:#?}"
    );
    assert!(
        lines
            .iter()
            .any(|line| line == "profile-lock: INFO message=held"),
        "{lines:#?}"
    );
    let rendered = lines.join("\n");
    assert!(
        !rendered.contains("private-profile-s10"),
        "path leaked: {rendered}"
    );
    assert!(
        !rendered.contains(&home.path().display().to_string()),
        "path leaked: {rendered}"
    );
}

fn assert_retries(trace: &Trace, before: usize, attempts: usize, last: &str) {
    let lines = trace.lines.lock().unwrap();
    let group = &lines[before..];
    assert!(attempts > 0);
    assert_eq!(group.len(), attempts + 2, "{group:#?}");
    assert_eq!(group[0], "profile-lock");
    for (attempt, line) in group.iter().enumerate().skip(1).take(attempts) {
        assert!(line.starts_with("profile-lock: DEBUG "), "{line}");
        let fields: Vec<_> = line.split_whitespace().collect();
        assert!(fields.contains(&"message=retry"), "{line}");
        assert!(
            fields.contains(&format!("attempt={attempt}").as_str()),
            "{line}"
        );
    }
    assert_eq!(group[attempts + 1], format!("profile-lock: {last}"));
}
