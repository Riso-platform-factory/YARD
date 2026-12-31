//! Dedicated logging test binary for `yard::CopyFrameTiming` (C3 batch 7, YARD #173 item 2).
//!
//! Runs 20 iterations under `yard_test::capture_logs_on_all_threads` so background
//! executor diagnostics are captured alongside the `copy-frame-timing` span.

use gpui::{TestAppContext, VisualTestContext, WindowHandle, WindowOptions};
use yard_shell as shell;
use yard_test::capture_logs_on_all_threads;

yard_test::install_before_main!();

fn open_shell(cx: &mut TestAppContext) -> WindowHandle<shell::Shell> {
    let open = cx.update(|cx| cx.open_window(WindowOptions::default(), shell::new_shell));
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(open.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let window = slot
        .borrow_mut()
        .take()
        .expect("window open task completed")
        .expect("the shell window opens");
    cx.run_until_parked();
    window
}

fn has_path(text: &str) -> bool {
    if text.contains('\\') {
        return true;
    }
    let bytes = text.as_bytes();
    for (index, &byte) in bytes.iter().enumerate() {
        if byte != b'/' {
            continue;
        }
        let next_looks_like_segment = bytes
            .get(index + 1)
            .is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
        if !next_looks_like_segment {
            continue;
        }
        let starts_path = index == 0
            || matches!(
                bytes[index - 1],
                b' ' | b'\t' | b'\n' | b'\r' | b'=' | b'(' | b'[' | b'{' | b'"' | b'\'' | b':'
            );
        if starts_path {
            return true;
        }
    }
    false
}

fn assert_clean_text(kind: &str, text: &str) {
    assert!(!has_path(text), "{kind} leaked a path: {text:?}");
    for key in ["HOME", "USERPROFILE"] {
        if let Ok(home) = std::env::var(key)
            && !home.is_empty()
        {
            assert!(!text.contains(&home), "{kind} leaked {key}: {text:?}");
        }
    }
}

#[gpui::test(iterations = 20)]
fn copy_frame_timing_logs_one_info_group_without_warnings_errors_or_paths(cx: &mut TestAppContext) {
    cx.update(|cx| {
        yard_ui::init(cx);
        shell::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
    });
    let window = open_shell(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    capture_logs_on_all_threads(|trace| {
        visual.dispatch_action(shell::CopyFrameTiming);
        cx.run_until_parked();

        let copied = cx
            .update(|cx| cx.read_from_clipboard())
            .and_then(|item| item.text())
            .expect("CopyFrameTiming must write text to the clipboard");
        assert!(copied.starts_with("Frame timing"), "{copied:?}");

        let groups: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|group| group.name == "copy-frame-timing")
            .collect();
        assert_eq!(
            groups.len(),
            1,
            "expected exactly one copy-frame-timing group, got: {groups:#?}"
        );
        let group = &groups[0];
        assert_eq!(
            group.level,
            tracing::Level::INFO,
            "copy-frame-timing group must be at INFO"
        );
        assert!(
            group.fields.contains_key("gpu"),
            "copy-frame-timing group must carry gpu field: {group:#?}"
        );

        trace.assert_no_errors();
        let warnings = trace.warnings();
        assert!(
            warnings.is_empty(),
            "copy-frame-timing must not log WARN on success: {warnings:#?}"
        );

        for recorded in trace.groups() {
            assert_clean_text("group name", &recorded.name);
            for (field, value) in recorded.fields {
                assert_clean_text(&format!("group field {field}"), &value);
            }
        }
        for line in trace.lines() {
            assert_clean_text("trace line", &line.message);
            for (field, value) in line.fields {
                assert_clean_text(&format!("trace field {field}"), &value);
            }
        }
        for record in trace.records() {
            assert_clean_text("diagnostic record", &record.message);
        }
    });
}
