use std::{collections::BTreeMap, fmt::Write};
use yard_log_capture::{Trace, TraceGroup};

pub fn format_group(group: &TraceGroup) -> String {
    let mut out = group.name.clone();
    for (k, v) in &group.fields {
        write!(out, " {k}={v}").unwrap();
    }
    out
}

pub fn collect_trace(trace: &Trace) -> (Vec<String>, Vec<String>, Vec<String>) {
    let groups = trace.groups();
    let by_id: BTreeMap<u64, String> = groups
        .iter()
        .map(|group| (group.id, format_group(group)))
        .collect();
    let spans: Vec<String> = by_id.values().cloned().collect();
    let lines: Vec<String> = trace
        .lines()
        .into_iter()
        .filter(|line| line.target.starts_with("ui_gallery"))
        .map(|line| {
            let group = line
                .group
                .and_then(|id| by_id.get(&id))
                .map(String::as_str)
                .unwrap_or("none");
            let mut out = format!("{group}: {}", line.level);
            if !line.message.is_empty() {
                write!(out, " message={}", line.message).unwrap();
            }
            for (k, v) in &line.fields {
                write!(out, " {k}={v}").unwrap();
            }
            out
        })
        .collect();
    let diagnostics: Vec<String> = trace
        .records()
        .into_iter()
        .filter(|record| record.target.starts_with("ui_gallery"))
        .map(|record| format!("{} {}", record.level, record.message))
        .collect();
    (spans, lines, diagnostics)
}
