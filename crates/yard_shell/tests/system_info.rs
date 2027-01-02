//! Tests for `yard::CopySystemInfo` (C3 batch 5, YARD #173 item 5).
//!
//! Required production seam:
//! `yard_shell::set_product(cx: &mut gpui::App, product: yard_product::Product)`
//! records the application's product identity (`name`, `version`, `identifier`)
//! so `yard::CopySystemInfo` formats `<product name> <product version>` without
//! hardcoding it (just as `set_print_product_name` supplies the name for printing).
//!
//! Note on unreadable OS version (`unknown`):
//! On a live host `NSProcessInfo` (macOS), `/etc/os-release` (Linux), and
//! `RtlGetVersion` (Windows) normally succeed. This integration test checks
//! that the `OS: ` line stays well-formed with either a non-empty version or
//! `unknown`, but cannot force an OS version read failure without platform code
//! or a test-only seam.

#[allow(dead_code)]
#[path = "../../yard_ui/tests/support/a11y.rs"]
mod a11y;

use gpui::{
    AnyWindowHandle, ClipboardItem, Role, TestAppContext, VisualTestContext, WindowHandle,
    WindowOptions,
};
use yard_shell as shell;

const PRODUCT_NAME: &str = "Fixture Info App";
const PRODUCT_VERSION: &str = "9.8.7";
const PRODUCT_ID: &str = "test.yard.system-info";
const COPIED_EN: &str = "System information copied";

fn fixture_product() -> yard_product::Product {
    yard_product::Product {
        name: PRODUCT_NAME,
        version: PRODUCT_VERSION,
        identifier: PRODUCT_ID,
    }
}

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
        // Catch absolute paths (`/Users/...`, `(/tmp/...)`, `path=/var/...`)
        // without flagging slashes inside names like `GNU/Linux`.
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

fn personal_values() -> Vec<(&'static str, String)> {
    let mut values = Vec::new();
    for key in [
        "HOME",
        "USERPROFILE",
        "USER",
        "USERNAME",
        "HOSTNAME",
        "HOST",
        "COMPUTERNAME",
    ] {
        if let Ok(value) = std::env::var(key)
            && !value.is_empty()
        {
            values.push((key, value));
        }
    }
    #[cfg(unix)]
    {
        let mut buf = [0u8; 256];
        // SAFETY: `buf` is valid writable memory of length `buf.len()`.
        let result = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) };
        if result == 0 {
            let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
            if let Ok(name) = std::str::from_utf8(&buf[..end])
                && !name.is_empty()
            {
                values.push(("hostname", name.to_owned()));
                if let Some(short) = name.strip_suffix(".local")
                    && short.len() >= 3
                {
                    values.push(("hostname", short.to_owned()));
                }
            }
        }
    }
    values
}

#[cfg(target_os = "macos")]
fn has_macos_numeric_build_suffix(line: &str) -> bool {
    let mut rest = line;
    while let Some(start) = rest.find("(Build ") {
        let after = &rest[start + "(Build ".len()..];
        if let Some(end) = after.find(')')
            && after.as_bytes()[..end]
                .last()
                .is_some_and(u8::is_ascii_digit)
        {
            return true;
        }
        rest = after;
    }
    false
}

fn assert_system_info_text(text: &str) {
    let lines: Vec<&str> = text.lines().collect();
    assert!(
        lines.len() >= 3,
        "system info must have product, OS, and architecture lines, got: {text:?}"
    );
    assert_eq!(
        lines[0],
        format!("{PRODUCT_NAME} {PRODUCT_VERSION}"),
        "first line must be `<product name> <product version>`"
    );

    let os_lines: Vec<&&str> = lines
        .iter()
        .filter(|line| line.starts_with("OS: "))
        .collect();
    assert_eq!(os_lines.len(), 1, "expected exactly one OS line: {text:?}");
    let os_line = *os_lines[0];

    #[cfg(target_os = "macos")]
    {
        let version = os_line
            .strip_prefix("OS: macOS ")
            .unwrap_or_else(|| panic!("macOS OS line must start with `OS: macOS `: {os_line:?}"));
        assert!(
            !version.trim().is_empty(),
            "macOS OS version must be non-empty or `unknown`: {os_line:?}"
        );
        assert!(
            !has_macos_numeric_build_suffix(os_line),
            "macOS OS line must drop numeric `(Build ...)` suffix: {os_line:?}"
        );
    }
    #[cfg(target_os = "linux")]
    {
        let rest = os_line
            .strip_prefix("OS: Linux ")
            .unwrap_or_else(|| panic!("Linux OS line must start with `OS: Linux `: {os_line:?}"));
        assert!(
            !rest.trim().is_empty(),
            "Linux OS line must include version or `unknown`: {os_line:?}"
        );
    }
    #[cfg(target_os = "windows")]
    {
        let version = os_line.strip_prefix("OS: Windows ").unwrap_or_else(|| {
            panic!("Windows OS line must start with `OS: Windows `: {os_line:?}")
        });
        assert!(
            version == "unknown" || version.split('.').count() == 3,
            "Windows OS version must be `<major>.<minor>.<build>` or `unknown`: {os_line:?}"
        );
    }

    let expected_arch = format!("Architecture: {}", std::env::consts::ARCH);
    let arch_lines: Vec<&&str> = lines
        .iter()
        .filter(|line| line.starts_with("Architecture: "))
        .collect();
    assert_eq!(
        arch_lines,
        vec![&expected_arch.as_str()],
        "expected Architecture line {expected_arch:?} in: {text:?}"
    );

    assert!(
        !lines.iter().any(|line| line.starts_with("GPU:")),
        "no GPU line when window is absent or gpu_specs() is None: {text:?}"
    );
    assert!(
        !lines.iter().any(|line| line.starts_with("Memory:")),
        "system info must not include memory size: {text:?}"
    );
    assert!(
        !has_path(text),
        "system info must not contain a `/` or `\\` path: {text:?}"
    );
    for (key, value) in personal_values() {
        assert!(
            !text.contains(&value),
            "system info must not contain personal value {key}: {text:?}"
        );
    }
}

