use gpui::TestAppContext;
use std::fs;
use std::path::Path;
use yard_log_capture::{Trace, TraceGroup, TraceLine};
use yard_shell::{
    Extension, ExternalOpenCall, ExternalOpenError, MAX_URL_LEN, take_external_open_calls,
};

yard_log_capture::install_before_main!();

fn group_field<'a>(group: &'a TraceGroup, name: &str) -> Option<&'a str> {
    group.fields.get(name).map(|value| value.trim_matches('"'))
}

fn line_field<'a>(line: &'a TraceLine, name: &str) -> Option<&'a str> {
    line.fields.get(name).map(|value| value.trim_matches('"'))
}

fn external_open_groups(trace: &Trace) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|group| group.target.starts_with("yard_shell") && group.name == "external-open")
        .collect()
}

fn lines_in_group(trace: &Trace, group: &TraceGroup) -> Vec<TraceLine> {
    let ids = yard_log_capture::group_and_descendants(&trace.groups(), group.id);
    trace
        .lines()
        .into_iter()
        .filter(|line| {
            line.target.starts_with("yard_shell") && line.group.is_some_and(|id| ids.contains(&id))
        })
        .collect()
}

fn assert_group_field(group: &TraceGroup, name: &str, expected: &str) {
    assert_eq!(
        group_field(group, name),
        Some(expected),
        "expected `{name}={expected}` on group {group:#?}"
    );
}

fn assert_no_group_field(group: &TraceGroup, name: &str) {
    assert!(
        !group.fields.contains_key(name),
        "did not expect `{name}` on group {group:#?}"
    );
}

fn assert_handed_off(lines: &[TraceLine], expected_host: Option<&str>) {
    let handed_off: Vec<&TraceLine> = lines
        .iter()
        .filter(|line| line.level == tracing::Level::DEBUG && line.message.contains("handed off"))
        .collect();
    assert_eq!(
        handed_off.len(),
        1,
        "expected exactly one DEBUG `handed off` event, got {lines:#?}"
    );
    assert_eq!(
        line_field(handed_off[0], "host"),
        expected_host,
        "unexpected `host` on DEBUG `handed off` event: {:#?}",
        handed_off[0]
    );
    assert!(
        !lines
            .iter()
            .any(|line| line.level == tracing::Level::INFO && line.message.contains("refused")),
        "accepted call must not log INFO `refused`: {lines:#?}"
    );
}

fn assert_refused(lines: &[TraceLine], expected_reason: &str) {
    assert!(
        lines.iter().any(|line| {
            line.level == tracing::Level::INFO
                && line.message.contains("refused")
                && line_field(line, "reason") == Some(expected_reason)
        }),
        "expected INFO `refused` with reason={expected_reason:?}, got {lines:#?}"
    );
    assert!(
        !lines
            .iter()
            .any(|line| line.level == tracing::Level::DEBUG && line.message.contains("handed off")),
        "refused call must not log DEBUG `handed off`: {lines:#?}"
    );
}

