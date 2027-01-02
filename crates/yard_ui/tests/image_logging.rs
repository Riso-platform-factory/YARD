#[path = "support/image.rs"]
#[allow(dead_code)]
mod support;

use gpui::{IntoElement, ParentElement, div};
use std::{
    borrow::Cow,
    fs::{self, FileTimes, OpenOptions},
    io::Write,
    sync::Arc,
    time::SystemTime,
};
use support::{ENCODED_LIMIT, Fixture, PNG, bytes, png_header};
use tracing::Level;
yard_log_capture::install_before_main!();
use yard_ui::image::test_support::Paint;
use yard_ui::{Avatar, Image, ImageSource};

const FILE: &str = "private-image-file-feb09.png";
const ASSET: &str = "sample/private-image-asset-a813.png";
const ALT: &str = "private-image-alt-b356";
const PERSON: &str = "Private Person ec44";

type Span = yard_log_capture::TraceGroup;
#[derive(Debug)]
struct Captured {
    spans: Vec<Span>,
    events: Vec<yard_log_capture::TraceLine>,
    diagnostics: Vec<String>,
}

fn captured_since(trace: &yard_log_capture::Trace, since: u64) -> Captured {
    Captured {
        spans: trace
            .groups()
            .into_iter()
            .filter(|g| g.order > since)
            .collect(),
        events: trace
            .lines()
            .into_iter()
            .filter(|l| l.order > since)
            .map(|mut l| {
                l.fields.insert("message".into(), l.message.clone());
                l
            })
            .collect(),
        diagnostics: trace
            .records()
            .into_iter()
            .filter(|r| r.order > since)
            .map(|r| format!("{} {}", r.level, r.message))
            .collect(),
    }
}
fn mark(trace: &yard_log_capture::Trace) -> u64 {
    trace
        .groups()
        .iter()
        .map(|g| g.order)
        .chain(trace.lines().iter().map(|l| l.order))
        .chain(trace.records().iter().map(|r| r.order))
        .max()
        .unwrap_or(0)
}
fn in_group(captured: &Captured, mut id: Option<u64>, parent: u64) -> bool {
    while let Some(current) = id {
        if current == parent {
            return true;
        }
        id = captured
            .spans
            .iter()
            .find(|g| g.id == current)
            .and_then(|g| g.parent);
    }
    false
}
struct MissingAsset;

impl gpui::AssetSource for MissingAsset {
    fn load(&self, name: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        if name.starts_with("icons/") {
            return yard_ui::Assets.load(name);
        }
        assert_eq!(name, ASSET);
        Ok(None)
    }

    fn list(&self, _: &str) -> gpui::Result<Vec<gpui::SharedString>> {
        Ok(Vec::new())
    }
}

fn field<'a>(span: &'a Span, key: &str) -> &'a str {
    span.fields
        .get(key)
        .unwrap_or_else(|| panic!("missing {key} on {span:?}"))
}

// Like the lifecycle file layer, the capture only keeps fields from span creation.
fn result<'a>(captured: &'a Captured, load: &Span) -> &'a str {
    assert!(!load.fields.contains_key("result"));
    let lines: Vec<_> = captured
        .events
        .iter()
        .filter(|line| in_group(captured, line.group, load.id))
        .collect();
    let line = lines
        .last()
        .expect("image load must end with a result line");
    assert_eq!(line.level, Level::DEBUG);
    assert_eq!(
        lines
            .iter()
            .filter(|line| line.fields.contains_key("result"))
            .count(),
        1,
        "{load:?}: {lines:?}",
    );
    &line.fields["result"]
}

