//! Desktop settings that set no proxy for the request go direct with no `WARN`:
//! a KDE file without `ProxyType`, and a manual mode with no proxy set in the
//! request's order; and at no level do they log a proxy host, a port, a line of
//! the settings, or a path.
#![cfg(feature = "test-support")]
#[path = "support/log_capture.rs"]
mod capture;
#[path = "support/proxy_discovery.rs"]
mod discovery;

/// The level and text of a diagnostic record or lifecycle event.
type Records = Vec<(String, String)>;

#[test]
fn desktop_settings_with_no_proxy_for_the_request_go_direct_without_a_warning() {
    let cases = discovery::direct_resolutions();
    yard_log_capture::capture_logs(|trace| {
        // Twice: the second resolution is as quiet as the first.
        let mut failures = discovery::not_direct(&cases);
        failures.extend(discovery::not_direct(&cases));
        let problems: Records = trace
            .records()
            .into_iter()
            .filter(|record| {
                record.target.starts_with("yard_http")
                    && matches!(record.level, log::Level::Warn | log::Level::Error)
            })
            .map(|record| (record.level.to_string(), record.message))
            .collect();
        let trace_problems: Records = trace
            .lines()
            .into_iter()
            .filter(|line| {
                line.target.starts_with("yard_http")
                    && matches!(line.level, tracing::Level::WARN | tracing::Level::ERROR)
            })
            .map(|line| (line.level.to_string(), line.message))
            .collect();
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
        capture::assert_no_private_leaks(trace, &private, "desktop direct resolution");
    });
}
