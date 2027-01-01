#![allow(dead_code)]

use std::time::{Duration, Instant};
use yard_log_capture::{DiagnosticRecord, Trace, TraceGroup, TraceLine};

pub fn is_tls_verifier(target: &str) -> bool {
    let name = target.split_once("::").map_or(target, |(name, _)| name);
    matches!(name, "rustls_platform_verifier" | "rustls_native_certs")
}

pub fn is_http_stack(target: &str, include_ws: bool) -> bool {
    let name = target.split_once("::").map_or(target, |(name, _)| name);
    matches!(
        name,
        "reqwest" | "zed_reqwest" | "hyper" | "hyper_util" | "hyper_rustls" | "h2" | "rustls"
    ) || (include_ws && matches!(name, "tungstenite" | "tokio_tungstenite"))
}

fn stack_message(error: bool) -> &'static str {
    if error {
        "HTTP stack error"
    } else {
        "HTTP stack warning"
    }
}

pub fn filter_groups(groups: Vec<TraceGroup>, include_ws: bool) -> Vec<TraceGroup> {
    groups
        .into_iter()
        .filter_map(|mut group| {
            if is_tls_verifier(&group.target) {
                return None;
            }
            if is_http_stack(&group.target, include_ws) {
                if group.level > tracing::Level::WARN {
                    return None;
                }
                group.fields.clear();
                group.fields.insert(
                    "message".to_owned(),
                    stack_message(group.level == tracing::Level::ERROR).to_owned(),
                );
            }
            Some(group)
        })
        .collect()
}

pub fn filter_lines(lines: Vec<TraceLine>, include_ws: bool) -> Vec<TraceLine> {
    lines
        .into_iter()
        .filter_map(|mut line| {
            if is_tls_verifier(&line.target) {
                return None;
            }
            if is_http_stack(&line.target, include_ws) {
                if line.level > tracing::Level::WARN {
                    return None;
                }
                line.message = stack_message(line.level == tracing::Level::ERROR).to_owned();
                line.fields.clear();
            }
            Some(line)
        })
        .collect()
}

pub fn filter_records(records: Vec<DiagnosticRecord>, include_ws: bool) -> Vec<DiagnosticRecord> {
    records
        .into_iter()
        .filter_map(|mut record| {
            if is_tls_verifier(&record.target) {
                return None;
            }
            if is_http_stack(&record.target, include_ws) {
                if record.level > log::Level::Warn {
                    return None;
                }
                record.message = stack_message(record.level == log::Level::Error).to_owned();
            }
            Some(record)
        })
        .collect()
}

pub fn wait_for_groups_closed(trace: &Trace, requirements: &[(&str, usize)], timeout: Duration) {
    let deadline = Instant::now() + timeout;
    loop {
        let groups = trace.groups();
        let ready = requirements.iter().all(|(name, expected)| {
            let matching: Vec<_> = groups.iter().filter(|g| g.name == *name).collect();
            matching.len() >= *expected && matching.iter().all(|g| g.closed)
        });
        if ready {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for groups to close: requirements={requirements:?}, groups={groups:#?}"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

pub fn field_value<'a>(group: &'a TraceGroup, key: &str) -> Option<&'a str> {
    group.fields.get(key).map(|v| v.trim_matches('"'))
}

pub fn line_field<'a>(line: &'a TraceLine, key: &str) -> Option<&'a str> {
    line.fields.get(key).map(|v| v.trim_matches('"'))
}

pub fn render_filtered(
    groups: &[TraceGroup],
    lines: &[TraceLine],
    records: &[DiagnosticRecord],
) -> Vec<String> {
    let mut out = Vec::with_capacity(groups.len() + lines.len() + records.len());
    for g in groups {
        out.push(format!(
            "span {} {} {} {:?}",
            g.level, g.target, g.name, g.fields
        ));
    }
    for l in lines {
        out.push(format!(
            "event {} {}: {} {:?}",
            l.level, l.target, l.message, l.fields
        ));
    }
    for r in records {
        out.push(format!("log {} {}: {}", r.level, r.target, r.message));
    }
    out
}

pub fn assert_absent_ci(entries: &[String], secrets: &[&str], context: &str) {
    let lowered: Vec<String> = entries.iter().map(|e| e.to_ascii_lowercase()).collect();
    for needle in secrets {
        let needle_lower = needle.to_ascii_lowercase();
        assert!(
            lowered.iter().all(|entry| !entry.contains(&needle_lower)),
            "{context} leaked sensitive data ({needle}): {entries:#?}"
        );
    }
}