#[test]
fn local_images_trace_the_work_and_results_without_user_data() {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let since = std::cell::Cell::new(0);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        std::fs::write(&path, PNG).unwrap();
        let mut fixture = Fixture::with_assets(
            Box::new(move |_, _| {
                div()
                    .child(
                        Image::new(ImageSource::File(path.clone()))
                            .alt(ALT)
                            .id("file"),
                    )
                    .child(
                        Image::new(bytes(&png_header(100_000, 100_000)))
                            .decorative()
                            .id("oversized"),
                    )
                    .child(
                        Avatar::new(PERSON)
                            .id("avatar")
                            .image(ImageSource::Asset(ASSET.into())),
                    )
                    .into_any_element()
            }),
            Arc::new(MissingAsset),
        );
        fixture.settle();

        let captured = captured_since(trace, since.get());
        let mut results = Vec::new();
        for span in captured
            .spans
            .iter()
            .filter(|span| span.name == "image-load")
        {
            assert_eq!(span.level, Level::INFO);
            assert!(span.entered);
            let source = field(span, "source");
            let result = result(&captured, span);
            results.push((source, result));
            if result == "refused" {
                let events: Vec<_> = captured
                    .events
                    .iter()
                    .filter(|event| in_group(&captured, event.group, span.id))
                    .collect();
                assert!(
                    events
                        .iter()
                        .any(|event| event.level == Level::INFO && !event.fields.is_empty())
                );
                assert!(
                    events
                        .iter()
                        .all(|event| !matches!(event.level, Level::WARN | Level::ERROR))
                );
            }
            if result == "loaded" {
                assert!(
                    captured.spans.iter().any(|decode| {
                        decode.name == "image-decode"
                            && decode.level == Level::INFO
                            && decode.entered
                            && decode.parent == Some(span.id)
                            && field(decode, "width") == "4"
                            && field(decode, "height") == "2"
                    }),
                    "successful pixel decode must be nested under the load"
                );
            }
        }
        results.sort_unstable();
        assert_eq!(
            results,
            [
                ("asset", "failed"),
                ("bytes", "refused"),
                ("file", "loaded")
            ]
        );

        let output = format!(
            "{:?} {:?} {:?}",
            trace.groups(),
            trace.lines(),
            trace.records()
        );
        for secret in [FILE, ASSET, ALT, PERSON, dir.path().to_str().unwrap()] {
            assert!(
                !output.contains(secret),
                "private data leaked into image logs: {secret:?}"
            );
        }
    });
}

#[test]
fn oversized_file_is_refused_without_reading_past_the_encoded_budget() {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let since = std::cell::Cell::new(0);
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(PNG).unwrap();
        file.as_file().set_len((ENCODED_LIMIT * 2) as u64).unwrap();
        let path = file.path().to_owned();
        let mut fixture = Fixture::new(Box::new(move |_, _| {
            Image::new(ImageSource::File(path.clone()))
                .decorative()
                .id("oversized-file")
                .into_any_element()
        }));
        fixture.settle();

        let captured = captured_since(trace, since.get());
        let load = captured
            .spans
            .iter()
            .find(|span| span.name == "image-load")
            .unwrap();
        // The read observer reports actual bytes yielded by the file reader, including
        // zero for a metadata refusal. File length itself cannot prove the read stopped.
        let reads: Vec<usize> = captured
            .events
            .iter()
            .filter(|line| in_group(&captured, line.group, load.id))
            .filter_map(|line| line.fields.get("encoded_file_bytes_read"))
            .map(|value| value.parse().expect("numeric byte count"))
            .collect();
        assert_eq!(
            result(&captured, load),
            "refused",
            "observed reads: {reads:?}"
        );
        assert!(matches!(
            fixture.snapshot("oversized-file").paint,
            Paint::Fallback
        ));
        assert!(fixture.probe.decode_starts().is_empty());
        assert!(
            matches!(reads.as_slice(), [count] if *count <= ENCODED_LIMIT),
            "{reads:?}"
        );
    });
}

struct SvgAsset(Arc<str>);

impl gpui::AssetSource for SvgAsset {
    fn load(&self, name: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        if name.starts_with("icons/") {
            return yard_ui::Assets.load(name);
        }
        assert_eq!(name, "sample/references.svg");
        Ok(Some(Cow::Owned(self.0.as_bytes().to_vec())))
    }

    fn list(&self, _: &str) -> gpui::Result<Vec<gpui::SharedString>> {
        Ok(Vec::new())
    }
}

fn svg_reference_result(
    trace: &yard_log_capture::Trace,
    svg: Arc<str>,
    href: &str,
) -> (String, bool, bool) {
    let since = std::cell::Cell::new(0);
    let mut fixture = Fixture::with_assets(
        Box::new(|_, _| {
            Image::new(ImageSource::Asset("sample/references.svg".into()))
                .decorative()
                .id("svg")
                .into_any_element()
        }),
        Arc::new(SvgAsset(svg)),
    );
    fixture.settle();
    let captured = captured_since(trace, since.get());
    let load = captured
        .spans
        .iter()
        .find(|span| span.name == "image-load")
        .unwrap();
    let leaked = format!(
        "{:?} {:?} {:?}",
        trace.groups(),
        trace.lines(),
        trace.records()
    )
    .contains(href);
    let rejected_before_decode = matches!(fixture.snapshot("svg").paint, Paint::Fallback)
        && fixture.probe.decode_starts().is_empty();
    (
        result(&captured, load).to_owned(),
        rejected_before_decode,
        leaked,
    )
}

