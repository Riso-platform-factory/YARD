//! Isolated child processes keep process-wide WARN suppression deterministic.
#![cfg(feature = "test-support")]

use std::{
    process::Command,
    sync::{Arc, Mutex},
};
use yard_http::{WindowsIeConfig, WindowsProxyAnswer, windows_proxy_decision_for_tests as decide};

type Records = Vec<(log::Level, String)>;
type FailureCase = (&'static str, u32, &'static [&'static str]);

const FAILURES: &[FailureCase] = &[
    ("download", 12167, &["download", "12167"]),
    ("bad-script", 12166, &["bad", "invalid", "12166"]),
    ("timeout", 12002, &["timeout", "timed out", "12002"]),
];
const URL: &str = "http://service.example/items";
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

fn config(pac: bool) -> WindowsIeConfig {
    WindowsIeConfig {
        auto_detect: true,
        pac_url: pac.then(|| "http://pac.example/proxy.pac".into()),
        proxy: Some("manual.example:8080".into()),
        bypass: "<local>;127.0.0.1".into(),
    }
}

#[test]
fn explicit_pac_failure_warns_once_per_cause_and_traces_every_attempt() {
    const CASE_ENV: &str = "YARD_TEST_WINDOWS_PAC_FAILURE_CASE";
    let Some(name) = std::env::var_os(CASE_ENV) else {
        let mut failures = Vec::new();
        for case in FAILURES.iter().map(|case| case.0).chain(["all-causes"]) {
            let output = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "explicit_pac_failure_warns_once_per_cause_and_traces_every_attempt",
                    "--nocapture",
                ])
                .env(CASE_ENV, case)
                .output()
                .unwrap();
            if !output.status.success() {
                failures.push(format!(
                    "{case}: {}{}",
                    String::from_utf8_lossy(&output.stdout),
                    String::from_utf8_lossy(&output.stderr)
                ));
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
        return;
    };
    let cases: Vec<_> = FAILURES
        .iter()
        .filter(|case| name == "all-causes" || name == case.0)
        .collect();
    assert!(!cases.is_empty(), "known child case");
    log::set_logger(&Logger).unwrap();
    log::set_max_level(log::LevelFilter::Trace);
    let trace_warnings = Arc::new(Mutex::new(Vec::new()));

    // Avoid lifecycle events being forwarded to the diagnostic logger through
    // tracing/log feature unification, as in linux_pac_logging.rs.
    tracing::subscriber::with_default(TraceWarnings(Arc::clone(&trace_warnings)), || {
        assert_eq!(
            decide(Some(config(false)), Some(Err(12180)), None, URL).unwrap(),
            ["PROXY manual.example:8080"]
        );
        let mut no_manual = config(false);
        no_manual.proxy = None;
        assert_eq!(
            decide(Some(no_manual), Some(Err(12180)), None, URL).unwrap(),
            ["DIRECT"]
        );
        assert_eq!(
            decide(None, None, Some(WindowsProxyAnswer::NoProxy), URL).unwrap(),
            ["DIRECT"]
        );
        assert_eq!(
            decide(
                Some(config(true)),
                Some(Ok(WindowsProxyAnswer::NoProxy)),
                None,
                URL,
            )
            .unwrap(),
            ["DIRECT"]
        );
        assert!(RECORDS.lock().unwrap().is_empty());
        assert!(trace_warnings.lock().unwrap().is_empty());

        for (index, &&(name, code, cause_words)) in cases.iter().enumerate() {
            let results: Vec<_> = (0..3)
                .map(|_| decide(Some(config(true)), Some(Err(code)), None, URL))
                .collect();
            let records = RECORDS.lock().unwrap();
            let warnings: Vec<_> = records
                .iter()
                .filter(|(level, _)| *level == log::Level::Warn)
                .collect();
            assert_eq!(
                warnings.len(),
                index + 1,
                "{name}: {records:?}; routes={results:?}"
            );
            let message = warnings[index].1.to_ascii_lowercase();
            assert!(message.contains("set network.proxy"), "{message}");
            assert!(
                cause_words.iter().any(|word| message.contains(word)),
                "{name}: missing cause: {message}"
            );
            let trace = trace_warnings.lock().unwrap();
            assert_eq!(trace.len(), (index + 1) * 3, "{name}: {trace:?}");
            assert!(
                trace[index * 3..]
                    .iter()
                    .all(|message| message == &warnings[index].1),
                "{name}: every failure must appear in the lifecycle trace: {trace:?}"
            );
            assert!(
                !records.iter().any(|(level, _)| *level == log::Level::Error),
                "{records:?}"
            );
            assert!(results.iter().all(Result::is_err), "{name}: {results:?}");
        }
    });
}
