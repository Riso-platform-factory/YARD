use gpui::TestAppContext;
use yard_log_capture::{DiagnosticRecord, Trace, TraceGroup, TraceLine};
use yard_shell::{self as shell, Extension, MAX_SECRET_BYTES, SecretError, SecretStore};

yard_log_capture::install_before_main!();

fn field<'a>(
    fields: &'a std::collections::BTreeMap<String, String>,
    name: &str,
) -> Option<&'a str> {
    fields.get(name).map(|v| v.trim_matches('"'))
}

struct StepCursor {
    groups: usize,
    lines: usize,
    records: usize,
}

impl StepCursor {
    fn new(trace: &Trace) -> Self {
        Self {
            groups: trace.groups().len(),
            lines: trace.lines().len(),
            records: trace.records().len(),
        }
    }

    fn take(&mut self, trace: &Trace) -> (Vec<TraceGroup>, Vec<TraceLine>, Vec<DiagnosticRecord>) {
        let all_groups = trace.groups();
        let all_lines = trace.lines();
        let all_records = trace.records();
        let groups = all_groups[self.groups..]
            .iter()
            .filter(|span| span.target.starts_with("yard_shell") && span.name == "secret")
            .cloned()
            .collect();
        let lines = all_lines[self.lines..]
            .iter()
            .filter(|line| line.target.starts_with("yard_shell"))
            .cloned()
            .collect();
        let records = all_records[self.records..]
            .iter()
            .filter(|record| record.target.starts_with("yard_shell"))
            .cloned()
            .collect();
        self.groups = all_groups.len();
        self.lines = all_lines.len();
        self.records = all_records.len();
        (groups, lines, records)
    }
}

fn assert_secret_span(spans: &[TraceGroup], expected_extension: &str, expected_op: &str) -> u64 {
    assert_eq!(
        spans.len(),
        1,
        "expected exactly one `secret` span for op={expected_op}, got {spans:#?}"
    );
    let span = &spans[0];
    assert_eq!(
        span.level,
        tracing::Level::INFO,
        "`secret` must be an info_span: {span:#?}"
    );
    assert_eq!(
        field(&span.fields, "extension"),
        Some(expected_extension),
        "expected extension={expected_extension:?} on `secret` span: {span:#?}"
    );
    assert_eq!(
        field(&span.fields, "op"),
        Some(expected_op),
        "expected op={expected_op:?} on `secret` span: {span:#?}"
    );
    span.id
}

fn events_in_span(trace: &Trace, events: &[TraceLine], span_id: u64) -> Vec<TraceLine> {
    let ids = yard_log_capture::group_and_descendants(&trace.groups(), span_id);
    events
        .iter()
        .filter(|event| event.group.is_some_and(|id| ids.contains(&id)))
        .cloned()
        .collect()
}

fn assert_no_warn_or_error(events: &[TraceLine], diagnostics: &[DiagnosticRecord]) {
    let bad_events: Vec<_> = events
        .iter()
        .filter(|e| matches!(e.level, tracing::Level::WARN | tracing::Level::ERROR))
        .collect();
    assert!(
        bad_events.is_empty(),
        "expected no WARN or ERROR tracing events, got {bad_events:#?}"
    );
    assert!(
        diagnostics.is_empty(),
        "expected no diagnostic log records, got {diagnostics:#?}"
    );
}