#[test]
fn bundled_svg_refuses_embedded_raster_without_logging_href() {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let svg = include_str!("fixtures/images/embedded-image.svg");
        assert_eq!(
            svg_reference_result(trace, Arc::from(svg), "data:image/png;base64,"),
            ("refused".into(), true, false)
        );
    });
}

#[test]
fn bundled_svg_refuses_external_raster_without_reading_or_logging_href() {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("private-raster-reference-be43.png");
        fs::write(&path, PNG).unwrap();
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        let reset_access_time = || {
            file.set_times(FileTimes::new().set_accessed(SystemTime::UNIX_EPOCH))
                .unwrap();
            file.metadata().unwrap().accessed().unwrap()
        };
        let old_access_time = reset_access_time();
        fs::read(&path).unwrap();
        // Some filesystems disable atime updates. Only use atime as a read detector
        // when the same file responds to a known read.
        let detects_reads = file.metadata().unwrap().accessed().unwrap() != old_access_time;
        let before_svg = reset_access_time();

        let external_svg = |href: &str| {
            let escaped = href
                .replace('&', "&amp;")
                .replace('"', "&quot;")
                .replace('<', "&lt;");
            Arc::from(format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="2"><image width="4" height="2" href="{escaped}"/></svg>"#
            ))
        };
        let existing = svg_reference_result(
            trace,
            external_svg(path.to_str().unwrap()),
            "private-raster-reference-be43.png",
        );
        let read_from_disk =
            detects_reads && file.metadata().unwrap().accessed().unwrap() != before_svg;
        let missing = dir.path().join("private-missing-reference-be43.png");
        let missing = svg_reference_result(
            trace,
            external_svg(missing.to_str().unwrap()),
            "private-missing-reference-be43.png",
        );
        assert_eq!(
            (existing, missing, read_from_disk),
            (
                ("refused".into(), true, false),
                ("refused".into(), true, false),
                false
            )
        );
    });
}

#[test]
fn blank_alt_warns_once_and_paints_without_an_image_node() {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        for alt in ["", "   "] {
            let since = std::cell::Cell::new(0);
            let mut fixture = Fixture::new(Box::new(|_, _| div().into_any_element()));
            fixture.settle();
            since.set(mark(trace));
            fixture.replace(Box::new(move |_, _| {
                Image::new(bytes(PNG))
                    .alt(alt)
                    .id("blank-alt")
                    .into_any_element()
            }));
            fixture.settle();
            let snapshot = fixture.snapshot("blank-alt");
            assert!(matches!(snapshot.paint, Paint::Raster { .. }));
            assert!(snapshot.accessibility.is_none());
            let captured = captured_since(trace, since.get());
            let warnings = captured
                .events
                .iter()
                .filter(|line| line.level == Level::WARN)
                .count()
                + captured
                    .diagnostics
                    .iter()
                    .filter(|line| line.starts_with("WARN "))
                    .count();
            assert_eq!(warnings, 1, "alt {alt:?}: {captured:?}");
        }
    });
}

#[path = "support/image_remote.rs"]
#[allow(dead_code)]
mod remote;

#[test]
fn decoder_and_invalid_response_failures_warn_without_private_data() {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let since = std::cell::Cell::new(0);
        let script = remote::Script::default();
        let mut remote = remote::Remote::new(None, &script, &remote::Clock::default());
        let mut fixture = Fixture::new(Box::new(|_, _| {
            Image::new(bytes(&PNG[..16]))
                .decorative()
                .id("truncated")
                .into_any_element()
        }));
        since.set(mark(trace));
        fixture.settle();
        assert!(matches!(
            fixture.snapshot("truncated").paint,
            Paint::Fallback
        ));
        script.respond(remote::response(200, "image/png", b"private-body"));
        script.respond(remote::response(200, "image/png", &PNG[..16]));
        remote::fallback(remote.show(remote::URL));
        remote::fallback(remote.show("https://origin.invalid/truncated"));
        let captured = captured_since(trace, since.get());
        let warnings = captured
            .diagnostics
            .iter()
            .filter(|line| line.starts_with("WARN "))
            .map(String::as_str)
            .collect::<Vec<_>>();
        assert_eq!(
            warnings,
            [
                "WARN image load failed: raster decode",
                "WARN remote image load failed: unrecognized image format",
                "WARN remote image load failed: raster decode",
            ]
        );
    });
}

