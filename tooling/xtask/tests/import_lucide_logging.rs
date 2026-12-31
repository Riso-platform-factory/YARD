#![cfg(feature = "dev")]
//! `import_lucide` runs inside the lifecycle group `import-lucide`: on success
//! it records structured counts (`converted`, `deprecated`, `aliases`,
//! `zed_duplicates`, `zed_collisions`) with no `WARN` or `ERROR`, on a refusal
//! it logs `INFO` inside the group with no `ERROR`, and it never logs SVG or
//! JSON file contents.
//!
//! This test captures `tracing` output and starts `yard_log`, which installs a
//! process-wide `log` logger, so it is alone in its own integration test file.

#[allow(dead_code)]
mod support;

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, Once};

use support::tempdir;
use tracing::Level;
use xtask::{ImportLucideError, import_lucide};

/// A group that opened, or a line logged inside one.
#[derive(Debug)]
enum Record {
    Group {
        id: tracing::span::Id,
        name: &'static str,
        fields: Vec<(String, String)>,
    },
    Line {
        group: Option<tracing::span::Id>,
        level: Level,
        message: String,
        fields: Vec<(String, String)>,
    },
}

/// A line's level, message, and fields, borrowed from a [`Record::Line`].
type LineView<'a> = (&'a Level, &'a str, &'a [(String, String)]);

/// The fields of a span or an event as `name=value` pairs.
#[derive(Default)]
struct Fields(Vec<(String, String)>);

impl tracing::field::Visit for Fields {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.0.push((field.name().into(), value.into()));
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        let debug = format!("{value:?}");
        let value = debug
            .strip_prefix('"')
            .and_then(|inner| inner.strip_suffix('"'))
            .unwrap_or(debug.as_str());
        self.0.push((field.name().into(), value.into()));
    }
}

#[derive(Clone, Default)]
struct Trace {
    records: Arc<Mutex<Vec<Record>>>,
    open: Arc<Mutex<Vec<tracing::span::Id>>>,
    /// Every field and message recorded across all spans and events, checked to
    /// ensure SVG and JSON file contents never leak into the trace.
    text: Arc<Mutex<String>>,
}

impl tracing::Subscriber for Trace {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let mut fields = Fields::default();
        attributes.record(&mut fields);
        for (key, value) in &fields.0 {
            self.text
                .lock()
                .unwrap()
                .push_str(&format!("{key}={value}\n"));
        }
        let mut records = self.records.lock().unwrap();
        let id = tracing::span::Id::from_u64(records.len() as u64 + 1);
        records.push(Record::Group {
            id: id.clone(),
            name: attributes.metadata().name(),
            fields: fields.0,
        });
        id
    }

    fn record(&self, id: &tracing::span::Id, values: &tracing::span::Record<'_>) {
        let mut fields = Fields::default();
        values.record(&mut fields);
        for (key, value) in &fields.0 {
            self.text
                .lock()
                .unwrap()
                .push_str(&format!("{key}={value}\n"));
        }
        let mut records = self.records.lock().unwrap();
        for record in records.iter_mut() {
            if let Record::Group {
                id: group_id,
                fields: group_fields,
                ..
            } = record
                && group_id == id
            {
                group_fields.extend(fields.0);
                break;
            }
        }
    }

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        for (key, value) in &fields.0 {
            self.text
                .lock()
                .unwrap()
                .push_str(&format!("{key}={value}\n"));
        }
        let message = fields
            .0
            .iter()
            .find(|(name, _)| name.as_str() == "message")
            .map(|(_, value)| value.clone())
            .unwrap_or_default();
        let group = self.open.lock().unwrap().last().cloned();
        self.records.lock().unwrap().push(Record::Line {
            group,
            level: *event.metadata().level(),
            message,
            fields: fields.0,
        });
    }

    fn enter(&self, id: &tracing::span::Id) {
        self.open.lock().unwrap().push(id.clone());
    }

    fn exit(&self, id: &tracing::span::Id) {
        assert_eq!(self.open.lock().unwrap().pop().as_ref(), Some(id));
    }
}

static LOG_LOCK: Mutex<()> = Mutex::new(());
static LOG_START: Once = Once::new();

