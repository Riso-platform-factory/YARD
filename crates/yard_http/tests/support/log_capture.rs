//! Everything the code under test logs, for a test that is alone in its file
//! and installs the process's `log` logger: every diagnostic record and every
//! lifecycle span and event, at every level and from every target, with every
//! field. Counting `WARN`s and looking for private values are two readings of
//! the same capture: `problems` and `leaks`.
#![allow(dead_code)]

use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A record of the diagnostic log.
    Record,
    /// An event of the lifecycle trace.
    Event,
    /// A span of the lifecycle trace: when it opens, and at each later
    /// `record` of its fields.
    Span,
}

#[derive(Clone, Debug)]
pub struct Captured {
    pub kind: Kind,
    pub level: String,
    pub target: String,
    /// The record's text, or the event's `message` field.
    pub message: String,
    /// All of its text: a span's name, and every field with its value.
    pub text: String,
}

static RECORDS: Mutex<Vec<Captured>> = Mutex::new(Vec::new());

struct Logger;

impl log::Log for Logger {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }
    fn log(&self, record: &log::Record<'_>) {
        let message = record.args().to_string();
        RECORDS.lock().unwrap().push(Captured {
            kind: Kind::Record,
            level: record.level().to_string(),
            target: record.target().to_owned(),
            text: message.clone(),
            message,
        });
    }
    fn flush(&self) {}
}

/// Installs the process's `log` logger, at every level.
pub fn install_logger() {
    log::set_logger(&Logger).unwrap();
    log::set_max_level(log::LevelFilter::Trace);
}

/// The diagnostic records so far, at every level.
pub fn records() -> Vec<Captured> {
    RECORDS.lock().unwrap().clone()
}

/// The lifecycle trace: every span and event, at every level.
#[derive(Clone, Default)]
pub struct Trace(Arc<Mutex<Vec<Captured>>>);

impl Trace {
    pub fn captured(&self) -> Vec<Captured> {
        self.0.lock().unwrap().clone()
    }

    fn push(
        &self,
        kind: Kind,
        metadata: &tracing::Metadata<'_>,
        name: &str,
        record: impl FnOnce(&mut dyn tracing::field::Visit),
    ) {
        let mut message = String::new();
        let mut text = String::from(name);
        record(
            &mut |field: &tracing::field::Field, value: &dyn std::fmt::Debug| {
                let value = format!("{value:?}");
                if field.name() == "message" {
                    message.clone_from(&value);
                }
                text.push_str(&format!(" {}={value}", field.name()));
            },
        );
        self.0.lock().unwrap().push(Captured {
            kind,
            level: metadata.level().to_string(),
            target: metadata.target().to_owned(),
            message,
            text,
        });
    }
}

impl tracing::Subscriber for Trace {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let metadata = attributes.metadata();
        self.push(Kind::Span, metadata, metadata.name(), |visitor| {
            attributes.record(visitor)
        });
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, values: &tracing::span::Record<'_>) {
        // Every span shares one id, so a later value is kept without its
        // span's metadata: its text is what matters.
        let mut text = String::new();
        values.record(
            &mut |field: &tracing::field::Field, value: &dyn std::fmt::Debug| {
                text.push_str(&format!(" {}={value:?}", field.name()));
            },
        );
        self.0.lock().unwrap().push(Captured {
            kind: Kind::Span,
            level: String::new(),
            target: String::new(),
            message: String::new(),
            text,
        });
    }

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        self.push(Kind::Event, event.metadata(), "", |visitor| {
            event.record(visitor)
        });
    }
}

/// The level and text of every `yard_http` record or event at `WARN` or
/// `ERROR`.
pub fn problems(captured: &[Captured]) -> Vec<(String, String)> {
    captured
        .iter()
        .filter(|entry| {
            entry.kind != Kind::Span
                && entry.target.starts_with("yard_http")
                && (entry.level == "WARN" || entry.level == "ERROR")
        })
        .map(|entry| (entry.level.clone(), entry.message.clone()))
        .collect()
}

/// What is private in settings dumps: every line, every proxy host (the
/// fixtures' hosts end in `.example`), and every port (a number of two or
/// more digits).
pub fn private_values(dumps: &[&str]) -> Vec<String> {
    let mut values = Vec::new();
    for line in dumps.iter().flat_map(|dump| dump.lines()) {
        let line = line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() {
            continue;
        }
        values.push(line.to_owned());
        for word in line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '-')) {
            let word = word.trim_start_matches("*.");
            let port = word.len() >= 2 && word.bytes().all(|byte| byte.is_ascii_digit());
            if port || (word.ends_with(".example") && word.len() > ".example".len()) {
                values.push(word.to_owned());
            }
        }
    }
    values.sort();
    values.dedup();
    values
}

/// The captured entries, at any level, whose text holds one of `private` or
/// a path (a settings path is never logged: no entry holds a path separator).
pub fn leaks(captured: &[Captured], private: &[String]) -> Vec<String> {
    let mut leaks = Vec::new();
    for entry in captured {
        let text = entry.text.to_lowercase();
        let found = private
            .iter()
            .map(String::as_str)
            .chain(["/", "\\"])
            .find(|value| text.contains(&value.to_lowercase()));
        if let Some(value) = found {
            leaks.push(format!(
                "a {:?} at {:?} from {:?} holds {value:?}: {:?}",
                entry.kind, entry.level, entry.target, entry.text
            ));
        }
    }
    leaks
}

/// Checks the capture itself, before a test relies on it: a private value in
/// a `TRACE` event's message or field, in a span's field (set when it opens
/// or later), from any target, and in a `TRACE` diagnostic record, is seen.
/// Needs `install_logger`; leaves the diagnostic records as they were.
pub fn assert_the_capture_sees_every_level_and_field() {
    let before = RECORDS.lock().unwrap().len();
    let trace = Trace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        tracing::trace!(
            target: "yard_http::canary",
            host = "canary-event-field",
            "canary-event-message"
        );
        tracing::trace!(host = %"canary-other-target");
        let span = tracing::trace_span!(
            target: "yard_http::canary",
            "canary",
            host = "canary-span-field",
            late = tracing::field::Empty
        );
        span.record("late", "canary-span-late");
        log::trace!(target: "yard_http::canary", "canary-record");
    });
    let mut captured = trace.captured();
    captured.extend(RECORDS.lock().unwrap().drain(before..));
    for value in [
        "canary-event-field",
        "canary-event-message",
        "canary-other-target",
        "canary-span-field",
        "canary-span-late",
        "canary-record",
    ] {
        assert_eq!(
            leaks(&captured, &[value.to_owned()]).len(),
            1,
            "the capture sees {value:?}: {captured:#?}"
        );
    }
    assert!(
        problems(&captured).is_empty(),
        "nothing of the check is at WARN: {captured:#?}"
    );
}
