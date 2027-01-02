//! Every test recorder uses the shared capture unless it needs an active subscriber.

#[path = "support/test_sources.rs"]
mod test_sources;
use std::{collections::BTreeSet, fs};
use test_sources::{collect_files, repository, strip_source};

const ALLOW: &[(&str, &str)] = &[
    (
        "app/yard/tests/a11y_preferences_logging.rs",
        "Inspects initial preferences while the apply group is created.",
    ),
    (
        "app/yard/tests/cache_dir.rs",
        "Checks the thread performing cache-directory work.",
    ),
    (
        "app/yard/tests/window_bars_support/linux_controls.rs",
        "Checks window-control work on the executing thread.",
    ),
    (
        "crates/yard_keymap/tests/support/meanwhile.rs",
        "Changes the file between write preparation and comparison.",
    ),
    (
        "crates/yard_keymap/tests/support/poll_trace.rs",
        "Coordinates file polling with changes made during the operation.",
    ),
    (
        "crates/yard_log/tests/hang_log.rs",
        "Tests the logging engine with its own process-wide logger.",
    ),
    (
        "crates/yard_log_capture/tests/logs_capture_logs_subscriber_conflict.rs",
        "Tests atomic refusal when both subscriber and logger conflict.",
    ),
    (
        "crates/yard_log_capture/tests/logs_logger_conflict.rs",
        "Tests refusal of a conflicting diagnostic logger.",
    ),
    (
        "crates/yard_log_capture/tests/logs_nesting.rs",
        "Tests refusal of captures nested inside a scoped subscriber.",
    ),
    (
        "crates/yard_log_capture/tests/logs_subscriber_conflict.rs",
        "Tests refusal of a conflicting global subscriber.",
    ),
    (
        "crates/yard_migrate/tests/support/lock_dir_after_backup.rs",
        "Locks the directory after its backup is created.",
    ),
    (
        "crates/yard_settings/tests/policy_diagnostics_without_tracing.rs",
        "Checks diagnostic warnings with no tracing subscriber listening.",
    ),
    (
        "crates/yard_settings/tests/write_background.rs",
        "Checks the write thread and runs hooks during file writes.",
    ),
    (
        "crates/yard_settings/tests/write_baseline.rs",
        "Checks the thread that reads the file baseline.",
    ),
    (
        "crates/yard_settings/tests/write_retry_authorization.rs",
        "Changes file contents or permissions during a write attempt.",
    ),
    (
        "crates/yard_shell/tests/background_jobs.rs",
        "Runs scheduler callbacks while cancellation groups open.",
    ),
    (
        "crates/yard_shell/tests/extension_data_logging.rs",
        "Checks the threads that execute database work and callbacks.",
    ),
    (
        "crates/yard_shell/tests/global_shortcuts_portal_logging.rs",
        "Pauses portal registration at its logged result.",
    ),
    (
        "crates/yard_shell/tests/global_shortcuts_x11_logging.rs",
        "Checks worker threads and runs registration hooks.",
    ),
    (
        "crates/yard_shell/tests/printing_export_cancel_layout.rs",
        "Blocks layout to race cancellation against export.",
    ),
    (
        "crates/yard_shell/tests/printing_export_cancel_layout_logging.rs",
        "Checks cancellation threads and group-close order.",
    ),
    (
        "crates/yard_shell/tests/websocket_lifetime_logging.rs",
        "Checks worker lifetime and the threads closing connection groups.",
    ),
    (
        "crates/yard_ui/tests/support/span_close_trace.rs",
        "Checks settings-write close order around theme application.",
    ),
    (
        "tooling/xtask/tests/bundle_linux_flatpak.rs",
        "Interrupts bundling when the selected event is emitted.",
    ),
    (
        "tooling/xtask/tests/bundle_universal_logging.rs",
        "Checks group exit order against executed build commands.",
    ),
];