fn start_logs() {
    // SAFETY: called once under `LOG_LOCK` before any test in this binary
    // touches environment variables or spawns background work.
    unsafe { std::env::set_var("XTASK_TEST_LIFECYCLE", "off") };
    // Keep libtest's panic reporting. The application hook aborts on assertion failures.
    let test_hook = std::panic::take_hook();
    yard_log::start(yard_product::Product::new(
        "xtask-test",
        "0.1.0",
        "dev.yard.xtask-test",
    ));
    std::panic::set_hook(test_hook);
}

fn lock_logs() -> MutexGuard<'static, ()> {
    let guard = LOG_LOCK.lock().unwrap_or_else(|poison| poison.into_inner());
    LOG_START.call_once(start_logs);
    guard
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn write_zip(dest: &Path, entries: &[(&str, &[u8])]) {
    const DOS_TIME: u16 = 0x0000;
    const DOS_DATE: u16 = (1 << 5) | 1;
    const UTF8_FLAG: u16 = 0x0800;
    const VERSION_NEEDED: u16 = 20;
    const VERSION_MADE_BY_UNIX: u16 = (3 << 8) | 20;

    let mut out = Vec::new();
    let mut central = Vec::new();

    for &(name, data) in entries {
        let local_offset = u32::try_from(out.len()).unwrap();
        let name_bytes = name.as_bytes();
        let name_len = u16::try_from(name_bytes.len()).unwrap();
        let data_len = u32::try_from(data.len()).unwrap();
        let sum = crc32(data);

        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&VERSION_NEEDED.to_le_bytes());
        out.extend_from_slice(&UTF8_FLAG.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&DOS_TIME.to_le_bytes());
        out.extend_from_slice(&DOS_DATE.to_le_bytes());
        out.extend_from_slice(&sum.to_le_bytes());
        out.extend_from_slice(&data_len.to_le_bytes());
        out.extend_from_slice(&data_len.to_le_bytes());
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);

        let external_attrs = if name.ends_with('/') {
            (0o040755u32 << 16) | 0x10
        } else {
            0o100644u32 << 16
        };

        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&VERSION_MADE_BY_UNIX.to_le_bytes());
        central.extend_from_slice(&VERSION_NEEDED.to_le_bytes());
        central.extend_from_slice(&UTF8_FLAG.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&DOS_TIME.to_le_bytes());
        central.extend_from_slice(&DOS_DATE.to_le_bytes());
        central.extend_from_slice(&sum.to_le_bytes());
        central.extend_from_slice(&data_len.to_le_bytes());
        central.extend_from_slice(&data_len.to_le_bytes());
        central.extend_from_slice(&name_len.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&external_attrs.to_le_bytes());
        central.extend_from_slice(&local_offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
    }

    let cd_offset = u32::try_from(out.len()).unwrap();
    let cd_size = u32::try_from(central.len()).unwrap();
    let count = u16::try_from(entries.len()).unwrap();
    out.extend_from_slice(&central);

    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());

    fs::write(dest, out).unwrap();
}

const SVG_PATH_SENTINEL: &str = "M7.319 4.826L13.571 19.204";
const REFUSED_PATH_SENTINEL: &str = "M6.142 9.873L18.415 3.229";
const EXTERNAL_URL_SENTINEL: &str = "https://evil.example/secret-token-9912.svg#icon";
const JSON_TAG_SENTINEL: &str = "sentinel-json-tag-8472";

fn sentinel_svg(path_d: &str) -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"{path_d}\" /></svg>\n"
    )
}

