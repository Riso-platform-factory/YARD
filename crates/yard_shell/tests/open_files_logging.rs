use gpui::TestAppContext;
use yard_shell as shell;

#[allow(dead_code)]
#[path = "support/open_trace.rs"]
mod open_trace;
use open_trace::{Diagnostics, Trace, errors};

#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&Diagnostics).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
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
    let trace = Trace::including_trace_events();
    tracing::subscriber::with_default(trace.clone(), || {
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
                .since(0)
                .iter()
                .any(|line| line.contains("handler called"))
        );
        cx.update(shell::files_ready);
        cx.run_until_parked();

        let events = trace.events_since(0);
        let stacks = trace.stacks_since(0);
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
        let initial_error_count = errors().len();
        let invalid_claims = registration_issues(cx, &trace);
        assert_eq!(
            (delivered.len(), invalid_claims.len()),
            (2, 0),
            "delivery events: {events:#?}; missing or misplaced registration errors: {invalid_claims:#?}"
        );
        assert_eq!(errors().len() - initial_error_count, 4, "{:?}", errors());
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

        let mark = trace.stack_mark();
        cx.update(|cx| shell::open_files(cx, vec![paths[0].clone(); 3]));
        cx.run_until_parked();
        assert!(
            trace
                .stacks_since(mark)
                .iter()
                .flatten()
                .any(|span| span.starts_with("files-open ")
                    && span.split_whitespace().any(|field| field == "count=3")),
            "the ready batch has its own files-open group"
        );

        trace.assert_private(&[
            "private-title.LABNOTE",
            "private-folder",
            "private-draft.unknown",
            &folder.path().display().to_string(),
        ]);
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
            let mark = trace.mark();
            extension.on_open_files(cx, &[claim], |_, _| {});
            (name, claim, trace.events_since(mark))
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
