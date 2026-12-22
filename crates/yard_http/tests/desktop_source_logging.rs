//! YARD#140. What the Linux desktop settings source logs: nothing at `WARN`
//! when there is no source or a readable one, and one `WARN` per cause, in
//! the diagnostic log and in the lifecycle trace, when settings that exist
//! cannot be read or a Flatpak shows none. And what it never logs, at any
//! level: a proxy host, a port, a line of the settings, or a path.
//!
//! Each case that fails closed runs in a fresh process, so the process-wide
//! suppression of a repeated `WARN` cannot hide a missing diagnostic. The
//! file is alone with its test: it installs the process's `log` logger.
#![cfg(feature = "test-support")]
#[path = "support/log_capture.rs"]
mod capture;
#[path = "support/proxy_discovery.rs"]
mod discovery;
#[path = "support/desktop_source.rs"]
mod sources;

use capture::Trace;
use sources::Cause;
use std::{
    collections::{BTreeMap, BTreeSet},
    process::Command,
};

/// The level and text of a diagnostic record or lifecycle event.
type Records = Vec<(String, String)>;

/// The diagnostic records at `WARN` or `ERROR` so far.
fn logged_problems() -> Records {
    capture::problems(&capture::records())
}

/// Asserts that nothing captured so far, at any level, in the diagnostic log
/// or in the lifecycle trace (events, spans, and every field), holds a proxy
/// host, a port, a line of the settings, or a path.
fn assert_nothing_private_is_logged(name: &str, trace: &Trace) {
    let private = capture::private_values(&[sources::KDE_TEXT, sources::GNOME_TEXT]);
    assert!(
        private
            .iter()
            .any(|value| value == "secret-kde-host.example")
            && private
                .iter()
                .any(|value| value == "secret-gnome-host.example")
            && private.iter().any(|value| value == "8443"),
        "{private:?}"
    );
    let mut captured = trace.captured();
    captured.extend(capture::records());
    let leaks = capture::leaks(&captured, &private);
    assert!(
        leaks.is_empty(),
        "{name}: no host, port, settings line, or path is logged at any level:\n{}",
        leaks.join("\n")
    );
}

const CASE_ENV: &str = "YARD_TEST_DESKTOP_SOURCE_CASE";
const TEST_NAME: &str = "the_desktop_settings_source_warns_once_per_cause_and_not_without_one";
/// The child case that runs every case that does not fail closed.
const QUIET: &str = "quiet";
/// The line a child prints for its parent: the cause's text.
const CAUSE_TEXT: &str = "CAUSE-TEXT:";

/// No source, another desktop, and a readable source: nothing at `WARN`, and
/// nothing private at any level.
fn quiet_child() {
    let trace = Trace::default();
    let failed: Vec<String> = tracing::subscriber::with_default(trace.clone(), || {
        let mut failed = Vec::new();
        for case in sources::accepted_cases() {
            // Twice: the second read is as quiet as the first.
            for _ in 0..2 {
                match sources::source(&case) {
                    Err(error) => failed.push(format!("{}: {error}", case.name)),
                    Ok(None) => {}
                    // What was read is then resolved to its proxy, as quietly.
                    Ok(Some((kind, text))) => {
                        let routes = discovery::resolve(None, &[], Some((kind, &text)), None);
                        if !matches!(&routes, Ok(routes) if routes.len() == 1 && routes[0].ends_with(":8443"))
                        {
                            failed.push(format!("{}: {routes:?}", case.name));
                        }
                    }
                }
            }
        }
        // No source and no OS answer: direct, as quietly.
        assert_eq!(
            discovery::resolve(None, &[], None, None).unwrap(),
            ["DIRECT"]
        );
        failed
    });
    let problems = logged_problems();
    let trace_problems = capture::problems(&trace.captured());
    assert!(
        failed.is_empty() && problems.is_empty() && trace_problems.is_empty(),
        "no settings source, or a readable one, is no failure and logs no WARN.\nfailed: {failed:#?}\ndiagnostic log: {problems:#?}\nlifecycle trace: {trace_problems:#?}"
    );
    assert_nothing_private_is_logged("a successful read", &trace);
}

