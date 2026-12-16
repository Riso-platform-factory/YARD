//! Each cause runs in a fresh process so process-wide WARN suppression cannot
//! hide a missing diagnostic for a different resolver failure.
#![cfg(feature = "test-support")]
#[path = "support/proxy_discovery.rs"]
mod discovery;

use std::{
    process::Command,
    sync::{Arc, Mutex},
};

type Records = Vec<(log::Level, String)>;
static RECORDS: Mutex<Records> = Mutex::new(Vec::new());
struct Logger;
impl log::Log for Logger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.target().starts_with("yard_http")
    }
    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            RECORDS
                .lock()
                .unwrap()
                .push((record.level(), record.args().to_string()));
        }
    }
    fn flush(&self) {}
}

struct TraceWarnings(Arc<Mutex<Vec<String>>>);

impl tracing::Subscriber for TraceWarnings {
    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        metadata.target().starts_with("yard_http") && *metadata.level() == tracing::Level::WARN
    }

    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let mut message = String::new();
        event.record(
            &mut |field: &tracing::field::Field, value: &dyn std::fmt::Debug| {
                if field.name() == "message" {
                    message = format!("{value:?}");
                }
            },
        );
        self.0.lock().unwrap().push(message);
    }
}

#[test]
fn failed_proxy_resolution_warns_once_with_cause_and_setting() {
    const CASE_ENV: &str = "YARD_TEST_PROXY_FAILURE_CASE";
    let Some(name) = std::env::var_os(CASE_ENV) else {
        let mut failures = Vec::new();
        for case in discovery::failed_resolutions() {
            let output = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "failed_proxy_resolution_warns_once_with_cause_and_setting",
                    "--nocapture",
                ])
                .env(CASE_ENV, case.name)
                .output()
                .unwrap();
            if !output.status.success() {
                failures.push(format!(
                    "{}: {}{}",
                    case.name,
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                ));
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
        return;
    };
    let case = discovery::failed_resolutions()
        .into_iter()
        .find(|case| name == case.name)
        .expect("known child case");
    log::set_logger(&Logger).unwrap();
    log::set_max_level(log::LevelFilter::Trace);

    // Precedence must avoid the broken desktop/OS source and avoid a warning.
    assert_eq!(
        discovery::resolve(
            Some("http://setting.example:8000"),
            &[],
            case.desktop,
            case.os_answer
        )
        .unwrap(),
        ["http://setting.example:8000"]
    );
    assert_eq!(
        discovery::resolve(
            None,
            &[("HTTPS_PROXY", "http://env.example:8001")],
            case.desktop,
            case.os_answer
        )
        .unwrap(),
        ["http://env.example:8001"]
    );
    assert_eq!(
        discovery::resolve(None, &[], None, None).unwrap(),
        ["DIRECT"]
    );
    assert_eq!(
        discovery::resolve(None, &[], None, Some(Ok(&["DIRECT"]))).unwrap(),
        ["DIRECT"]
    );
    assert!(RECORDS.lock().unwrap().is_empty());

    // Inspect logging even if routing is wrong, so one assertion does not mask
    // the other regression in the child process output.
    let trace_warnings = Arc::new(Mutex::new(Vec::new()));
    // An active subscriber also prevents tracing/log feature unification from
    // forwarding lifecycle events to the diagnostic logger installed above.
    let results: Vec<_> =
        tracing::subscriber::with_default(TraceWarnings(Arc::clone(&trace_warnings)), || {
            (0..3)
                .map(|_| discovery::resolve(None, &[], case.desktop, case.os_answer))
                .collect()
        });
    let records = RECORDS.lock().unwrap();
    let warnings: Vec<_> = records
        .iter()
        .filter(|(level, _)| *level == log::Level::Warn)
        .collect();
    assert_eq!(
        warnings.len(),
        1,
        "{}: {records:?}; routes={results:?}",
        case.name
    );
    let message = warnings[0].1.to_ascii_lowercase();
    assert!(message.contains("set network.proxy"), "{message}");
    assert!(
        case.cause_words.iter().any(|word| message.contains(word)),
        "{}: missing cause: {message}",
        case.name
    );
    let trace_warnings = trace_warnings.lock().unwrap();
    assert_eq!(
        trace_warnings.as_slice(),
        [
            warnings[0].1.clone(),
            warnings[0].1.clone(),
            warnings[0].1.clone()
        ],
        "{}: every failed resolution must appear in the lifecycle trace",
        case.name
    );
    assert!(
        !records.iter().any(|(level, _)| *level == log::Level::Error),
        "{records:?}"
    );
    assert!(
        results.iter().all(Result::is_err),
        "{} must fail closed: {results:?}",
        case.name
    );
}
