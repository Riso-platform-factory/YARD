#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug)]
pub struct SpanRecord {
    pub id: u64,
    pub parent_id: Option<u64>,
    pub name: String,
    pub level: tracing::Level,
    pub target: String,
    pub fields: BTreeMap<String, String>,
}

impl SpanRecord {
    pub fn field(&self, key: &str) -> Option<&str> {
        self.fields.get(key).map(|v| v.trim_matches('"'))
    }
}

#[derive(Clone, Debug)]
pub struct EventRecord {
    pub span_id: Option<u64>,
    pub level: tracing::Level,
    pub target: String,
    pub message: String,
    pub fields: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
pub struct DiagnosticRecord {
    pub span_id: Option<u64>,
    pub level: log::Level,
    pub target: String,
    pub message: String,
}

pub fn is_suppressed_dependency(target: &str) -> bool {
    let crate_name = target.split_once("::").map_or(target, |(name, _)| name);
    matches!(
        crate_name,
        "rustls_platform_verifier" | "rustls_native_certs" | "notify"
    )
}

pub fn map_log_level(level: log::Level) -> tracing::Level {
    match level {
        log::Level::Error => tracing::Level::ERROR,
        log::Level::Warn => tracing::Level::WARN,
        log::Level::Info => tracing::Level::INFO,
        log::Level::Debug => tracing::Level::DEBUG,
        log::Level::Trace => tracing::Level::TRACE,
    }
}

pub fn strip_quotes(value: String) -> String {
    value
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .map(str::to_owned)
        .unwrap_or(value)
}

pub struct CaptureSnapshot {
    pub spans: BTreeMap<u64, SpanRecord>,
    pub events: Vec<EventRecord>,
    pub diags: Vec<DiagnosticRecord>,
    pub all_lines: Vec<String>,
}

pub fn snapshot_capture(trace: &yard_test::Trace) -> CaptureSnapshot {
    let mut spans = BTreeMap::new();
    let mut events = Vec::new();
    let mut diags = Vec::new();
    let mut all_lines = Vec::new();

    for group in trace.groups() {
        if is_suppressed_dependency(&group.target) {
            continue;
        }
        let fields: BTreeMap<String, String> = group
            .fields
            .into_iter()
            .map(|(k, v)| (k, strip_quotes(v)))
            .collect();
        all_lines.push(format!("SPAN {} {} {fields:?}", group.target, group.name));
        spans.insert(
            group.id,
            SpanRecord {
                id: group.id,
                parent_id: group.parent,
                name: group.name,
                level: group.level,
                target: group.target,
                fields,
            },
        );
    }

    for line in trace.lines() {
        if is_suppressed_dependency(&line.target) {
            continue;
        }
        let fields: BTreeMap<String, String> = line
            .fields
            .into_iter()
            .map(|(k, v)| (k, strip_quotes(v)))
            .collect();
        let message = strip_quotes(line.message);
        all_lines.push(format!(
            "EVENT {:?} {} {} {fields:?}",
            line.level, line.target, message
        ));
        events.push(EventRecord {
            span_id: line.group,
            level: line.level,
            target: line.target,
            message,
            fields,
        });
    }

    for record in trace.records() {
        if is_suppressed_dependency(&record.target) {
            continue;
        }
        let trace_level = map_log_level(record.level);
        all_lines.push(format!(
            "LOG {:?} {} {}",
            record.level, record.target, record.message
        ));
        all_lines.push(format!(
            "EVENT {trace_level:?} {} {} {{}}",
            record.target, record.message
        ));
        events.push(EventRecord {
            span_id: record.group,
            level: trace_level,
            target: record.target.clone(),
            message: record.message.clone(),
            fields: BTreeMap::new(),
        });
        diags.push(DiagnosticRecord {
            span_id: record.group,
            level: record.level,
            target: record.target,
            message: record.message,
        });
    }

    CaptureSnapshot {
        spans,
        events,
        diags,
        all_lines,
    }
}

impl CaptureSnapshot {
    pub fn spans_named(&self, name: &str) -> Vec<&SpanRecord> {
        self.spans
            .values()
            .filter(|span| span.name == name)
            .collect()
    }

    pub fn in_span(&self, mut current: Option<u64>, target_span: u64) -> bool {
        let mut seen = BTreeSet::new();
        while let Some(id) = current {
            if id == target_span {
                return true;
            }
            if !seen.insert(id) {
                break;
            }
            current = self.spans.get(&id).and_then(|span| span.parent_id);
        }
        false
    }

    pub fn events_in(&self, span_id: u64) -> Vec<&EventRecord> {
        self.events
            .iter()
            .filter(|event| self.in_span(event.span_id, span_id))
            .collect()
    }

    pub fn diags_in(&self, span_id: u64) -> Vec<&DiagnosticRecord> {
        self.diags
            .iter()
            .filter(|diag| self.in_span(diag.span_id, span_id))
            .collect()
    }
}