#[test]
fn import_lucide_logs_group_with_counts_and_never_logs_file_contents() {
    let _guard = lock_logs();

    let temp = tempdir();
    let ok_zip = temp.path().join("ok.zip");
    let ok_out = temp.path().join("ok-out");
    let svg = sentinel_svg(SVG_PATH_SENTINEL);
    let json = format!(
        "{{\"contributors\":[\"colebemis\"],\"tags\":[\"{JSON_TAG_SENTINEL}\"],\"categories\":[\"design\"]}}\n"
    );
    let aliased_json = format!(
        "{{\"contributors\":[\"lucide\"],\"tags\":[\"{JSON_TAG_SENTINEL}\"],\"categories\":[\"arrows\"],\"aliases\":[{{\"name\":\"arrow-down-01\",\"deprecated\":true}}]}}\n"
    );
    let deprecated_json = format!(
        "{{\"contributors\":[\"lucide\"],\"tags\":[\"{JSON_TAG_SENTINEL}\"],\"categories\":[\"finance\"],\"deprecated\":true,\"deprecationReason\":\"icon.use-case\"}}\n"
    );

    write_zip(
        &ok_zip,
        &[
            ("lucide-1.89.0/icons/calendar.svg", svg.as_bytes()),
            ("lucide-1.89.0/icons/calendar.json", json.as_bytes()),
            ("lucide-1.89.0/icons/bell.svg", svg.as_bytes()),
            ("lucide-1.89.0/icons/bell.json", json.as_bytes()),
            ("lucide-1.89.0/icons/arrow-down-0-1.svg", svg.as_bytes()),
            (
                "lucide-1.89.0/icons/arrow-down-0-1.json",
                aliased_json.as_bytes(),
            ),
            ("lucide-1.89.0/icons/arrow-down-01.svg", svg.as_bytes()),
            ("lucide-1.89.0/icons/swiss-franc.svg", svg.as_bytes()),
            (
                "lucide-1.89.0/icons/swiss-franc.json",
                deprecated_json.as_bytes(),
            ),
            ("lucide-1.89.0/icons/x.svg", svg.as_bytes()),
            ("lucide-1.89.0/icons/x.json", json.as_bytes()),
            ("lucide-1.89.0/icons/minus.svg", svg.as_bytes()),
            ("lucide-1.89.0/icons/minus.json", json.as_bytes()),
            ("lucide-1.89.0/icons/check.svg", svg.as_bytes()),
            ("lucide-1.89.0/icons/check.json", json.as_bytes()),
            ("lucide-1.89.0/icons/delete.svg", svg.as_bytes()),
            ("lucide-1.89.0/icons/delete.json", json.as_bytes()),
        ],
    );

    let bad_zip = temp.path().join("bad-external.zip");
    let bad_out = temp.path().join("bad-out");
    let bad_svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"{REFUSED_PATH_SENTINEL}\" /><use href=\"{EXTERNAL_URL_SENTINEL}\" /></svg>\n"
    );
    write_zip(
        &bad_zip,
        &[
            ("lucide-1.89.0/icons/bad-icon.svg", bad_svg.as_bytes()),
            ("lucide-1.89.0/icons/bad-icon.json", json.as_bytes()),
        ],
    );

    let trace = Trace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        import_lucide(&ok_zip, &ok_out).expect("valid fixture archive imports");
        import_lucide(&bad_zip, &bad_out).expect_err("external href SVG is refused");
    });

    let records = trace.records.lock().unwrap();
    let groups: Vec<(tracing::span::Id, Vec<(String, String)>)> = records
        .iter()
        .filter_map(|record| match record {
            Record::Group { id, name, fields } if *name == "import-lucide" => {
                Some((id.clone(), fields.clone()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        groups.len(),
        2,
        "expected one `import-lucide` group per invocation: {records:?}"
    );

    // Collect structured fields recorded on the success group and its DEBUG events.
    let mut ok_counts = BTreeMap::new();
    for (k, v) in &groups[0].1 {
        ok_counts.insert(k.clone(), v.clone());
    }
    let ok_lines: Vec<LineView<'_>> = records
        .iter()
        .filter_map(|record| match record {
            Record::Line {
                group,
                level,
                message,
                fields,
            } if group.as_ref() == Some(&groups[0].0) => {
                Some((level, message.as_str(), fields.as_slice()))
            }
            _ => None,
        })
        .collect();
    for &(level, _, fields) in &ok_lines {
        assert_eq!(
            *level,
            Level::DEBUG,
            "successful import-lucide run must log only DEBUG steps inside its group: {ok_lines:?}"
        );
        for (k, v) in fields {
            ok_counts.insert(k.clone(), v.clone());
        }
    }

    for (key, expected) in [
        ("converted", "3"),
        ("deprecated", "1"),
        ("aliases", "1"),
        ("zed_duplicates", "2"),
        ("zed_collisions", "2"),
    ] {
        assert_eq!(
            ok_counts.get(key).map(String::as_str),
            Some(expected),
            "expected structured count `{key}={expected}` in `import-lucide` group, got: {ok_counts:?}"
        );
    }

    // Refused run logs INFO inside the group and never logs ERROR.
    let bad_lines: Vec<(&Level, &str)> = records
        .iter()
        .filter_map(|record| match record {
            Record::Line {
                group,
                level,
                message,
                ..
            } if group.as_ref() == Some(&groups[1].0) => Some((level, message.as_str())),
            _ => None,
        })
        .collect();
    assert!(
        bad_lines.iter().any(|(level, _)| **level == Level::INFO),
        "refused import must log an INFO refusal inside `import-lucide`: {bad_lines:?}"
    );
    assert!(
        !records.iter().any(|record| matches!(
            record,
            Record::Line {
                level: Level::ERROR,
                ..
            }
        )),
        "neither success nor input refusal may log an ERROR: {records:?}"
    );

    let text = trace.text.lock().unwrap();
    for forbidden in [
        SVG_PATH_SENTINEL,
        REFUSED_PATH_SENTINEL,
        EXTERNAL_URL_SENTINEL,
        JSON_TAG_SENTINEL,
        "stroke-linecap",
        "currentColor",
        "<svg",
        "<path",
    ] {
        assert!(
            !text.contains(forbidden),
            "importer trace leaked file content `{forbidden}`:\n{text}"
        );
    }
}

#[test]
fn import_lucide_logs_io_error_with_failing_input_and_without_file_contents() {
    let _guard = lock_logs();

    let temp = tempdir();
    let missing_archive = temp.path().join("missing-lucide-1.89.0.zip");
    let missing_out = temp.path().join("missing-out");

    let valid_zip = temp.path().join("publish-fail.zip");
    let publish_out = temp.path().join("publish-fail-out");
    let blocker = publish_out.join("calendar.svg");
    fs::create_dir_all(&blocker).unwrap();

    let svg = sentinel_svg(SVG_PATH_SENTINEL);
    let json = format!(
        "{{\"contributors\":[\"colebemis\"],\"tags\":[\"{JSON_TAG_SENTINEL}\"],\"categories\":[\"design\"]}}\n"
    );
    write_zip(
        &valid_zip,
        &[
            ("lucide-1.89.0/icons/calendar.svg", svg.as_bytes()),
            ("lucide-1.89.0/icons/calendar.json", json.as_bytes()),
        ],
    );

    let trace = Trace::default();
    let (missing_err, publish_err) = tracing::subscriber::with_default(trace.clone(), || {
        let missing_err = import_lucide(&missing_archive, &missing_out)
            .expect_err("missing archive fails with Io error");
        let publish_err = import_lucide(&valid_zip, &publish_out)
            .expect_err("publishing over a directory fails with Io error");
        (missing_err, publish_err)
    });

    assert!(
        matches!(missing_err, ImportLucideError::Io(_)),
        "expected ImportLucideError::Io for missing archive, got: {missing_err:?}"
    );
    assert!(
        matches!(publish_err, ImportLucideError::Io(_)),
        "expected ImportLucideError::Io for publish failure, got: {publish_err:?}"
    );
    assert!(!missing_out.exists());

    let records = trace.records.lock().unwrap();
    let groups: Vec<tracing::span::Id> = records
        .iter()
        .filter_map(|record| match record {
            Record::Group { id, name, .. } if *name == "import-lucide" => Some(id.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        groups.len(),
        2,
        "expected one `import-lucide` group per IO failure: {records:?}"
    );

    let lines_in = |group_id: &tracing::span::Id| -> Vec<(Level, &str)> {
        records
            .iter()
            .filter_map(|record| match record {
                Record::Line {
                    group,
                    level,
                    message,
                    ..
                } if group.as_ref() == Some(group_id) => Some((*level, message.as_str())),
                _ => None,
            })
            .collect()
    };

    let missing_lines = lines_in(&groups[0]);
    let missing_path = missing_archive.display().to_string();
    let missing_reason = missing_err.to_string();
    assert!(
        missing_lines.iter().any(|&(level, message)| {
            level == Level::ERROR
                && message.contains(&missing_path)
                && message.contains(&missing_reason)
        }),
        "missing archive IO error diagnostic line must name failing input `{missing_path}` and reason `{missing_reason}`: {missing_lines:?}"
    );
    assert!(
        !missing_lines.iter().any(|&(level, _)| level == Level::INFO),
        "IO error must not be logged as an INFO refusal: {missing_lines:?}"
    );

    let publish_lines = lines_in(&groups[1]);
    // The importer resolves the destination first, including Windows short names and prefixes.
    let blocker_path = blocker.canonicalize().unwrap().display().to_string();
    let publish_reason = publish_err.to_string();
    assert!(
        publish_lines.iter().any(|&(level, message)| {
            level == Level::ERROR
                && message.contains(&blocker_path)
                && message.contains(&publish_reason)
        }),
        "publish IO error diagnostic line must name failing path `{blocker_path}` and reason `{publish_reason}`: {publish_lines:?}"
    );

    let text = trace.text.lock().unwrap();
    for forbidden in [
        SVG_PATH_SENTINEL,
        JSON_TAG_SENTINEL,
        "stroke-linecap",
        "currentColor",
        "<svg",
        "<path",
    ] {
        assert!(
            !text.contains(forbidden),
            "IO error diagnostic trace leaked file content `{forbidden}`:\n{text}"
        );
    }
}

#[test]
fn import_lucide_logs_unpinned_repository_refusal_as_info_without_error() {
    let _guard = lock_logs();

    let temp = tempdir();
    let partial_zip = temp.path().join("lucide-icons-1.89.0.zip");
    let svg = sentinel_svg(SVG_PATH_SENTINEL);
    let json = format!(
        "{{\"contributors\":[\"colebemis\"],\"tags\":[\"{JSON_TAG_SENTINEL}\"],\"categories\":[\"design\"]}}\n"
    );
    write_zip(
        &partial_zip,
        &[
            ("icons/calendar.svg", svg.as_bytes()),
            ("icons/calendar.json", json.as_bytes()),
        ],
    );

    let repo_lucide = xtask::repository().join("crates/yard_ui/assets/lucide");
    let trace = Trace::default();
    let err = tracing::subscriber::with_default(trace.clone(), || {
        import_lucide(&partial_zip, &repo_lucide)
            .expect_err("unpinned archive must be refused for repository destination")
    });
    assert!(
        matches!(err, ImportLucideError::UnpinnedArchive),
        "expected ImportLucideError::UnpinnedArchive, got: {err:?}"
    );

    let records = trace.records.lock().unwrap();
    let groups: Vec<tracing::span::Id> = records
        .iter()
        .filter_map(|record| match record {
            Record::Group { id, name, .. } if *name == "import-lucide" => Some(id.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        groups.len(),
        1,
        "expected one `import-lucide` group for unpinned refusal: {records:?}"
    );
    let lines: Vec<(Level, &str)> = records
        .iter()
        .filter_map(|record| match record {
            Record::Line {
                group,
                level,
                message,
                ..
            } if group.as_ref() == Some(&groups[0]) => Some((*level, message.as_str())),
            _ => None,
        })
        .collect();
    assert!(
        lines.iter().any(|&(level, _)| level == Level::INFO),
        "unpinned refusal must log INFO inside `import-lucide`: {lines:?}"
    );
    assert!(
        !records.iter().any(|record| matches!(
            record,
            Record::Line {
                level: Level::ERROR,
                ..
            }
        )),
        "unpinned refusal must not log ERROR: {records:?}"
    );

    let text = trace.text.lock().unwrap();
    for forbidden in [SVG_PATH_SENTINEL, JSON_TAG_SENTINEL, "<svg", "<path"] {
        assert!(
            !text.contains(forbidden),
            "unpinned refusal trace leaked file content `{forbidden}`:\n{text}"
        );
    }
}