fn read_clipboard_text(cx: &mut TestAppContext) -> String {
    cx.update(|cx| cx.read_from_clipboard())
        .and_then(|item| item.text())
        .expect("CopySystemInfo must write plain text to the clipboard")
}

#[gpui::test]
fn copy_system_info_without_window_copies_facts_without_personal_data(cx: &mut TestAppContext) {
    cx.update(|cx| {
        yard_ui::init(cx);
        shell::init(cx);
        shell::set_product(cx, fixture_product());
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
        cx.write_to_clipboard(ClipboardItem::new_string("sentinel".to_owned()));
        cx.dispatch_action(&shell::CopySystemInfo);
    });
    cx.run_until_parked();

    assert!(
        cx.read(|cx| cx.windows().is_empty()),
        "CopySystemInfo without a window must not open a window or show a toast"
    );
    let copied = read_clipboard_text(cx);
    assert_system_info_text(&copied);
}

#[gpui::test]
fn copy_system_info_with_window_copies_facts_and_shows_copied_toast(cx: &mut TestAppContext) {
    cx.update(|cx| {
        yard_ui::init(cx);
        shell::init(cx);
        shell::set_product(cx, fixture_product());
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
        cx.write_to_clipboard(ClipboardItem::new_string("sentinel".to_owned()));
    });
    let window = open_shell(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_accessibility_activation();

    visual.dispatch_action(shell::CopySystemInfo);
    cx.run_until_parked();

    let copied = read_clipboard_text(cx);
    assert_system_info_text(&copied);

    let snapshot = AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            assert!(
                shell::has_toast(window, cx),
                "CopySystemInfo with a window must show a confirmation toast"
            );
            assert_eq!(
                shell::toast_waiting_count(window, cx),
                0,
                "CopySystemInfo must show exactly one toast"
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
    assert_eq!(
        toast_labels,
        vec![COPIED_EN],
        "expected one info toast announcing {COPIED_EN:?}"
    );
}

#[gpui::test]
fn copy_system_info_keeps_english_text_and_translates_toast_in_vietnamese(cx: &mut TestAppContext) {
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_i18n::init(cx);
        yard_ui::init(cx);
        shell::init(cx);
        shell::set_product(cx, fixture_product());
        yard_i18n::set_system_locale_for_tests(cx, Some("vi"));
    });
    let window = open_shell(cx);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_accessibility_activation();

    visual.dispatch_action(shell::CopySystemInfo);
    cx.run_until_parked();

    let copied = read_clipboard_text(cx);
    assert_system_info_text(&copied);

    let expected_toast = cx.read(|cx| yard_i18n::t(cx, "yard_shell.system_info.copied"));
    assert_ne!(
        expected_toast.as_ref(),
        COPIED_EN,
        "yard_shell.system_info.copied must translate into Vietnamese"
    );
    assert!(
        !expected_toast.starts_with("yard_shell."),
        "yard_shell.system_info.copied must not fall back to the raw key: {expected_toast:?}"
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
fn copy_system_info_catalog_keys_exist_in_english_and_vietnamese() {
    let en: serde_json::Value =
        serde_json::from_str(include_str!("../locales/en.json")).expect("valid en.json");
    let vi: serde_json::Value =
        serde_json::from_str(include_str!("../locales/vi.json")).expect("valid vi.json");

    for (key, expected_en) in [
        ("system_info.copy", "Copy System Information"),
        ("system_info.copied", COPIED_EN),
    ] {
        assert_eq!(
            en.get(key).and_then(serde_json::Value::as_str),
            Some(expected_en),
            "crates/yard_shell/locales/en.json key {key}"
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
            vi_value, expected_en,
            "crates/yard_shell/locales/vi.json key {key} must be translated"
        );
    }
}
