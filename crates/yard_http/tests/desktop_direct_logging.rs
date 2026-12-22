//! YARD#140. Desktop settings that set no proxy for the request go direct
//! with no `WARN`: a KDE file without `ProxyType`, and a manual mode with no
//! proxy set in the request's order; and at no level do they log a proxy
//! host, a port, a line of the settings, or a path. Alone in its file: it
//! installs the process's `log` logger.
#![cfg(feature = "test-support")]
#[path = "support/log_capture.rs"]
mod capture;
#[path = "support/proxy_discovery.rs"]
mod discovery;

/// The level and text of a diagnostic record or lifecycle event.
type Records = Vec<(String, String)>;

#[test]
fn desktop_settings_with_no_proxy_for_the_request_go_direct_without_a_warning() {
    capture::install_logger();
    capture::assert_the_capture_sees_every_level_and_field();
    let cases = discovery::direct_resolutions();
    let trace = capture::Trace::default();
    // An active subscriber also keeps `tracing` from forwarding its events to
    // the `log` logger installed above.
    let failures = tracing::subscriber::with_default(trace.clone(), || {
        // Twice: the second resolution is as quiet as the first.
        let mut failures = discovery::not_direct(&cases);
        failures.extend(discovery::not_direct(&cases));
        failures
    });
    let problems: Records = capture::problems(&capture::records());
    let trace_problems: Records = capture::problems(&trace.captured());
    assert!(
        failures.is_empty() && problems.is_empty() && trace_problems.is_empty(),
        "no proxy set for the request is direct with no WARN.\nnot direct:\n{}\ndiagnostic log: {problems:#?}\nlifecycle trace: {trace_problems:#?}",
        failures.join("\n")
    );
    // Apart from the WARNs: nothing at any level, in a record, an event, a
    // span, or one of their fields, holds a proxy host, a port, a line of the
    // settings, or a path.
    let dumps: Vec<&str> = cases.iter().map(|case| case.desktop.1).collect();
    let private = capture::private_values(&dumps);
    for value in ["x.example", "b.example", "proxy.example", "8080", "999999"] {
        assert!(
            private.iter().any(|private| private == value),
            "{private:?}"
        );
    }
    let mut captured = trace.captured();
    captured.extend(capture::records());
    let leaks = capture::leaks(&captured, &private);
    assert!(
        leaks.is_empty(),
        "no host, port, settings line, or path is logged at any level:\n{}",
        leaks.join("\n")
    );
}