/// One case that fails closed: one `WARN` in each log, with the cause, and
/// nothing private at any level.
fn refused_child(case: &sources::SourceCase, cause: Cause) {
    // What comes before the failure warns of nothing.
    let trace = Trace::default();
    let trace_problems = || capture::problems(&trace.captured());
    let (first, first_trace, results) = tracing::subscriber::with_default(trace.clone(), || {
        for quiet in sources::accepted_cases() {
            let _ = sources::source(&quiet);
        }
        assert!(
            logged_problems().is_empty() && trace_problems().is_empty(),
            "nothing is logged at WARN before the failure"
        );
        let first = sources::source(case);
        let first_trace = trace_problems();
        let first_log = logged_problems();
        assert_eq!(
            (first_log.len(), first_trace.len()),
            (1, 1),
            "{}: one failure warns once in the diagnostic log and once in the lifecycle trace: {first_log:?} {first_trace:?}",
            case.name
        );
        let results: Vec<_> = (0..2).map(|_| sources::source(case)).collect();
        (first, first_trace, results)
    });
    let text = first.expect_err(&format!("{} must fail closed", case.name));
    assert!(
        results.iter().all(|result| result.as_ref() == Err(&text)),
        "{} fails closed every time, with the same text: {results:?}",
        case.name
    );
    assert_eq!(
        sources::cause_text_problem(&text, cause),
        None,
        "{}",
        case.name
    );
    // The diagnostic log holds the cause once, however often it happens.
    assert_eq!(
        logged_problems(),
        [(String::from("WARN"), text.clone())],
        "{}: one WARN, with the error's own text",
        case.name
    );
    // The lifecycle trace shows it every time it happens.
    assert_eq!(first_trace, [(String::from("WARN"), text.clone())]);
    assert_eq!(
        trace_problems(),
        vec![(String::from("WARN"), text.clone()); 3],
        "{}: every failed read appears in the lifecycle trace, at WARN",
        case.name
    );
    // Apart from the count of WARNs: nothing at any level, in a record, an
    // event, a span, or one of their fields, holds a host, a port, a line of
    // the settings, or a path.
    assert_nothing_private_is_logged(case.name, &trace);
    println!("{CAUSE_TEXT}{text}");
}

#[test]
fn the_desktop_settings_source_warns_once_per_cause_and_not_without_one() {
    let refused = sources::refused_cases();
    let Some(name) = std::env::var_os(CASE_ENV) else {
        // The parent: one fresh process per case.
        let mut failures = Vec::new();
        let mut texts: BTreeMap<Cause, BTreeSet<String>> = BTreeMap::new();
        let names = std::iter::once((QUIET, None)).chain(
            refused
                .iter()
                .map(|(case, cause)| (case.name, Some(*cause))),
        );
        for (name, cause) in names {
            let output = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", TEST_NAME, "--nocapture"])
                .env(CASE_ENV, name)
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            if !output.status.success() {
                failures.push(format!(
                    "{name}: {stdout}{}",
                    String::from_utf8_lossy(&output.stderr)
                ));
                continue;
            }
            if let Some(cause) = cause {
                let text = stdout
                    .lines()
                    .find_map(|line| line.split_once(CAUSE_TEXT).map(|(_, text)| text))
                    .unwrap_or_else(|| panic!("{name} printed its cause text: {stdout}"));
                texts.entry(cause).or_default().insert(text.to_owned());
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
        // Each cause has one text, and no two causes share one.
        assert_eq!(texts.len(), 4, "four causes: {texts:#?}");
        let mut seen = BTreeSet::new();
        for (cause, cause_texts) in &texts {
            assert_eq!(
                cause_texts.len(),
                1,
                "{cause:?} has one text on every desktop: {cause_texts:#?}"
            );
            assert!(
                seen.insert(cause_texts.first().unwrap().clone()),
                "{cause:?} shares its text with another cause: {texts:#?}"
            );
        }
        return;
    };
    capture::install_logger();
    capture::assert_the_capture_sees_every_level_and_field();
    if name == QUIET {
        quiet_child();
        return;
    }
    let (case, cause) = refused
        .iter()
        .find(|(case, _)| name == case.name)
        .expect("known child case");
    refused_child(case, *cause);
}