#[test]
fn reported_transport_and_body_errors_are_not_warned_twice() {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        use futures::TryStreamExt as _;
        use yard_http::http_client::AsyncBody;
        let since = std::cell::Cell::new(0);
        let script = remote::Script::default();
        let cache = tempfile::tempdir().unwrap();
        let clock = remote::Clock::default();
        let mut remote = remote::Remote::new(Some(cache.path()), &script, &clock);
        since.set(mark(trace));
        script.respond(remote::cached_as("max-age=1"));
        remote::raster(remote.show(remote::URL));
        remote.advance(std::time::Duration::from_secs(2));
        script.offline();
        remote::fallback(remote.show("https://origin.invalid/offline"));
        script.offline();
        remote::raster(remote.show(remote::URL));
        let mut reply = remote::png();
        let broken =
            futures::stream::iter([Err::<Vec<u8>, _>(std::io::Error::other("private-error"))]);
        *reply.body_mut() = AsyncBody::from_reader(broken.into_async_read());
        script.respond(reply);
        remote::fallback(remote.show("https://origin.invalid/body"));
        let captured = captured_since(trace, since.get());
        let warnings = captured
            .diagnostics
            .iter()
            .filter(|line| line.starts_with("WARN "))
            .map(String::as_str)
            .collect::<Vec<_>>();
        assert_eq!(warnings, ["WARN HTTP response body could not be read"]);
        assert_eq!(
            captured
                .events
                .iter()
                .filter(|event| event.level == Level::DEBUG
                    && event
                        .fields
                        .get("reason")
                        .is_some_and(|reason| reason == "image request failed"
                            || reason == "image response body could not be read"))
                .count(),
            3
        );
    });
}

#[test]
fn svg_decode_reports_the_unscaled_viewport() {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let since = std::cell::Cell::new(0);
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="8192" height="16"><rect width="8192" height="16"/></svg>"#;
        let mut fixture = Fixture::with_assets(
            Box::new(|_, _| {
                Image::new(ImageSource::Asset("sample/references.svg".into()))
                    .decorative()
                    .id("svg")
                    .into_any_element()
            }),
            Arc::new(SvgAsset(svg.into())),
        );
        fixture.settle();
        assert!(matches!(
            fixture.snapshot("svg").paint,
            Paint::Raster { .. }
        ));
        let captured = captured_since(trace, since.get());
        let span = captured
            .spans
            .iter()
            .find(|span| span.name == "image-decode")
            .unwrap();
        assert_eq!(
            (field(span, "width"), field(span, "height")),
            ("8192", "16")
        );
        // Default Image box is 32x32 logical px with Contain at test window scale 2.
        // Fitted: 32 x (16 * 32 / 8192 = 0.0625). Times 2: 64 x 0.125, rounded up: 64 x 1.
        let raster_lines: Vec<_> = captured
            .events
            .iter()
            .filter(|event| {
                in_group(&captured, event.group, span.id)
                    && (event.fields.contains_key("raster_width")
                        || event.fields.contains_key("raster_height"))
            })
            .collect();
        assert_eq!(
            raster_lines.len(),
            1,
            "expected one raster size line in image-decode, got {raster_lines:?}"
        );
        let raster_line = raster_lines[0];
        assert_eq!(raster_line.level, Level::DEBUG);
        assert_eq!(
            (
                raster_line.fields.get("raster_width").map(String::as_str),
                raster_line.fields.get("raster_height").map(String::as_str),
            ),
            (Some("64"), Some("1")),
        );
        let output = format!(
            "{:?} {:?} {:?}",
            trace.groups(),
            trace.lines(),
            trace.records()
        );
        assert!(
            !output.contains("references.svg"),
            "asset name leaked into image logs"
        );
    });
}

