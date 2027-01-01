mod clipboard_support;

use clipboard_support::{TestClipboard, grayscale_png, local_path};
use gpui::{ClipboardItem, Image, ImageFormat, TestAppContext};
use tracing::Level;
use yard_shell::{ClipboardKind, ClipboardRefusal, ClipboardValue, Extension};

yard_log_capture::install_before_main!();

const TEXT: &str = "private-clipboard-text-9c531";
const FILE_NAME: &str = "private-clipboard-path-66f20.png";
const IMAGE_BYTES: &[u8] = b"private-clipboard-image-728b1";

#[gpui::test]
fn clipboard_logs_typed_results_and_fixed_refusals_without_payloads(cx: &mut TestAppContext) {
    let png = grayscale_png(2, 3);
    yard_log_capture::capture_logs(|trace| {
        cx.update(|cx| {
            let ext = Extension::new(cx, "clipboard-logging-test").unwrap();
            TestClipboard::install(cx, true, true);

            for (kind, value) in [
                (ClipboardKind::Text, ClipboardValue::Text(TEXT.into())),
                (
                    ClipboardKind::Files,
                    ClipboardValue::Files(vec![local_path(FILE_NAME)]),
                ),
                (
                    ClipboardKind::Image,
                    ClipboardValue::Image(png.clone().into()),
                ),
            ] {
                assert_eq!(ext.write_clipboard(cx, value), Ok(()));
                assert!(ext.read_clipboard(cx, kind).unwrap().is_some());
            }

            assert_eq!(ext.read_clipboard(cx, ClipboardKind::Text), Ok(None));
            let previous = cx.read_from_clipboard();
            let invalid = ClipboardValue::Image(IMAGE_BYTES.to_vec().into());
            assert_eq!(
                ext.write_clipboard(cx, invalid),
                Err(ClipboardRefusal::Invalid)
            );
            assert_eq!(cx.read_from_clipboard(), previous);
            cx.write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(
                ImageFormat::PNG,
                IMAGE_BYTES.to_vec(),
            )));
            assert_eq!(
                ext.read_clipboard(cx, ClipboardKind::Image),
                Err(ClipboardRefusal::Invalid)
            );

            TestClipboard::install(cx, true, false);
            assert_eq!(
                ext.write_clipboard(cx, ClipboardValue::Files(vec![local_path(FILE_NAME)])),
                Err(ClipboardRefusal::Unavailable)
            );
        });

        let all_groups = trace.groups();
        let all_lines = trace.lines();
        let groups: Vec<_> = all_groups
            .iter()
            .filter(|group| matches!(group.name.as_str(), "clipboard-read" | "clipboard-write"))
            .collect();
        let expected = [
            ("clipboard-write", "text", "ok", None),
            ("clipboard-read", "text", "ok", None),
            ("clipboard-write", "files", "ok", None),
            ("clipboard-read", "files", "ok", None),
            ("clipboard-write", "image", "ok", None),
            ("clipboard-read", "image", "ok", None),
            ("clipboard-read", "text", "empty", None),
            ("clipboard-write", "image", "refused", Some("invalid")),
            ("clipboard-read", "image", "refused", Some("invalid")),
            ("clipboard-write", "files", "refused", Some("unavailable")),
        ];
        assert_eq!(groups.len(), expected.len());
        for (group, (operation, kind, result, reason)) in groups.into_iter().zip(expected) {
            assert_eq!(group.name, operation);
            assert_eq!(group.level, Level::INFO);
            assert!(group.entered, "{operation} {kind} must be entered");
            assert_eq!(
                group.fields.get("kind").map(|v| v.trim_matches('"')),
                Some(kind)
            );
            let mut lines = all_lines.iter().filter(|line| line.group == Some(group.id));
            let final_line = lines
                .next_back()
                .unwrap_or_else(|| panic!("{operation} {kind} has no result event"));
            assert_eq!(final_line.level, Level::DEBUG, "{operation} {kind}");
            assert_eq!(
                final_line.fields.get("result").map(|v| v.trim_matches('"')),
                Some(result),
                "{operation} {kind}"
            );

            if let Some(reason) = reason {
                assert!(
                    lines.clone().any(|line| {
                        line.level == Level::INFO
                            && line.fields.get("reason").map(|v| v.trim_matches('"'))
                                == Some(reason)
                    }),
                    "missing info refusal event with reason {reason}"
                );
                assert!(lines.all(|line| !matches!(line.level, Level::WARN | Level::ERROR)));
            }
        }

        let image_text = std::str::from_utf8(IMAGE_BYTES).unwrap();
        let image_numbers = format!("{IMAGE_BYTES:?}");
        let png_numbers = format!("{png:?}");
        trace.assert_absent(
            &[TEXT, FILE_NAME, image_text, &image_numbers, &png_numbers],
            "clipboard data leaked into a log record",
        );
        for record in trace.records() {
            assert!(
                !matches!(record.level, log::Level::Warn | log::Level::Error),
                "unexpected diagnostic {:?}: {}",
                record.level,
                record.message
            );
        }
    });
}
