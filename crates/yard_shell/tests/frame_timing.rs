//! Tests for `yard::CopyFrameTiming` (C3 batch 7, YARD #173 item 2).

#[allow(dead_code)]
#[path = "../../yard_ui/tests/support/a11y.rs"]
mod a11y;

use gpui::{
    AnyWindowHandle, ClipboardItem, Role, TestAppContext, VisualTestContext, WindowHandle,
    WindowOptions,
};
use yard_shell as shell;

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

fn read_clipboard_text(cx: &mut TestAppContext) -> String {
    cx.update(|cx| cx.read_from_clipboard())
        .and_then(|item| item.text())
        .expect("CopyFrameTiming must write plain text to the clipboard")
}

fn line_starting_with<'a>(text: &'a str, prefix: &str) -> &'a str {
    text.lines()
        .find(|line| line.starts_with(prefix))
        .unwrap_or_else(|| panic!("expected line starting with {prefix:?} in:\n{text}"))
}

fn assert_empty_report(text: &str) {
    assert!(
        text.starts_with("Frame timing"),
        "report must start with `Frame timing`, got:\n{text}"
    );
    for label in ["Draw", "Dirty to present", "Input latency"] {
        let line = line_starting_with(text, label);
        assert!(
            line.contains("no frames measured yet"),
            "empty window line {label:?} must say `no frames measured yet`, got: {line:?}"
        );
    }
    assert!(!has_path(text), "report must not contain paths:\n{text}");
}

#[gpui::test]
fn copy_frame_timing_on_empty_window_copies_report_and_shows_toast(cx: &mut TestAppContext) {
    cx.update(|cx| {
        yard_ui::init(cx);
        shell::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
        cx.write_to_clipboard(ClipboardItem::new_string("sentinel".to_owned()));
    });
    let window = open_shell(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_accessibility_activation();

    visual.dispatch_action(shell::CopyFrameTiming);
    cx.run_until_parked();

    let copied = read_clipboard_text(cx);
    assert_empty_report(&copied);

    let expected_toast = cx.read(|cx| yard_i18n::t(cx, "yard_shell.frame_timing.copied"));
    assert!(
        !expected_toast.starts_with("yard_shell."),
        "yard_shell.frame_timing.copied must resolve in en catalog: {expected_toast:?}"
    );

    let snapshot = AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            assert!(
                shell::has_toast(window, cx),
                "CopyFrameTiming must show a confirmation toast"
            );
            assert_eq!(
                shell::toast_waiting_count(window, cx),
                0,
                "CopyFrameTiming must show exactly one toast"
            );
            window.refresh();
            let _ = window.draw(cx);
            a11y::last_tree(window)
        })
        .expect("window is open");

    let toast_labels: Vec<_> = snapshot
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::Status)
        .filter_map(|(_, node)| node.label())
        .collect();
    assert_eq!(toast_labels, vec![expected_toast.as_ref()]);
}

#[gpui::test]
fn copy_frame_timing_after_draw_reports_percentiles_in_ms(cx: &mut TestAppContext) {
    cx.update(|cx| {
        yard_ui::init(cx);
        shell::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
    });
    let window = open_shell(cx);
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .expect("window is open");
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    visual.dispatch_action(shell::CopyFrameTiming);
    cx.run_until_parked();

    let copied = read_clipboard_text(cx);
    assert!(
        copied.starts_with("Frame timing"),
        "report must start with `Frame timing`, got:\n{copied}"
    );
    let draw = line_starting_with(&copied, "Draw");
    for token in ["p50", "p90", "p99", "max", "ms"] {
        assert!(
            draw.contains(token),
            "measured Draw line must contain {token:?}, got: {draw:?}"
        );
    }
    for label in ["Dirty to present", "Input latency"] {
        let line = line_starting_with(&copied, label);
        assert!(
            line.contains("no frames measured yet"),
            "unpresented window line {label:?} must say `no frames measured yet`, got: {line:?}"
        );
    }
    assert!(
        !has_path(&copied),
        "report must not contain paths:\n{copied}"
    );
}

#[gpui::test]
fn copy_frame_timing_keeps_english_report_and_translates_toast_in_vietnamese(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_i18n::init(cx);
        yard_ui::init(cx);
        shell::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, Some("vi"));
    });
    let window = open_shell(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_accessibility_activation();

    visual.dispatch_action(shell::CopyFrameTiming);
    cx.run_until_parked();

    let copied = read_clipboard_text(cx);
    assert_empty_report(&copied);

    let en: serde_json::Value =
        serde_json::from_str(include_str!("../locales/en.json")).expect("valid en.json");
    let copied_en = en
        .get("frame_timing.copied")
        .and_then(serde_json::Value::as_str)
        .expect("en.json missing frame_timing.copied");
    let expected_toast = cx.read(|cx| yard_i18n::t(cx, "yard_shell.frame_timing.copied"));
    assert_ne!(
        expected_toast.as_ref(),
        copied_en,
        "yard_shell.frame_timing.copied must translate into Vietnamese"
    );
    assert!(
        !expected_toast.starts_with("yard_shell."),
        "yard_shell.frame_timing.copied must not fall back to the raw key: {expected_toast:?}"
    );

    let snapshot = AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
            a11y::last_tree(window)
        })
        .expect("window is open");

    let toast_labels: Vec<_> = snapshot
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::Status)
        .filter_map(|(_, node)| node.label())
        .collect();
    assert_eq!(toast_labels, vec![expected_toast.as_ref()]);
}

#[test]
fn copy_frame_timing_catalog_keys_exist_in_english_and_vietnamese() {
    let en: serde_json::Value =
        serde_json::from_str(include_str!("../locales/en.json")).expect("valid en.json");
    let vi: serde_json::Value =
        serde_json::from_str(include_str!("../locales/vi.json")).expect("valid vi.json");

    assert_eq!(
        en.get("frame_timing.copy")
            .and_then(serde_json::Value::as_str),
        Some("Copy Frame Timing"),
        "crates/yard_shell/locales/en.json key frame_timing.copy"
    );
    for key in ["frame_timing.copy", "frame_timing.copied"] {
        let en_value = en
            .get(key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_else(|| panic!("crates/yard_shell/locales/en.json missing key {key}"));
        assert!(
            !en_value.trim().is_empty(),
            "crates/yard_shell/locales/en.json key {key} must be non-empty"
        );
        let vi_value = vi
            .get(key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_else(|| panic!("crates/yard_shell/locales/vi.json missing key {key}"));
        assert!(
            !vi_value.trim().is_empty(),
            "crates/yard_shell/locales/vi.json key {key} must be non-empty"
        );
        assert_ne!(
            vi_value, en_value,
            "crates/yard_shell/locales/vi.json key {key} must be translated"
        );
    }
}