#[test]
fn memory_hit_finishes_its_load_span_during_the_first_draw() {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let since = std::cell::Cell::new(0);
        let script = remote::Script::default();
        script.respond(remote::png());
        let mut remote = remote::Remote::new(None, &script, &remote::Clock::default());
        remote::raster(remote.show(remote::URL));
        remote::fallback(remote.show("http://invalid.example/"));
        since.set(mark(trace));
        remote.fixture.replace(Box::new(|_, _| {
            Image::new(ImageSource::Url(remote::URL.into()))
                .decorative()
                .id("again")
                .into_any_element()
        }));
        remote.fixture.draw();
        let captured = captured_since(trace, since.get());
        let span = captured
            .spans
            .iter()
            .find(|span| span.name == "image-load")
            .expect("memory hit must be traced before returning");
        assert_eq!(field(span, "source"), "url");
        assert_eq!(result(&captured, span), "cached");
    });
}

struct CachedAsset;

impl gpui::AssetSource for CachedAsset {
    fn load(&self, name: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        if name.starts_with("icons/") {
            return yard_ui::Assets.load(name);
        }
        Ok((name == ASSET).then_some(Cow::Borrowed(PNG)))
    }

    fn list(&self, _: &str) -> gpui::Result<Vec<gpui::SharedString>> {
        Ok(Vec::new())
    }
}

#[test]
fn cache_hits_for_every_source_finish_image_load_as_cached_without_private_data() {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        use yard_ui::image::test_support::{RemoteImageLimits, install_remote_images_for_test};

        let since = std::cell::Cell::new(0);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        fs::write(&path, PNG).unwrap();
        let url = "https://image-origin-secret.invalid/private-cached-image";
        let script = remote::Script::default();
        script.respond(remote::png());

        let mut fixture = Fixture::with_assets(
            Box::new(|_, _| div().into_any_element()),
            Arc::new(CachedAsset),
        );
        let transport = script.clone();
        fixture.cx.update(|cx| {
            install_remote_images_for_test(
                cx,
                None,
                Arc::new(move |req| transport.send(req)),
                Arc::new(|| SystemTime::UNIX_EPOCH + remote::DAY * 20_000),
                RemoteImageLimits::default(),
            );
        });

        let mount = |fixture: &mut Fixture, path: std::path::PathBuf| {
            let url_source = ImageSource::Url(url.into());
            let file_source = ImageSource::File(path);
            let asset_source = ImageSource::Asset(ASSET.into());
            let bytes_source = bytes(PNG);
            fixture.replace(Box::new(move |_, _| {
                div()
                    .child(Image::new(asset_source.clone()).decorative().id("asset"))
                    .child(Image::new(bytes_source.clone()).decorative().id("bytes"))
                    .child(Image::new(file_source.clone()).decorative().id("file"))
                    .child(Image::new(url_source.clone()).decorative().id("url"))
                    .into_any_element()
            }));
        };

        // First mount populates the cache for all four sources.
        mount(&mut fixture, path.clone());
        fixture.settle();
        for id in ["asset", "bytes", "file", "url"] {
            assert!(matches!(fixture.snapshot(id).paint, Paint::Raster { .. }));
        }

        // Unmount and clear captured logs, then remount to observe pure cache hits.
        fixture.replace(Box::new(|_, _| div().into_any_element()));
        fixture.settle();
        since.set(mark(trace));

        mount(&mut fixture, path);
        fixture.settle();
        for id in ["asset", "bytes", "file", "url"] {
            assert!(matches!(fixture.snapshot(id).paint, Paint::Raster { .. }));
        }

        let captured = captured_since(trace, since.get());
        let mut results = Vec::new();
        for span in captured
            .spans
            .iter()
            .filter(|span| span.name == "image-load")
        {
            assert_eq!(span.level, Level::INFO);
            assert!(span.entered);
            results.push((field(span, "source"), result(&captured, span)));
        }
        results.sort_unstable();
        assert_eq!(
            results,
            [
                ("asset", "cached"),
                ("bytes", "cached"),
                ("file", "cached"),
                ("url", "cached"),
            ]
        );

        let output = format!(
            "{:?} {:?} {:?}",
            trace.groups(),
            trace.lines(),
            trace.records()
        );
        for secret in [
            FILE,
            ASSET,
            url,
            "image-origin-secret.invalid",
            "private-cached-image",
            dir.path().to_str().unwrap(),
        ] {
            assert!(
                !output.contains(secret),
                "private data leaked into cached image logs: {secret:?}"
            );
        }
    });
}
