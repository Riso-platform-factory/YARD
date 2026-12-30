//! Dedicated logging test binary for `yard::CopySystemInfo` (C3 batch 5, YARD #173 item 5).
//!
//! Runs 20 iterations under `yard_test::capture_logs_on_all_threads` so background
//! executor diagnostics are captured alongside the `copy-system-info` span.

use gpui::TestAppContext;
use yard_shell as shell;
use yard_test::capture_logs_on_all_threads;

yard_test::install_before_main!();

const PRODUCT_NAME: &str = "Canary System Info 9c41";
const PRODUCT_VERSION: &str = "4.2.1";
const PRODUCT_ID: &str = "test.yard.system-info-logging";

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

fn assert_clean_text(kind: &str, text: &str, product_line: &str) {
    assert!(
        !text.contains(product_line) && !text.contains(PRODUCT_NAME),
        "{kind} leaked copied product text: {text:?}"
    );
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
fn copy_system_info_logs_one_info_group_without_copied_text_or_paths(cx: &mut TestAppContext) {
    cx.update(|cx| {
        yard_ui::init(cx);
        shell::init(cx);
        shell::set_product(
            cx,
            yard_product::Product {
                name: PRODUCT_NAME,
                version: PRODUCT_VERSION,
                identifier: PRODUCT_ID,
            },
        );
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
    });

    let product_line = format!("{PRODUCT_NAME} {PRODUCT_VERSION}");
    capture_logs_on_all_threads(|trace| {
        cx.update(|cx| cx.dispatch_action(&shell::CopySystemInfo));
        cx.run_until_parked();

        let copied = cx
            .update(|cx| cx.read_from_clipboard())
            .and_then(|item| item.text())
            .expect("CopySystemInfo must write text to the clipboard");
        assert_eq!(copied.lines().next(), Some(product_line.as_str()));

        let groups: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|group| group.name == "copy-system-info")
            .collect();
        assert_eq!(
            groups.len(),
            1,
            "expected exactly one copy-system-info group, got: {groups:#?}"
        );
        let group = &groups[0];
        assert_eq!(
            group.level,
            tracing::Level::INFO,
            "copy-system-info group must be at INFO"
        );
        assert_eq!(
            group.fields.get("gpu").map(String::as_str),
            Some("false"),
            "copy-system-info group must record gpu=false without window GPU specs"
        );

        trace.assert_no_errors();

        for recorded in trace.groups() {
            assert_clean_text("group name", &recorded.name, &product_line);
            for (field, value) in recorded.fields {
                assert_clean_text(&format!("group field {field}"), &value, &product_line);
            }
        }
        for line in trace.lines() {
            assert_clean_text("trace line", &line.message, &product_line);
            for (field, value) in line.fields {
                assert_clean_text(&format!("trace field {field}"), &value, &product_line);
            }
        }
        for record in trace.records() {
            assert_clean_text("diagnostic record", &record.message, &product_line);
        }
    });
}
