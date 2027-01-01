use gpui::TestAppContext;
use std::{collections::BTreeMap, fmt::Write as _};
use yard_log_capture::{Trace, TraceGroup};
use yard_shell as shell;

yard_log_capture::install_before_main!();

fn format_group(group: &TraceGroup) -> String {
    let mut text = group.name.clone();
    for (key, value) in &group.fields {
        write!(text, " {key}={}", value.trim_matches('"')).unwrap();
    }
    text
}

fn ancestor_stack(by_id: &BTreeMap<u64, &TraceGroup>, id: Option<u64>) -> Vec<String> {
    let mut stack = Vec::new();
    let mut cur = id;
    while let Some(gid) = cur {
        let Some(group) = by_id.get(&gid) else {
            break;
        };
        stack.push(format_group(group));
        cur = group.parent;
    }
    stack.reverse();
    stack
}

fn errors(trace: &Trace) -> Vec<String> {
    trace
        .records()
        .into_iter()
        .filter(|record| {
            record.target.starts_with("yard_shell") && record.level == log::Level::Error
        })
        .map(|record| record.message)
        .collect()
}

struct Marks {
    lines: usize,
    records: usize,
}

impl Marks {
    fn now(trace: &Trace) -> Self {
        Self {
            lines: trace.lines().len(),
            records: trace.records().len(),
        }
    }
}

fn events_since(trace: &Trace, marks: &Marks) -> Vec<(Vec<String>, String)> {
    let all_groups = trace.groups();
    let by_id: BTreeMap<u64, &TraceGroup> = all_groups.iter().map(|g| (g.id, g)).collect();
    let mut merged = Vec::new();
    for line in &trace.lines()[marks.lines..] {
        if !line.target.starts_with("yard_shell") {
            continue;
        }
        let stack = ancestor_stack(&by_id, line.group);
        let group = stack.last().map(String::as_str).unwrap_or("none");
        let mut text = format!("{group}: {}", line.level);
        if !line.message.is_empty() {
            write!(text, " message={}", line.message).unwrap();
        }
        for (key, value) in &line.fields {
            write!(text, " {key}={}", value.trim_matches('"')).unwrap();
        }
        merged.push((line.order, (stack, text)));
    }
    for record in &trace.records()[marks.records..] {
        if !record.target.starts_with("yard_shell") {
            continue;
        }
        let level = match record.level {
            log::Level::Error => tracing::Level::ERROR,
            log::Level::Warn => tracing::Level::WARN,
            log::Level::Info => tracing::Level::INFO,
            log::Level::Debug => tracing::Level::DEBUG,
            log::Level::Trace => tracing::Level::TRACE,
        };
        let stack = ancestor_stack(&by_id, record.group);
        let group = stack.last().map(String::as_str).unwrap_or("none");
        let text = format!("{group}: {level} message={}", record.message);
        merged.push((record.order, (stack, text)));
    }
    merged.sort_by_key(|(order, _)| *order);
    merged.into_iter().map(|(_, item)| item).collect()
}

fn stacks_since(trace: &Trace, from: usize) -> Vec<Vec<String>> {
    let all_groups = trace.groups();
    let by_id: BTreeMap<u64, &TraceGroup> = all_groups.iter().map(|g| (g.id, g)).collect();
    all_groups[from..]
        .iter()
        .filter(|group| group.target.starts_with("yard_shell"))
        .map(|group| ancestor_stack(&by_id, Some(group.id)))
        .collect()
}