#[gpui::test]
fn external_open_logging_covers_accepted_and_refused_calls_without_leaking_inputs(
    cx: &mut TestAppContext,
) {
    let ext = cx.update(|cx| Extension::new(cx, "tour").unwrap());

    let dir = tempfile::tempdir().unwrap();
    let private_dir = dir.path().join("yard-private-folder");
    fs::create_dir(&private_dir).unwrap();
    let blocked_script = private_dir.join("secret-probe.sh");
    fs::write(&blocked_script, "echo hi\n").unwrap();
    let missing_file = private_dir.join("missing-secret.txt");
    let invalid_relative_path = Path::new("relative-secret-dir/secret-file.txt");
    let over_length_scheme_url = format!("{}:overlong-payload", "q".repeat(MAX_URL_LEN + 16));
    let over_length_https_url = format!("https://overlong.example/{}", "z".repeat(MAX_URL_LEN));
    let ipv6_url = "http://[::1]:8080/";
    let expected_ipv6_host = url::Url::parse(ipv6_url).unwrap();
    assert_eq!(expected_ipv6_host.host_str(), Some("[::1]"));

    yard_log_capture::capture_logs(|trace| {
        // 1. Accepted https URL with path, query, and fragment.
        assert_eq!(
            cx.read(|cx| ext.open_url("https://example.com/secret-path?token=abc#frag", cx)),
            Ok(())
        );

        // 2. Refused disallowed scheme.
        assert_eq!(
            cx.read(|cx| ext.open_url("javascript:alert(1)", cx)),
            Err(ExternalOpenError::SchemeNotAllowed)
        );

        // 3. Refused https URL with userinfo.
        assert_eq!(
            cx.read(|cx| ext.open_url("https://user:pass@example.com/", cx)),
            Err(ExternalOpenError::InvalidUrl)
        );

        // 4. Refused mailto URL with `//` and address.
        assert_eq!(
            cx.read(|cx| ext.open_url("mailto://someone@example.com", cx)),
            Err(ExternalOpenError::InvalidUrl)
        );

        // 5. Refused empty mailto URL.
        assert_eq!(
            cx.read(|cx| ext.open_url("mailto:", cx)),
            Err(ExternalOpenError::InvalidUrl)
        );

        // 6. Accepted mailto URL (address must not appear in logs).
        assert_eq!(
            cx.read(|cx| ext.open_url("mailto:someone@example.com?subject=Hi", cx)),
            Ok(())
        );

        // 7. Refused open_path on a temporary file.
        assert_eq!(
            cx.read(|cx| ext.open_path(&blocked_script, cx)),
            Err(ExternalOpenError::Executable)
        );

        // 8. Refused reveal_path on a temporary file path.
        assert_eq!(
            cx.read(|cx| ext.reveal_path(&missing_file, cx)),
            Err(ExternalOpenError::NotFound)
        );

        // 9. Accepted mixed-case https URL (scheme lowercased, host on `handed off`).
        assert_eq!(
            cx.read(|cx| ext.open_url("HtTpS://Example.COM/", cx)),
            Ok(())
        );

        // 10. Refused unknown custom scheme (logged as `other`, never raw prefix).
        assert_eq!(
            cx.read(|cx| ext.open_url("secret-token:abc", cx)),
            Err(ExternalOpenError::SchemeNotAllowed)
        );

        // 11. Refused over-length input with an over-length scheme prefix.
        assert_eq!(
            cx.read(|cx| ext.open_url(&over_length_scheme_url, cx)),
            Err(ExternalOpenError::UrlTooLong)
        );

        // 12. Refused URL with no scheme (no `scheme` field).
        assert_eq!(
            cx.read(|cx| ext.open_url("example.com/no-scheme-secret", cx)),
            Err(ExternalOpenError::InvalidUrl)
        );

        // 13. Refused over-length https URL (no `scheme` field over 8192 bytes).
        assert_eq!(
            cx.read(|cx| ext.open_url(&over_length_https_url, cx)),
            Err(ExternalOpenError::UrlTooLong)
        );

        // 14. Accepted open_path on a folder (no path in logs).
        assert_eq!(cx.read(|cx| ext.open_path(&private_dir, cx)), Ok(()));
        let canonical = fs::canonicalize(&private_dir).unwrap();
        #[cfg(windows)]
        let canonical =
            std::path::PathBuf::from(canonical.to_str().unwrap().trim_start_matches(r"\\?\"));
        assert_eq!(
            cx.read(take_external_open_calls),
            vec![ExternalOpenCall::Open(canonical)]
        );

        // 15. Refused reveal_path on an invalid path (`InvalidPath`, no path in logs).
        assert_eq!(
            cx.read(|cx| ext.reveal_path(invalid_relative_path, cx)),
            Err(ExternalOpenError::InvalidPath)
        );

        // 16. Accepted http IPv6 URL (`host` logged as the parser gives it).
        assert_eq!(cx.read(|cx| ext.open_url(ipv6_url, cx)), Ok(()));

        let groups = external_open_groups(trace);
        assert_eq!(
            groups.len(),
            16,
            "expected 16 external-open groups: {groups:#?}"
        );
        for group in &groups {
            assert!(group.entered, "external-open must be entered: {group:#?}");
            assert!(group.closed, "external-open must close cleanly: {group:#?}");
            assert_eq!(
                group.level,
                tracing::Level::INFO,
                "external-open must be an info_span: {group:#?}"
            );
            assert_group_field(group, "extension", "tour");
            assert_no_group_field(group, "host");
        }

        // 1. Accepted https URL.
        let accepted_https = &groups[0];
        assert_group_field(accepted_https, "kind", "url");
        assert_group_field(accepted_https, "scheme", "https");
        assert_handed_off(&lines_in_group(trace, accepted_https), Some("example.com"));

        // 2. Refused javascript:alert(1).
        let refused_js = &groups[1];
        assert_group_field(refused_js, "kind", "url");
        assert_group_field(refused_js, "scheme", "javascript");
        assert_refused(&lines_in_group(trace, refused_js), "scheme not allowed");

        // 3. Refused https://user:pass@example.com/.
        let refused_userinfo = &groups[2];
        assert_group_field(refused_userinfo, "kind", "url");
        assert_group_field(refused_userinfo, "scheme", "https");
        assert_refused(&lines_in_group(trace, refused_userinfo), "invalid URL");

        // 4. Refused mailto://someone@example.com.
        let refused_mailto_slashes = &groups[3];
        assert_group_field(refused_mailto_slashes, "kind", "url");
        assert_group_field(refused_mailto_slashes, "scheme", "mailto");
        assert_refused(
            &lines_in_group(trace, refused_mailto_slashes),
            "invalid URL",
        );

        // 5. Refused mailto:.
        let refused_mailto_empty = &groups[4];
        assert_group_field(refused_mailto_empty, "kind", "url");
        assert_group_field(refused_mailto_empty, "scheme", "mailto");
        assert_refused(&lines_in_group(trace, refused_mailto_empty), "invalid URL");

        // 6. Accepted mailto:someone@example.com?subject=Hi.
        let accepted_mailto = &groups[5];
        assert_group_field(accepted_mailto, "kind", "url");
        assert_group_field(accepted_mailto, "scheme", "mailto");
        assert_handed_off(&lines_in_group(trace, accepted_mailto), None);

        // 7. Refused open_path.
        let refused_open = &groups[6];
        assert_group_field(refused_open, "kind", "open");
        assert_no_group_field(refused_open, "scheme");
        assert_refused(
            &lines_in_group(trace, refused_open),
            "executable file refused",
        );

        // 8. Refused reveal_path.
        let refused_reveal = &groups[7];
        assert_group_field(refused_reveal, "kind", "reveal");
        assert_no_group_field(refused_reveal, "scheme");
        assert_refused(&lines_in_group(trace, refused_reveal), "path not found");

        // 9. Accepted HtTpS://Example.COM/.
        let mixed_case_https = &groups[8];
        assert_group_field(mixed_case_https, "kind", "url");
        assert_group_field(mixed_case_https, "scheme", "https");
        assert_handed_off(
            &lines_in_group(trace, mixed_case_https),
            Some("example.com"),
        );

        // 10. Refused secret-token:abc.
        let refused_secret_scheme = &groups[9];
        assert_group_field(refused_secret_scheme, "kind", "url");
        assert_group_field(refused_secret_scheme, "scheme", "other");
        assert_refused(
            &lines_in_group(trace, refused_secret_scheme),
            "scheme not allowed",
        );

        // 11. Refused over-length input with an over-length scheme prefix (no `scheme` over 8192 bytes).
        let refused_over_length = &groups[10];
        assert_group_field(refused_over_length, "kind", "url");
        assert_no_group_field(refused_over_length, "scheme");
        assert_refused(&lines_in_group(trace, refused_over_length), "URL too long");

        // 12. Refused URL with no scheme.
        let refused_no_scheme = &groups[11];
        assert_group_field(refused_no_scheme, "kind", "url");
        assert_no_group_field(refused_no_scheme, "scheme");
        assert_refused(&lines_in_group(trace, refused_no_scheme), "invalid URL");

        // 13. Refused over-length https URL (no `scheme` over 8192 bytes).
        let refused_over_length_https = &groups[12];
        assert_group_field(refused_over_length_https, "kind", "url");
        assert_no_group_field(refused_over_length_https, "scheme");
        assert_refused(
            &lines_in_group(trace, refused_over_length_https),
            "URL too long",
        );

        // 14. Accepted open_path on a folder.
        let accepted_folder = &groups[13];
        assert_group_field(accepted_folder, "kind", "open");
        assert_no_group_field(accepted_folder, "scheme");
        assert_handed_off(&lines_in_group(trace, accepted_folder), None);

        // 15. Refused reveal_path on an invalid path (`InvalidPath`).
        let refused_invalid_path = &groups[14];
        assert_group_field(refused_invalid_path, "kind", "reveal");
        assert_no_group_field(refused_invalid_path, "scheme");
        assert_refused(&lines_in_group(trace, refused_invalid_path), "invalid path");

        // 16. Accepted http://[::1]:8080/ (`host` logged as the parser gives it).
        let accepted_ipv6 = &groups[15];
        assert_group_field(accepted_ipv6, "kind", "url");
        assert_group_field(accepted_ipv6, "scheme", "http");
        assert_handed_off(
            &lines_in_group(trace, accepted_ipv6),
            expected_ipv6_host.host_str(),
        );

        // No WARN or ERROR in tracing, and nothing written to the diagnostic log.
        let warnings_or_errors: Vec<TraceLine> = trace
            .lines()
            .into_iter()
            .filter(|line| {
                line.target.starts_with("yard_shell")
                    && matches!(line.level, tracing::Level::WARN | tracing::Level::ERROR)
            })
            .collect();
        assert!(
            warnings_or_errors.is_empty(),
            "expected no WARN or ERROR tracing events, got {warnings_or_errors:#?}"
        );

        let records: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|record| record.target.starts_with("yard"))
            .collect();
        assert!(
            records.is_empty(),
            "external-open must not write to the diagnostic log, got {records:#?}"
        );

        // Privacy: no secret URL part, address, userinfo, file name, or temp path appears anywhere.
        let dir_path = dir.path().to_string_lossy().into_owned();
        let dir_name = dir
            .path()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let private_dir_str = private_dir.to_string_lossy().into_owned();
        let blocked_script_str = blocked_script.to_string_lossy().into_owned();
        let missing_file_str = missing_file.to_string_lossy().into_owned();

        let over_length_needle = "q".repeat(32);
        let over_length_https_needle = "z".repeat(32);

        let forbidden = [
            "secret-path",
            "token=",
            "abc",
            "frag",
            "user",
            "pass",
            "someone@",
            "alert",
            "subject",
            "secret-token",
            "overlong-payload",
            "overlong.example",
            "no-scheme-secret",
            "relative-secret-dir",
            "secret-file.txt",
            "yard-private-folder",
            "secret-probe.sh",
            "secret-probe",
            "missing-secret.txt",
            "missing-secret",
            &over_length_needle,
            &over_length_https_needle,
            &dir_path,
            &dir_name,
            &private_dir_str,
            &blocked_script_str,
            &missing_file_str,
        ];

        trace.assert_absent(&forbidden, "external-open logs leaked input");
    });
}