fn implements_recorder(source: &str) -> bool {
    let source = strip_source(source, false);
    let tokens: Vec<_> = source
        .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_' && !"<>:{};".contains(ch))
        .flat_map(|part| {
            let mut tokens = Vec::new();
            let mut start = 0;
            for (offset, ch) in part.char_indices() {
                if "<>:{};".contains(ch) {
                    if start < offset {
                        tokens.push(&part[start..offset]);
                    }
                    tokens.push(&part[offset..offset + 1]);
                    start = offset + 1;
                }
            }
            if start < part.len() {
                tokens.push(&part[start..]);
            }
            tokens
        })
        .collect();
    fn skip_generics(tokens: &[&str], cursor: &mut usize) {
        if tokens.get(*cursor) != Some(&"<") {
            return;
        }
        let mut depth = 0;
        while let Some(token) = tokens.get(*cursor) {
            *cursor += 1;
            match *token {
                "<" => depth += 1,
                ">" => {
                    depth -= 1;
                    if depth == 0 {
                        return;
                    }
                }
                _ => {}
            }
        }
    }
    for (index, token) in tokens.iter().enumerate() {
        if *token != "impl" {
            continue;
        }
        let mut cursor = index + 1;
        skip_generics(&tokens, &mut cursor);
        let Some(mut name) = tokens.get(cursor).copied() else {
            continue;
        };
        cursor += 1;
        while tokens.get(cursor..cursor + 2) == Some(&[":", ":"]) {
            let Some(segment) = tokens.get(cursor + 2) else {
                break;
            };
            name = segment;
            cursor += 3;
        }
        skip_generics(&tokens, &mut cursor);
        if matches!(name, "Subscriber" | "Layer" | "Log") && tokens.get(cursor) == Some(&"for") {
            return true;
        }
    }
    false
}

#[test]
fn test_log_recorders_use_the_shared_capture() {
    let repo = repository();
    let files = collect_files(&repo);
    let allow: BTreeSet<_> = ALLOW
        .iter()
        .map(|(path, reason)| {
            assert!(
                !reason.is_empty(),
                "recorder exception {path} needs a reason"
            );
            assert!(
                files.contains(*path),
                "stale recorder exception {path}: file is not a test source"
            );
            let source = fs::read_to_string(repo.join(path)).expect("read recorder exception");
            assert!(
                implements_recorder(&source),
                "stale recorder exception {path}: no recorder remains; use yard_log_capture"
            );
            *path
        })
        .collect();
    assert_eq!(allow.len(), ALLOW.len(), "duplicate recorder exceptions");
    let violations: Vec<_> = files
        .iter()
        .filter(|path| !allow.contains(path.as_str()))
        .filter(|path| {
            implements_recorder(&fs::read_to_string(repo.join(path)).expect("read test source"))
        })
        .map(|path| {
            format!(
                "{path}: use yard_log_capture instead of implementing Subscriber, Layer, or Log"
            )
        })
        .collect();
    assert!(violations.is_empty(), "{}", violations.join("\n"));
}

#[test]
fn recognizes_recorder_implementations_in_sample_texts() {
    for source in [
        "impl Subscriber for Recorder {}",
        "impl tracing::Subscriber for Recorder {}",
        "impl<T> Layer<T> for Recorder {}",
        "impl<S: tracing::Subscriber + for<'a> LookupSpan<'a>> tracing_subscriber::Layer<S> for Recorder {}",
        "impl log::Log for Recorder {}",
    ] {
        assert!(implements_recorder(source), "missed {source}");
    }
    for source in [
        "// impl Subscriber for Recorder {}",
        "const SAMPLE: &str = \"impl tracing::Subscriber for Recorder {}\";",
        "impl<T: Subscriber> Helper<T> {}",
        "impl SubscriberLike for Recorder {}",
        "fn f() { yard_log_capture::capture_logs(|_| {}); }",
    ] {
        assert!(!implements_recorder(source), "false positive {source}");
    }
}