#[gpui::test]
fn file_groups_report_counts_claims_and_private_refusals(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    let paths = [
        "private-title.LABNOTE",
        "private-folder",
        "private-draft.unknown",
    ]
    .map(|name| folder.path().join(name));
    yard_log_capture::capture_logs(|trace| {
        cx.update(|cx| {
            yard_ui::init(cx);
            for path in &paths {
                shell::open_files(cx, vec![path.clone()]);
            }
            let owner = shell::Extension::new(cx, "notes").unwrap();
            owner.on_open_files(cx, &["labnote"], |_, _| {
                tracing::debug!(target: "yard_shell", "handler called");
            });
            shell::extensions_loaded(cx);
        });
        cx.run_until_parked();
        assert!(
            !trace
                .lines()
                .iter()
                .any(|line| line.message.contains("handler called"))
        );
        cx.update(shell::files_ready);
        cx.run_until_parked();

        let start = Marks {
            lines: 0,
            records: 0,
        };
        let events = events_since(trace, &start);
        let stacks = stacks_since(trace, 0);
        for (name, field) in [
            ("files-open", "count=1"),
            ("files-ready", "count=3"),
            ("file-open", "extension=labnote"),
        ] {
            assert!(
                stacks.iter().flatten().any(|span| span.starts_with(name)
                    && span.strip_prefix(name).unwrap().starts_with(' ')
                    && span.split_whitespace().any(|part| part == field)),
                "missing {name} with {field}: {stacks:#?}"
            );
        }
        assert!(
            stacks
                .iter()
                .flatten()
                .any(|span| span.starts_with("file-handler-register ")
                    && span
                        .split_whitespace()
                        .any(|part| matches!(part, "extension=notes" | "extension=labnote"))),
            "{stacks:#?}"
        );
        let delivered: Vec<_> = events
            .iter()
            .filter(|(stack, _)| {
                stack
                    .last()
                    .is_some_and(|span| span.starts_with("files-deliver "))
            })
            .collect();
        let initial_error_count = errors(trace).len();
        let invalid_claims = registration_issues(cx, trace);
        assert_eq!(
            (delivered.len(), invalid_claims.len()),
            (2, 0),
            "delivery events: {events:#?}; missing or misplaced registration errors: {invalid_claims:#?}"
        );
        assert_eq!(
            errors(trace).len() - initial_error_count,
            4,
            "{:?}",
            errors(trace)
        );
        for ((stack, line), expected) in delivered.into_iter().zip(["handler called", "delivered"])
        {
            assert!(
                stack.iter().any(|span| span.starts_with("files-ready ")),
                "{stack:?}"
            );
            let group = stack.last().unwrap();
            for field in ["handler=notes", "count=1"] {
                assert!(
                    group.split_whitespace().any(|part| part == field),
                    "{group}"
                );
            }
            assert!(
                line.contains(": DEBUG ") && line.ends_with(expected),
                "{line}"
            );
        }
        assert!(
            events.iter().any(|(stack, line)| {
                stack
                    .last()
                    .is_some_and(|span| span == "file-open extension=labnote")
                    && line.contains(": DEBUG ")
                    && line.ends_with("routed")
            }),
            "{events:#?}"
        );
        for reason in ["no extension", "no handler"] {
            let matching: Vec<_> = events
                .iter()
                .filter(|(_, line)| line.contains(reason))
                .collect();
            assert_eq!(matching.len(), 1, "{events:#?}");
            let (stack, line) = matching[0];
            assert!(
                line.contains(": INFO") && line.contains("refused"),
                "{line}"
            );
            assert!(
                stack
                    .last()
                    .is_some_and(|span| span == "file-open" || span == "file-open extension="),
                "{stack:?}"
            );
        }

        let mark = trace.groups().len();
        cx.update(|cx| shell::open_files(cx, vec![paths[0].clone(); 3]));
        cx.run_until_parked();
        assert!(
            stacks_since(trace, mark)
                .iter()
                .flatten()
                .any(|span| span.starts_with("files-open ")
                    && span.split_whitespace().any(|field| field == "count=3")),
            "the ready batch has its own files-open group"
        );

        let folder_path = folder.path().display().to_string();
        trace.assert_absent(
            &[
                "private-title.LABNOTE",
                "private-folder",
                "private-draft.unknown",
                &folder_path,
            ],
            "file-open logs leaked private path",
        );
    });
}

type RegistrationEvents = (&'static str, &'static str, Vec<(Vec<String>, String)>);

fn registration_issues(cx: &mut TestAppContext, trace: &Trace) -> Vec<RegistrationEvents> {
    cx.update(|cx| {
        let owner = shell::Extension::new(cx, "owner").unwrap();
        owner.on_open_files(cx, &["ln"], |_, _| {});
        let duplicate = shell::Extension::new(cx, "duplicate").unwrap();
        let empty = shell::Extension::new(cx, "empty").unwrap();
        let dotted = shell::Extension::new(cx, "dotted").unwrap();
        let results: Vec<_> = [
            (&duplicate, "duplicate", "LABNOTE"),
            (&owner, "owner", "again"),
            (&empty, "empty", ""),
            (&dotted, "dotted", ".labnote"),
        ]
        .into_iter()
        .map(|(extension, name, claim)| {
            let marks = Marks::now(trace);
            extension.on_open_files(cx, &[claim], |_, _| {});
            (name, claim, events_since(trace, &marks))
        })
        .collect();
        results
            .into_iter()
            .filter(|(name, _, events)| {
                let group = format!("file-handler-register extension={name}");
                let errors: Vec<_> = events
                    .iter()
                    .filter(|(_, line)| line.contains(": ERROR "))
                    .collect();
                errors.len() != 1 || errors[0].0.last() != Some(&group)
            })
            .collect()
    })
}
