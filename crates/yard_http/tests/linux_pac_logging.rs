//! Each cause runs in a fresh process so process-wide WARN suppression cannot
//! hide a missing diagnostic for a different resolver failure.
#![cfg(feature = "test-support")]
#[path = "support/proxy_discovery.rs"]
mod discovery;

use std::process::Command;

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

    yard_log_capture::capture_logs(|trace| {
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
        assert!(
            trace
                .records()
                .iter()
                .all(|record| !record.target.starts_with("yard_http"))
        );

        let before_records = trace.records().len();
        let before_lines = trace.lines().len();
        let results: Vec<_> = (0..3)
            .map(|_| discovery::resolve(None, &[], case.desktop, case.os_answer))
            .collect();
        let records: Vec<_> = trace
            .records()
            .into_iter()
            .skip(before_records)
            .filter(|record| record.target.starts_with("yard_http"))
            .collect();
        let warnings: Vec<_> = records
            .iter()
            .filter(|record| record.level == log::Level::Warn)
            .collect();
        assert_eq!(
            warnings.len(),
            1,
            "{}: {records:?}; routes={results:?}",
            case.name
        );
        let message = warnings[0].message.to_ascii_lowercase();
        assert!(message.contains("set network.proxy"), "{message}");
        assert!(
            case.cause_words.iter().any(|word| message.contains(word)),
            "{}: missing cause: {message}",
            case.name
        );
        let trace_warnings: Vec<_> = trace
            .lines()
            .into_iter()
            .skip(before_lines)
            .filter(|line| {
                line.target.starts_with("yard_http") && line.level == tracing::Level::WARN
            })
            .map(|line| line.message)
            .collect();
        assert_eq!(
            trace_warnings.as_slice(),
            [
                warnings[0].message.clone(),
                warnings[0].message.clone(),
                warnings[0].message.clone()
            ],
            "{}: every failed resolution must appear in the lifecycle trace",
            case.name
        );
        assert!(
            !records
                .iter()
                .any(|record| record.level == log::Level::Error),
            "{records:?}"
        );
        assert!(
            results.iter().all(Result::is_err),
            "{} must fail closed: {results:?}",
            case.name
        );
    });
}