#[gpui::test]
fn secret_operations_log_groups_levels_and_never_leak_key_or_value(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let key = "user-token-xyz";
        let bad_key = "bad user-token-xyz/secret";
        let value = b"s3cr3t-value";
        let oversized: Vec<u8> = b"s3cr3t-value"
            .iter()
            .copied()
            .cycle()
            .take(MAX_SECRET_BYTES + 1)
            .collect();

        let store = SecretStore::memory();
        let app = cx.new_app();
        let ext = app.update(|cx| {
            shell::set_secret_store(cx, store.clone());
            Extension::new(cx, "vault").unwrap()
        });
        let mut cursor = StepCursor::new(trace);

        macro_rules! await_task {
            ($task:expr) => {{
                let task = $task;
                app.run_until_parked();
                futures::FutureExt::now_or_never(task).expect("task completed")
            }};
        }

        // 1. Successful set: secret{extension="vault", op="set"} with debug "stored".
        await_task!(app.read(|cx| ext.set_secret(key, value, cx))).unwrap();
        let (spans, events, diagnostics) = cursor.take(trace);
        let span_id = assert_secret_span(&spans, "vault", "set");
        let in_span = events_in_span(trace, &events, span_id);
        assert!(
            in_span
                .iter()
                .any(|e| e.level == tracing::Level::DEBUG && e.message == "stored"),
            "expected DEBUG `stored` inside secret{{op=set}}, got {in_span:#?}"
        );
        assert_no_warn_or_error(&events, &diagnostics);

        // 2. Successful get (found = true): secret{extension="vault", op="get"} with debug "read" found=true.
        let loaded = await_task!(app.read(|cx| ext.get_secret(key, cx)))
            .unwrap()
            .expect("entry must exist");
        assert_eq!(loaded.expose(), value);
        let (spans, events, diagnostics) = cursor.take(trace);
        let span_id = assert_secret_span(&spans, "vault", "get");
        let in_span = events_in_span(trace, &events, span_id);
        assert!(
            in_span.iter().any(|e| {
                e.level == tracing::Level::DEBUG
                    && e.message == "read"
                    && field(&e.fields, "found") == Some("true")
            }),
            "expected DEBUG `read` with found=true inside secret{{op=get}}, got {in_span:#?}"
        );
        assert_no_warn_or_error(&events, &diagnostics);

        // 3. Successful delete: secret{extension="vault", op="delete"} with debug "deleted".
        await_task!(app.read(|cx| ext.delete_secret(key, cx))).unwrap();
        let (spans, events, diagnostics) = cursor.take(trace);
        let span_id = assert_secret_span(&spans, "vault", "delete");
        let in_span = events_in_span(trace, &events, span_id);
        assert!(
            in_span
                .iter()
                .any(|e| e.level == tracing::Level::DEBUG && e.message == "deleted"),
            "expected DEBUG `deleted` inside secret{{op=delete}}, got {in_span:#?}"
        );
        assert_no_warn_or_error(&events, &diagnostics);

        // 4. Successful get of missing entry (found = false): debug "read" found=false.
        assert!(
            await_task!(app.read(|cx| ext.get_secret(key, cx)))
                .unwrap()
                .is_none()
        );
        let (spans, events, diagnostics) = cursor.take(trace);
        let span_id = assert_secret_span(&spans, "vault", "get");
        let in_span = events_in_span(trace, &events, span_id);
        assert!(
            in_span.iter().any(|e| {
                e.level == tracing::Level::DEBUG
                    && e.message == "read"
                    && field(&e.fields, "found") == Some("false")
            }),
            "expected DEBUG `read` with found=false inside secret{{op=get}}, got {in_span:#?}"
        );
        assert_no_warn_or_error(&events, &diagnostics);

        // 5. Refusal InvalidKey: info "refused" with reason="invalid secret key".
        assert_eq!(
            await_task!(app.read(|cx| ext.set_secret(bad_key, value, cx))),
            Err(SecretError::InvalidKey)
        );
        let (spans, events, diagnostics) = cursor.take(trace);
        let span_id = assert_secret_span(&spans, "vault", "set");
        let in_span = events_in_span(trace, &events, span_id);
        assert!(
            in_span.iter().any(|e| {
                e.level == tracing::Level::INFO
                    && e.message == "refused"
                    && field(&e.fields, "reason") == Some("invalid secret key")
            }),
            "expected INFO `refused` with reason='invalid secret key', got {in_span:#?}"
        );
        assert_no_warn_or_error(&events, &diagnostics);

        // 6. Refusal TooLarge: info "refused" with reason="secret too large".
        assert_eq!(
            await_task!(app.read(|cx| ext.set_secret(key, &oversized, cx))),
            Err(SecretError::TooLarge)
        );
        let (spans, events, diagnostics) = cursor.take(trace);
        let span_id = assert_secret_span(&spans, "vault", "set");
        let in_span = events_in_span(trace, &events, span_id);
        assert!(
            in_span.iter().any(|e| {
                e.level == tracing::Level::INFO
                    && e.message == "refused"
                    && field(&e.fields, "reason") == Some("secret too large")
            }),
            "expected INFO `refused` with reason='secret too large', got {in_span:#?}"
        );
        assert_no_warn_or_error(&events, &diagnostics);

        // 7. Denied: info "denied", no warn/error, no diagnostic log.
        store.fail_next(SecretError::Denied);
        assert_eq!(
            await_task!(app.read(|cx| ext.get_secret(key, cx))).err(),
            Some(SecretError::Denied)
        );
        let (spans, events, diagnostics) = cursor.take(trace);
        let span_id = assert_secret_span(&spans, "vault", "get");
        let in_span = events_in_span(trace, &events, span_id);
        assert!(
            in_span.iter().any(|e| {
                e.level == tracing::Level::INFO
                    && e.message == "denied"
                    && field(&e.fields, "reason") == Some("access to the secret store denied")
            }),
            "expected INFO `denied` with reason='access to the secret store denied', got {in_span:#?}"
        );
        assert_no_warn_or_error(&events, &diagnostics);

        // 8. Unavailable: WARN inside group + one log::warn!, no ERROR.
        store.fail_next(SecretError::Unavailable);
        assert_eq!(
            await_task!(app.read(|cx| ext.get_secret(key, cx))).err(),
            Some(SecretError::Unavailable)
        );
        let (spans, events, diagnostics) = cursor.take(trace);
        let span_id = assert_secret_span(&spans, "vault", "get");
        let in_span = events_in_span(trace, &events, span_id);
        assert!(
            in_span.iter().any(|e| e.level == tracing::Level::WARN),
            "expected WARN inside secret{{op=get}} on Unavailable, got {in_span:#?}"
        );
        assert!(
            !events.iter().any(|e| e.level == tracing::Level::ERROR),
            "Unavailable must not emit tracing ERROR, got {events:#?}"
        );
        let diag_warns: Vec<_> = diagnostics
            .iter()
            .filter(|record| record.level == log::Level::Warn)
            .collect();
        let diag_errors: Vec<_> = diagnostics
            .iter()
            .filter(|record| record.level == log::Level::Error)
            .collect();
        assert_eq!(
            diag_warns.len(),
            1,
            "Unavailable must emit exactly one log::warn!, got {diagnostics:#?}"
        );
        assert!(
            diag_errors.is_empty(),
            "Unavailable must not emit log::error!, got {diagnostics:#?}"
        );
        assert!(
            diag_warns[0]
                .message
                .contains(&SecretError::Unavailable.to_string()),
            "log::warn! on Unavailable should carry the fixed text, got {:?}",
            diag_warns[0].message
        );

        // 9. Failed: WARN inside group + one log::warn!, no ERROR.
        store.fail_next(SecretError::Failed);
        assert_eq!(
            await_task!(app.read(|cx| ext.set_secret(key, value, cx))),
            Err(SecretError::Failed)
        );
        let (spans, events, diagnostics) = cursor.take(trace);
        let span_id = assert_secret_span(&spans, "vault", "set");
        let in_span = events_in_span(trace, &events, span_id);
        assert!(
            in_span.iter().any(|e| e.level == tracing::Level::WARN),
            "expected WARN inside secret{{op=set}} on Failed, got {in_span:#?}"
        );
        assert!(
            !events.iter().any(|e| e.level == tracing::Level::ERROR),
            "Failed must not emit tracing ERROR, got {events:#?}"
        );
        let diag_warns: Vec<_> = diagnostics
            .iter()
            .filter(|record| record.level == log::Level::Warn)
            .collect();
        let diag_errors: Vec<_> = diagnostics
            .iter()
            .filter(|record| record.level == log::Level::Error)
            .collect();
        assert_eq!(
            diag_warns.len(),
            1,
            "Failed must emit exactly one log::warn!, got {diagnostics:#?}"
        );
        assert!(
            diag_errors.is_empty(),
            "Failed must not emit log::error!, got {diagnostics:#?}"
        );
        assert!(
            diag_warns[0]
                .message
                .contains(&SecretError::Failed.to_string()),
            "log::warn! on Failed should carry the fixed text, got {:?}",
            diag_warns[0].message
        );

        // Privacy: no span, trace event, or diagnostic line holds the key or the value.
        trace.assert_absent(
            &[key, bad_key, "s3cr3t-value"],
            "log output must not contain secret key or value",
        );

        app.quit();
        app.run_until_parked();
    });
}
