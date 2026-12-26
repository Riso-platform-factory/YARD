mod clipboard_support;

use clipboard_support::{TestClipboard, grayscale_png, local_path};
use gpui::{ClipboardItem, Image, ImageFormat, TestAppContext};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use tracing::{Event, Level, Metadata, Subscriber, field, span};
use yard_shell::{ClipboardKind, ClipboardRefusal, ClipboardValue, Extension};

const TEXT: &str = "private-clipboard-text-9c531";
const FILE_NAME: &str = "private-clipboard-path-66f20.png";
const IMAGE_BYTES: &[u8] = b"private-clipboard-image-728b1";
static DIAGNOSTICS: Mutex<Vec<(log::Level, String)>> = Mutex::new(Vec::new());

#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&Diagnostics).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

struct Diagnostics;

impl log::Log for Diagnostics {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        DIAGNOSTICS.lock().unwrap().push((
            record.level(),
            format!("{} {}", record.target(), record.args()),
        ));
    }

    fn flush(&self) {}
}

#[derive(Default, Debug)]
struct Fields(BTreeMap<String, String>);

impl field::Visit for Fields {
    fn record_str(&mut self, field: &field::Field, value: &str) {
        self.0.insert(field.name().into(), value.into());
    }

    fn record_debug(&mut self, field: &field::Field, value: &dyn std::fmt::Debug) {
        self.record_str(field, &format!("{value:?}"));
    }
}

#[derive(Debug)]
struct Group {
    name: String,
    target: String,
    level: Level,
    fields: Fields,
}

#[derive(Debug)]
struct Line {
    group: Option<span::Id>,
    target: String,
    level: Level,
    fields: Fields,
}

#[derive(Default)]
struct Captured {
    groups: Vec<Group>,
    entered: Vec<span::Id>,
    lines: Vec<Line>,
}

#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Captured>>);

impl Subscriber for Trace {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attrs: &span::Attributes<'_>) -> span::Id {
        let mut fields = Fields::default();
        attrs.record(&mut fields);
        let mut trace = self.0.lock().unwrap();
        let metadata = attrs.metadata();
        trace.groups.push(Group {
            name: metadata.name().into(),
            target: metadata.target().into(),
            level: *metadata.level(),
            fields,
        });
        span::Id::from_u64(trace.groups.len() as u64)
    }

    // The lifecycle trace snapshots fields when a group opens.
    fn record(&self, _: &span::Id, _: &span::Record<'_>) {}

    fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        let mut trace = self.0.lock().unwrap();
        let group = event.parent().cloned().or_else(|| {
            if event.is_contextual() {
                trace.entered.last().cloned()
            } else {
                None
            }
        });
        trace.lines.push(Line {
            group,
            target: event.metadata().target().into(),
            level: *event.metadata().level(),
            fields,
        });
    }

    fn enter(&self, id: &span::Id) {
        self.0.lock().unwrap().entered.push(id.clone());
    }

    fn exit(&self, id: &span::Id) {
        assert_eq!(self.0.lock().unwrap().entered.pop().as_ref(), Some(id));
    }
}

fn assert_private_data_absent(record: &str, png: &[u8]) {
    let image_text = std::str::from_utf8(IMAGE_BYTES).unwrap();
    let image_numbers = format!("{IMAGE_BYTES:?}");
    let png_numbers = format!("{png:?}");
    for secret in [TEXT, FILE_NAME, image_text, &image_numbers, &png_numbers] {
        assert!(
            !record.contains(secret),
            "clipboard data leaked into a log record"
        );
    }
}

// The scoped trace subscriber and process-wide diagnostic logger have this test binary to themselves.
// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
#[gpui::test]
fn clipboard_logs_typed_results_and_fixed_refusals_without_payloads(cx: &mut TestAppContext) {
    // Discard pre-test startup diagnostics (e.g. TestAppContext's fake HTTP client notice)
    // so only records emitted during the test body are checked, matching the old install point.
    DIAGNOSTICS.lock().unwrap().clear();
    let trace = Trace::default();
    let png = grayscale_png(2, 3);
    tracing::subscriber::with_default(trace.clone(), || {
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
                ImageFormat::Png,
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
    });

    let captured = trace.0.lock().unwrap();
    let groups: Vec<_> = captured
        .groups
        .iter()
        .enumerate()
        .filter(|(_, group)| matches!(group.name.as_str(), "clipboard-read" | "clipboard-write"))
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
    for ((index, group), (operation, kind, result, reason)) in groups.into_iter().zip(expected) {
        assert_eq!(group.name, operation);
        assert_eq!(group.level, Level::INFO);
        assert_eq!(group.fields.0.get("kind").map(String::as_str), Some(kind));
        let group_id = span::Id::from_u64(index as u64 + 1);
        let mut lines = captured
            .lines
            .iter()
            .filter(|line| line.group.as_ref() == Some(&group_id));
        let final_line = lines
            .next_back()
            .unwrap_or_else(|| panic!("{operation} {kind} has no result event"));
        assert_eq!(final_line.level, Level::DEBUG, "{operation} {kind}");
        assert_eq!(
            final_line.fields.0.get("result").map(String::as_str),
            Some(result),
            "{operation} {kind}"
        );

        if let Some(reason) = reason {
            assert!(
                lines.clone().any(|line| {
                    line.level == Level::INFO
                        && line.fields.0.get("reason").map(String::as_str) == Some(reason)
                }),
                "missing info refusal event with reason {reason}"
            );
            assert!(lines.all(|line| !matches!(line.level, Level::WARN | Level::ERROR)));
        }
    }

    for group in &captured.groups {
        assert_private_data_absent(
            &format!("{} {} {:?}", group.target, group.name, group.fields),
            &png,
        );
    }
    for line in &captured.lines {
        assert_private_data_absent(&format!("{} {:?}", line.target, line.fields), &png);
    }
    for (level, record) in DIAGNOSTICS.lock().unwrap().iter() {
        assert_private_data_absent(record, &png);
        assert!(
            !matches!(level, log::Level::Warn | log::Level::Error),
            "unexpected diagnostic {level:?}: {record}"
        );
    }
}
