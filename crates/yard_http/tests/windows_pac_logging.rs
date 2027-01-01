//! Isolated child processes keep process-wide WARN suppression deterministic.
#![cfg(feature = "test-support")]

use std::process::Command;
use yard_http::{WindowsIeConfig, WindowsProxyAnswer, windows_proxy_decision_for_tests as decide};

type FailureCase = (&'static str, u32, &'static [&'static str]);

const FAILURES: &[FailureCase] = &[
    ("download", 12167, &["download", "12167"]),
    ("bad-script", 12166, &["bad", "invalid", "12166"]),
    ("timeout", 12002, &["timeout", "timed out", "12002"]),
];
const URL: &str = "http://service.example/items";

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

    yard_log_capture::capture_logs(|trace| {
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
        assert!(
            trace
                .records()
                .iter()
                .all(|record| !record.target.starts_with("yard_http"))
        );
        assert!(trace.lines().iter().all(|line| {
            !(line.target.starts_with("yard_http") && line.level == tracing::Level::WARN)
        }));

        for (index, &&(name, code, cause_words)) in cases.iter().enumerate() {
            let results: Vec<_> = (0..3)
                .map(|_| decide(Some(config(true)), Some(Err(code)), None, URL))
                .collect();
            let records: Vec<_> = trace
                .records()
                .into_iter()
                .filter(|record| record.target.starts_with("yard_http"))
                .collect();
            let warnings: Vec<_> = records
                .iter()
                .filter(|record| record.level == log::Level::Warn)
                .collect();
            assert_eq!(
                warnings.len(),
                index + 1,
                "{name}: {records:?}; routes={results:?}"
            );
            let message = warnings[index].message.to_ascii_lowercase();
            assert!(message.contains("set network.proxy"), "{message}");
            assert!(
                cause_words.iter().any(|word| message.contains(word)),
                "{name}: missing cause: {message}"
            );
            let trace_warnings: Vec<_> = trace
                .lines()
                .into_iter()
                .filter(|line| {
                    line.target.starts_with("yard_http") && line.level == tracing::Level::WARN
                })
                .map(|line| line.message)
                .collect();
            assert_eq!(
                trace_warnings.len(),
                (index + 1) * 3,
                "{name}: {trace_warnings:?}"
            );
            assert!(
                trace_warnings[index * 3..]
                    .iter()
                    .all(|message| message == &warnings[index].message),
                "{name}: every failure must appear in the lifecycle trace: {trace_warnings:?}"
            );
            assert!(
                !records
                    .iter()
                    .any(|record| record.level == log::Level::Error),
                "{records:?}"
            );
            assert!(results.iter().all(Result::is_err), "{name}: {results:?}");
        }
    });
}
