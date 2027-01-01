#![cfg(feature = "dev")]

#[path = "../../../crates/yard_shell/tests/support/retry_time.rs"]
mod retry_time;
mod tour_cards_support;

use gpui::{
    App, AssetSource, Context, HeadlessAppContext, IntoElement, Render, SharedString, Window,
    accesskit::Role, div,
};
use std::{
    borrow::Cow,
    fs,
    io::{self, BufRead, BufReader, Write},
    net::{SocketAddr, TcpStream},
    path::Path,
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};
use tour_cards_support::{
    BootedTour, EnvGuard, RenderTrace, TourSpec, lock_tests, no_menus,
    verify_tour_card_template_with_env, window_bars_support::click,
};
use yard_shell::{
    Extension,
    yard_http::{HttpClient, NetworkSettings},
};
use yard_test::{TestApp, Trace, capture_logs, capture_logs_on_all_threads};
use yard_ui::{
    IconName, Image, ImageSource, Space,
    image::test_support::{ImageProbe, ImageSnapshot, PLACEHOLDER_DELAY, Paint},
};

const ENV: &str = "IMAGES_TOUR";
const RELOAD: &str = "images-tour-reload";
const OFFLINE: &str = "images-tour-offline";
const RETRY: &str = "images-tour-retry";
const ASSET: &str = "images-tour/landscape.png";
const SOURCES: [&str; 7] = [
    "bytes", "file", "asset", "contain", "cover", "broken", "missing",
];
const DRAWINGS: [&str; 2] = ["svg-small", "svg-large"];
const AVATARS: [&str; 6] = [
    "photo",
    "vietnamese",
    "cjk",
    "emoji",
    "person",
    "failed-photo",
];
const REMOTE: [&str; 5] = ["slow", "good", "wrong-type", "too-large", "redirect"];

fn init() -> yard_app::Init {
    let extensions = yard::dev::extensions();
    let tours: Vec<_> = extensions
        .iter()
        .filter(|(name, _)| *name == "images_tour")
        .collect();
    assert_eq!(tours.len(), 1, "register images_tour once in dev review");
    tours[0].1
}

fn spec(extensions: &'static [(&'static str, yard_app::Init)]) -> TourSpec {
    TourSpec::simple("images_tour", "images-tour", ENV, "sources", extensions)
        .with_expected_titles(&["Images"])
}

#[test]
fn each_case_uses_one_template_card_and_the_tour_is_inert_when_unset() {
    let _lock = lock_tests();
    static EXTENSIONS: OnceLock<[(&str, yard_app::Init); 1]> = OnceLock::new();
    let tour = spec(EXTENSIONS.get_or_init(|| [("images_tour", init())]));
    for (case, case_spec) in [
        (
            "sources",
            tour.without_status()
                .single_control()
                .with_control_selectors(&[RETRY]),
        ),
        (
            "avatars",
            // Medium avatar initials use the component’s own 12 px label.
            tour.without_buttons()
                .without_status()
                .with_bar_small_labels(5),
        ),
        (
            "remote",
            tour.without_status()
                .with_control_selectors(&[RELOAD, OFFLINE]),
        ),
    ] {
        verify_tour_card_template_with_env(case_spec, case);
        let draw = RenderTrace::default();
        let mut booted = BootedTour::open_with_env(case_spec, Some(case), 16., 1400., 900.);
        booted.redraw_capturing(&draw);
        assert_eq!(draw.snapshot().cards, 1, "{case}");
        if case == "sources" {
            assert!(
                booted.shaped_lines().iter().any(|line| line == "Drawings"),
                "missing Drawings group in sources tour case"
            );
        }
    }
}

#[test]
fn unknown_case_warns_and_draws_one_refusal_card() {
    let _lock = lock_tests();
    let extensions = [("images_tour", init())];
    let baseline = BootedTour::open_custom(&[], None, &[], 16., 1400., 900.).shaped_lines();
    for _ in 0..20 {
        capture_logs(|trace| {
            let mut tour = BootedTour::open_custom(
                &extensions,
                Some((ENV, "unknown-images-case")),
                &[],
                16.,
                1400.,
                900.,
            );
            let draw = RenderTrace::default();
            tour.redraw_capturing_in(trace, &draw);
            assert_eq!(draw.snapshot().cards, 1);
            tour_cards_support::assert_refused_page(&mut tour, &baseline, "images_tour", true);
            assert!(
                trace.warnings().iter().any(|warning|
                    warning.contains(ENV) || warning.contains("unknown-images-case")),
                "expected an unknown-case WARN, got {:?}", trace.warnings()
            );
        });
    }
}

struct TourAssets;

impl AssetSource for TourAssets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        let Some(name) = path.strip_prefix("images-tour/") else {
            return Ok(None);
        };
        if name.contains('/') || name.contains('\\') || name.contains("..") {
            return Ok(None);
        }
        let fixtures =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/images_tour/fixtures");
        let file = fixtures.join(name);
        if !file.is_file() {
            return Ok(None);
        }
        Ok(Some(Cow::Owned(fs::read(file)?)))
    }

    fn list(&self, prefix: &str) -> gpui::Result<Vec<SharedString>> {
        let fixtures =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/images_tour/fixtures");
        let Ok(entries) = fs::read_dir(fixtures) else {
            return Ok(Vec::new());
        };
        Ok(entries
            .filter_map(Result::ok)
            .filter(|entry| entry.path().is_file())
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                let asset = format!("images-tour/{name}");
                asset.starts_with(prefix).then(|| asset.into())
            })
            .collect())
    }
}

fn install_paused_probe(cx: &mut App, _: &Extension) {
    ImageProbe::install(cx).pause_loads();
}

struct LocalImages(Extension);
impl gpui::Global for LocalImages {}
fn initialize_local_images(cx: &mut App, ext: &Extension) {
    cx.set_global(LocalImages(ext.clone()));
    init()(cx, ext);
}

fn open_local(case: &str, mode: &str, font_size: f32) -> (TestApp, HeadlessAppContext, ImageProbe) {
    let _env = EnvGuard::set(Some((ENV, case)));
    let (app, mut cx) = TestApp::builder()
        .application(yard::startup::application())
        .menus(no_menus)
        .settings(serde_json::json!({
            "theme": { "mode": mode, "ui_font_size": font_size, "ui_density": "default" },
            "accessibility": { "scale_text": false }
        }))
        .asset_source("images-tour/", Arc::new(TourAssets))
        .extension("image_probe", install_paused_probe)
        .extension("images_tour", initialize_local_images)
        .boot_headless();
    cx.update_window(app.window().into(), |_, window, cx| {
        let ext = cx.global::<LocalImages>().0.clone();
        ext.open_page(window, cx, "tour:images_tour");
        window.refresh();
        window.draw(cx).clear(cx);
    })
    .unwrap();
    let probe = cx.update(|cx| cx.global::<ImageProbe>().clone());
    (app, cx, probe)
}

fn snapshots<const N: usize>(probe: &ImageProbe, ids: [&str; N]) -> [ImageSnapshot; N] {
    ids.map(|id| {
        let id = SharedString::from(format!("images-tour-{id}"));
        probe
            .snapshot(id.clone())
            .unwrap_or_else(|| panic!("missing image element {id}"))
    })
}

fn settle_local(app: &TestApp, cx: &mut HeadlessAppContext, probe: &ImageProbe) {
    probe.resume_loads();
    cx.run_until_parked();
    cx.update_window(app.window().into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    })
    .unwrap();
}

fn raster(image: &ImageSnapshot) -> gpui::Bounds<gpui::Pixels> {
    match image.paint {
        Paint::Raster { bounds, .. } => bounds,
        ref paint => panic!("expected loaded pixels, got {paint:?}"),
    }
}

fn assert_same_size(before: &ImageSnapshot, after: &ImageSnapshot) {
    assert_eq!(before.bounds.size, after.bounds.size);
    assert!(after.bounds.size.width > gpui::px(0.) && after.bounds.size.height > gpui::px(0.));
}

fn assert_named(image: &ImageSnapshot, name: &str) {
    let (_, node) = image
        .accessibility
        .as_ref()
        .expect("named image accessibility node");
    assert_eq!(node.role(), Role::Image);
    assert_eq!(node.label(), Some(name));
}

#[test]
fn sources_load_bytes_file_and_asset_and_keep_the_same_box_for_fallbacks() {
    let _lock = lock_tests();
    for (mode, font_size) in [("dark", 16.), ("light", 16.), ("light", 20.)] {
        verify_sources(mode, font_size);
    }
}

fn verify_sources(mode: &str, font_size: f32) {
    capture_logs(|trace| {
        let (app, mut cx, probe) = open_local("sources", mode, font_size);
        let before = snapshots(&probe, SOURCES);
        let before_drawings = snapshots(&probe, DRAWINGS);
        settle_local(&app, &mut cx, &probe);
        let after = snapshots(&probe, SOURCES);
        let after_drawings = snapshots(&probe, DRAWINGS);
        let (scale, expected_small, expected_large) = cx
            .update_window(app.window().into(), |_, window, cx| {
                (
                    window.scale_factor(),
                    gpui::size(Space::S16.px(window, cx), Space::S16.px(window, cx)),
                    gpui::size(Space::S48.px(window, cx), Space::S48.px(window, cx)),
                )
            })
            .unwrap();
        for (before, after, expected_box) in [
            (&before_drawings[0], &after_drawings[0], expected_small),
            (&before_drawings[1], &after_drawings[1], expected_large),
        ] {
            assert_same_size(before, after);
            assert_eq!(after.bounds.size, expected_box);
            let Paint::Raster { pixels, .. } = after.paint else {
                panic!("expected drawing raster paint, got {:?}", after.paint);
            };
            let expected_pixels = gpui::size(
                gpui::DevicePixels((f32::from(expected_box.width) * scale).ceil() as i32),
                gpui::DevicePixels((f32::from(expected_box.height) * scale).ceil() as i32),
            );
            assert_eq!(pixels, expected_pixels);
        }
        let size = after[0].bounds.size;
        for (before, after) in before.iter().zip(&after) {
            assert_same_size(before, after);
            assert_eq!(after.bounds.size, size);
            assert_eq!(before.accessibility, after.accessibility);
        }
        let [bytes, file, asset, contain, cover, broken, missing] = &after;
        for image in [bytes, file, asset] {
            raster(image);
        }
        assert_named(bytes, "Fixture from bytes");
        assert_named(broken, "Broken image");
        assert!(contain.accessibility.is_none() && cover.accessibility.is_none());
        assert!(matches!(broken.paint, Paint::Fallback));
        assert!(matches!(missing.paint, Paint::Fallback));
        assert!(contain.bounds.right() <= cover.bounds.left());
        assert_eq!(contain.bounds.top(), cover.bounds.top());
        let contained = raster(contain);
        let covered = raster(cover);
        assert!(contained.size.height < contain.bounds.size.height);
        assert!(covered.size.width > cover.bounds.size.width);
        assert_eq!(contained.size.width, contain.bounds.size.width);
        assert_eq!(covered.size.height, cover.bounds.size.height);

        let groups = trace.groups();
        for source in ["bytes", "file", "asset"] {
            assert!(
                groups.iter().any(|group| group.name == "image-load"
                    && field(&group.fields, "source") == source
                    && load_result(trace, group).as_deref() == Some("loaded")),
                "{source}"
            );
        }
        assert!(groups.iter().any(|group| {
            group.name == "image-decode"
                && field(&group.fields, "width")
                    .parse::<u32>()
                    .is_ok_and(|n| n > 0)
                && field(&group.fields, "height")
                    .parse::<u32>()
                    .is_ok_and(|n| n > 0)
        }));
        let cache = app.paths().cache_dir();
        assert_in_test_home(cache, &cache.join("images_tour/landscape.png"));
        assert_no_image_location(trace, &[ASSET, "landscape.png", "missing.png"]);
    });
}

#[test]
fn sources_try_again_writes_and_loads_the_missing_file() {
    let _lock = lock_tests();
    capture_logs(|trace| {
        let extensions = [
            ("image_probe", install_paused_probe as yard_app::Init),
            ("images_tour", init()),
        ];
        let mut tour =
            BootedTour::open_custom(&extensions, Some((ENV, "sources")), &[], 16., 1400., 900.);
        let probe = tour.cx.read(|cx| cx.global::<ImageProbe>().clone());
        probe.resume_loads();
        tour.cx.run_until_parked();
        tour.redraw();

        let [broken, missing] = snapshots(&probe, ["broken", "missing"]);
        assert!(matches!(broken.paint, Paint::Fallback));
        assert!(matches!(missing.paint, Paint::Fallback));
        assert!(
            tour.shaped_lines().iter().any(|line| line == "Try again"),
            "missing Try again button in sources tour case"
        );

        click(&mut tour.visual(), RETRY);
        tour.cx.run_until_parked();
        tour.redraw();

        let [broken_after, missing_after] = snapshots(&probe, ["broken", "missing"]);
        assert!(matches!(broken_after.paint, Paint::Fallback));
        raster(&missing_after);
        assert_no_image_location(trace, &[ASSET, "landscape.png", "missing.png"]);
    });
}

#[test]
fn avatars_show_photos_unicode_initials_and_the_person_icon_in_named_sizes() {
    let _lock = lock_tests();
    capture_logs(|trace| {
        let (app, mut cx, probe) = open_local("avatars", "dark", 16.);
        let before = snapshots(&probe, AVATARS);
        settle_local(&app, &mut cx, &probe);
        let after = snapshots(&probe, AVATARS);
        for (before, after) in before.iter().zip(&after) {
            assert_same_size(before, after);
            assert_eq!(before.accessibility, after.accessibility);
            assert_eq!(after.bounds.size.width, after.bounds.size.height);
        }
        let [photo, vietnamese, cjk, emoji, person, failed] = &after;
        assert!(matches!(&before[0].paint, Paint::Initials(initials) if initials.as_ref() == "AL"));
        raster(photo);
        assert_named(photo, "Ada Lovelace");
        for (image, name, initials) in [
            (vietnamese, "Đặng Ánh", "ĐÁ"),
            (cjk, "王 小明", "王小"),
            (emoji, "👩‍💻 Developer", "👩‍💻D"),
            (failed, "Grace Hopper", "GH"),
        ] {
            assert_named(image, name);
            assert!(matches!(&image.paint, Paint::Initials(value) if value.as_ref() == initials));
        }
        assert!(person.accessibility.is_none());
        assert!(matches!(person.paint, Paint::Icon(IconName::Person)));

        let mut widths: Vec<_> = after.iter().map(|image| image.bounds.size.width).collect();
        widths.sort_by(|a, b| a.partial_cmp(b).unwrap());
        widths.dedup();
        assert_eq!(widths, [gpui::px(16.), gpui::px(24.), gpui::px(32.)]);
        assert_no_image_location(trace, &[ASSET, "landscape.png", "missing.png"]);
    });
}

fn field<'a>(fields: &'a std::collections::BTreeMap<String, String>, key: &str) -> &'a str {
    fields.get(key).map_or("", String::as_str)
}

fn load_result(trace: &Trace, group: &yard_test::TraceGroup) -> Option<String> {
    trace.lines_in(group).into_iter().rev().find_map(|line| {
        if line.level != tracing::Level::DEBUG {
            return None;
        }
        line.fields.get("result").cloned()
    })
}

fn assert_no_image_location(trace: &Trace, private: &[&str]) {
    let check = |text: &str| {
        for forbidden in ["://", "/", "\\", "localhost", "127.0.0.1", "::1"]
            .into_iter()
            .chain(private.iter().copied())
        {
            assert!(
                !text.contains(forbidden),
                "image lifecycle exposed {forbidden:?} in {text}"
            );
        }
    };
    for group in trace
        .groups()
        .into_iter()
        .filter(|group| group.name.starts_with("image-"))
    {
        check(&group.name);
        for (key, value) in &group.fields {
            assert!(
                !["url", "host", "path", "asset", "uri"].contains(&key.as_str()),
                "{group:?}"
            );
            check(value);
        }
        for line in trace.lines_in(&group) {
            check(&line.message);
            for (key, value) in line.fields {
                assert!(!["url", "host", "path", "asset", "uri"].contains(&key.as_str()));
                check(&value);
            }
        }
    }
    for line in trace.lines().into_iter().filter(|line| {
        line.message.starts_with("image-") || line.target.starts_with("yard_ui::image")
    }) {
        check(&line.message);
        for value in line.fields.values() {
            check(value);
        }
    }
    for record in trace.records().into_iter().filter(|record| {
        record.message.starts_with("image-") || record.target.starts_with("yard_ui::image")
    }) {
        check(&record.message);
    }
}

fn assert_in_test_home(cache: &Path, path: &Path) {
    let home = cache.parent().expect("test cache has a home");
    assert!(
        home.starts_with(std::env::temp_dir()),
        "test home: {home:?}"
    );
    assert!(
        path.canonicalize()
            .unwrap()
            .starts_with(home.canonicalize().unwrap()),
        "write escaped test home: {path:?}"
    );
}

fn advance(tour: &mut BootedTour, duration: Duration) {
    tour.cx.executor().advance_clock(duration);
    tour.visual().run_until_parked();
    tour.redraw();
}

fn remote_diagnostics(trace: &Trace) -> String {
    let groups: Vec<_> = trace
        .groups()
        .into_iter()
        .filter(|group| {
            matches!(group.name.as_str(), "image-load" | "http-request")
                || group.name.starts_with("images-tour")
        })
        .collect();
    let lines: Vec<_> = trace
        .lines()
        .into_iter()
        .filter(|line| {
            line.message.starts_with("images-tour")
                || groups.iter().any(|group| line.group == Some(group.id))
        })
        .collect();
    format!(
        "Warnings: {:?}\nErrors: {:?}\nLines: {lines:#?}\nGroups: {groups:#?}",
        trace.warnings(),
        trace.errors()
    )
}

#[track_caller]
fn wait_until(
    tour: &mut BootedTour,
    trace: &Trace,
    condition: &str,
    mut ready: impl FnMut() -> bool,
) {
    // Only the loopback round trip may depend on real I/O. Bound the wait even
    // when a regression leaves a request parked forever.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !ready() {
        if std::time::Instant::now() >= deadline {
            panic!(
                "Timed out waiting for {condition}\n{}",
                remote_diagnostics(trace)
            );
        }
        std::thread::sleep(Duration::from_millis(5));
        // GPUI redraws invalidated views. Forcing a full redraw on every poll
        // starves the loopback futures on the single-threaded test executor.
        tour.cx.run_until_parked();
    }
}

fn cache_probe(cx: &mut App, _: &Extension) {
    ImageProbe::install(cx).pause_cache_publications();
}

#[test]
fn remote_uses_loopback_and_reloads_from_cache_even_after_the_server_stops() {
    let _lock = lock_tests();
    capture_logs_on_all_threads(|trace| {
        let extensions = [
            ("image_probe", cache_probe as yard_app::Init),
            ("images", install_regular_client as yard_app::Init),
            ("images_tour", init()),
        ];
        let mut tour =
            BootedTour::open_custom(&extensions, Some((ENV, "remote")), &[], 16., 1400., 900.);
        // Tokio wakes GPUI from real HTTP workers. Otherwise the test scheduler captures
        // a backtrace under its lock on every wake, consuming the loopback request budget.
        tour.cx.executor().allow_parking();
        let probe = tour.cx.read(|cx| cx.global::<ImageProbe>().clone());
        tour.redraw();
        let initial = snapshots(&probe, REMOTE);
        assert!(probe.snapshot("images-tour-uncached").is_none());
        assert!(matches!(initial[0].paint, Paint::Empty));
        advance(&mut tour, PLACEHOLDER_DELAY);
        let placeholder = snapshots(&probe, REMOTE);
        assert!(matches!(placeholder[0].paint, Paint::Placeholder));
        assert_same_size(&initial[0], &placeholder[0]);

        advance(&mut tour, Duration::from_secs(1));
        wait_until(&mut tour, trace, "two pending cache publications", || {
            probe.waiting_cache_publications().len() == 2
        });
        let cache = tour.app.paths().cache_dir();
        let root = cache.join("images/v1");
        for (staging, final_path) in probe.waiting_cache_publications() {
            assert_eq!(staging.parent(), Some(root.as_path()));
            assert_eq!(final_path.parent(), Some(root.as_path()));
            assert_in_test_home(cache, &staging);
        }
        probe.resume_cache_publications();
        wait_until(&mut tour, trace, "two rasters and three fallbacks", || {
            let [slow, good, wrong_type, too_large, redirect] = snapshots(&probe, REMOTE);
            [slow, good]
                .iter()
                .all(|image| matches!(image.paint, Paint::Raster { .. }))
                && [wrong_type, too_large, redirect]
                    .iter()
                    .all(|image| matches!(image.paint, Paint::Fallback))
        });
        let settled = snapshots(&probe, REMOTE);
        for (before, after) in initial.iter().zip(&settled) {
            assert_same_size(before, after);
        }
        assert_eq!(fs::read_dir(&root).unwrap().count(), 2);

        let groups = trace.groups();
        let refused: Vec<_> = groups
            .iter()
            .filter(|group| {
                group.name == "image-load"
                    && load_result(trace, group).as_deref() == Some("refused")
            })
            .collect();
        for reason in ["content type", "size limit", "redirect"] {
            assert!(
                refused.iter().any(|group| trace
                    .lines_in(group)
                    .iter()
                    .any(|line| line.level == tracing::Level::INFO
                        && field(&line.fields, "reason").contains(reason))),
                "missing INFO refusal for {reason}\n{}",
                remote_diagnostics(trace)
            );
        }
        let cached = || {
            trace
                .groups()
                .iter()
                .filter(|group| {
                    group.name == "image-load"
                        && load_result(trace, group).as_deref() == Some("cached")
                })
                .count()
        };
        let completed = || {
            trace
                .groups()
                .iter()
                .filter(|group| group.name == "image-load" && load_result(trace, group).is_some())
                .count()
        };
        let before_reload = cached();
        let before_completed = completed();
        let labels = tour.shaped_lines();
        for label in ["Reload", "Go offline"] {
            assert!(labels.iter().any(|line| line == label), "missing {label}");
        }
        click(&mut tour.visual(), RELOAD);
        wait_until(
            &mut tour,
            trace,
            "online reload with two cache hits",
            || cached() >= before_reload + 2 && completed() >= before_completed + REMOTE.len(),
        );

        click(&mut tour.visual(), OFFLINE);
        wait_until(&mut tour, trace, "Go offline to stop the server", || {
            server_stopped(trace)
        });
        let before_offline_reload = cached();
        click(&mut tour.visual(), RELOAD);
        wait_until(&mut tour, trace, "offline cache hits and fallback", || {
            cached() >= before_offline_reload + 2
                && probe
                    .snapshot("images-tour-uncached")
                    .is_some_and(|image| matches!(image.paint, Paint::Fallback))
        });
        let offline_draw = tour.cx.update(ImageProbe::install);
        tour.redraw();
        for image in &snapshots(&offline_draw, ["slow", "good"]) {
            raster(image);
        }
        assert!(matches!(
            snapshots(&offline_draw, ["uncached"])[0].paint,
            Paint::Fallback
        ));
        assert_eq!(fs::read_dir(&root).unwrap().count(), 2);

        let lines = trace.lines();
        let server: SocketAddr = lines
            .iter()
            .find(|line| line.message == "images-tour-server-listening")
            .expect("tour started a server")
            .fields["address"]
            .parse()
            .unwrap();
        assert!(server.ip().is_loopback() && server.port() != 0);
        let requests: Vec<_> = lines
            .iter()
            .filter(|line| line.message == "images-tour-transport-request")
            .collect();
        assert!(
            requests.len() >= REMOTE.len(),
            "missing transport requests: {requests:?}"
        );
        assert!(
            requests
                .iter()
                .all(|line| field(&line.fields, "address").parse() == Ok(server)),
            "transport saw a request outside its loopback server: {requests:?}"
        );
        assert!(
            lines
                .iter()
                .filter(|line| line.message == "images-tour-server-served")
                .count()
                >= REMOTE.len()
        );
        // GPUI installs its fake client when creating the headless context.
        let mut warnings = trace.warnings();
        if let Some(index) = warnings
            .iter()
            .position(|warning| warning == "Using fake HTTP client with 404 response")
        {
            warnings.remove(index);
        }
        assert!(warnings.is_empty(), "unexpected warnings: {warnings:#?}");
        trace.assert_no_errors();
        assert_no_image_location(trace, &[ASSET, "landscape.png", "missing.png"]);
    });
}

fn open_remote(extra: &[(&'static str, yard_app::Init)]) -> BootedTour {
    let mut extensions = extra.to_vec();
    extensions.push(("images_tour", init()));
    BootedTour::open_custom(&extensions, Some((ENV, "remote")), &[], 16., 1400., 900.)
}

fn server_address(trace: &Trace) -> Option<SocketAddr> {
    trace.lines().iter().find_map(|line| {
        (line.message == "images-tour-server-listening").then(|| {
            line.fields["address"]
                .parse()
                .expect("loopback socket address")
        })
    })
}

fn server_stopped(trace: &Trace) -> bool {
    trace
        .lines()
        .iter()
        .any(|line| line.message == "images-tour-server-stopped")
}

struct EmptyView;

impl Render for EmptyView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

fn occupy_root(cx: &mut App, extension: &Extension) {
    use gpui::AppContext as _;
    extension.register(cx, "occupied.card", &[], |_, _, _, cx| {
        cx.new(|_| EmptyView).into()
    });
    extension.place_root(cx, "occupied", "occupied.card");
}

#[test]
fn remote_waits_for_page_selection_even_with_an_occupied_root() {
    let _lock = lock_tests();
    capture_logs(|trace| {
        let mut tour = BootedTour::open_custom(
            &[("occupied", occupy_root), ("images_tour", init())],
            None,
            &[(ENV, "remote")],
            16.,
            1400.,
            900.,
        );
        assert!(!tour.shaped_lines().iter().any(|line| line == "Images"));
        assert_eq!(
            server_address(trace),
            None,
            "unmounted tour started a listener"
        );
        tour_cards_support::open_tour_page(&tour.app, &mut tour.cx, "images_tour");
        assert!(tour.shaped_lines().iter().any(|line| line == "Images"));
        assert!(
            server_address(trace).is_some(),
            "selecting the remote page starts its listener beside the occupied root"
        );
    });
}

#[test]
fn remote_stops_listening_when_the_card_is_dropped() {
    let _lock = lock_tests();
    capture_logs(|trace| {
        let mut tour = open_remote(&[]);
        tour.redraw();
        let address = server_address(trace).expect("mounted tour should start a listener");
        tour.visual().update(|window, cx| {
            window.replace_root(cx, |_, _| EmptyView);
        });
        wait_until(&mut tour, trace, "card drop to stop the server", || {
            server_stopped(trace)
        });
        assert!(TcpStream::connect_timeout(&address, Duration::from_millis(100)).is_err());
    });
}

const OTHER_HOST: &str = "other-image.invalid";

fn install_regular_client(cx: &mut App, extension: &Extension) {
    // A closed loopback proxy makes the normal route observable without Internet I/O.
    let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    let client = HttpClient::new(
        "YardImagesTourTest/1",
        &NetworkSettings {
            proxy: Some(format!("http://{address}")),
            ..Default::default()
        },
    )
    .unwrap();
    let cache_root = extension.cache_dir(cx).unwrap();
    yard_ui::image::install_remote_images(cx, client, cache_root.parent().map(Path::to_path_buf));
}

struct OtherImage;

impl Render for OtherImage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Image::new(ImageSource::Url(
            format!("https://{OTHER_HOST}/other.png").into(),
        ))
        .id("other-image")
        .decorative()
    }
}

#[test]
fn unrelated_https_image_uses_the_regular_client_while_the_tour_is_mounted() {
    let _lock = lock_tests();
    capture_logs(|trace| {
        let mut tour = open_remote(&[("images", install_regular_client)]);
        tour.redraw();
        assert!(server_address(trace).is_some());
        tour.cx
            .open_window(gpui::size(gpui::px(320.), gpui::px(240.)), |_, _| {
                OtherImage
            });
        tour.visual().run_until_parked();
        assert!(
            trace.groups().iter().any(|group| {
                group.name == "http-request" && field(&group.fields, "host") == OTHER_HOST
            }),
            "unrelated image did not reach the regular HTTP client"
        );
    });
}

#[test]
fn offline_returns_promptly_while_a_client_leaves_headers_incomplete() {
    let _lock = lock_tests();
    capture_logs_on_all_threads(|trace| {
        let mut retries = retry_time::RetryBudget::standard();
        loop {
            let line_start = trace.lines().len();
            let record_start = trace.records().len();
            let mut tour = open_remote(&[]);
            tour.redraw();
            let address = trace.lines()[line_start..]
                .iter()
                .find_map(|line| {
                    (line.message == "images-tour-server-listening").then(|| {
                        line.fields["address"]
                            .parse()
                            .expect("loopback socket address")
                    })
                })
                .expect("mounted tour should start a listener");
            let mut client = TcpStream::connect(address).unwrap();
            client
                .write_all(b"GET /good HTTP/1.1\r\nX-Incomplete: ")
                .unwrap();
            wait_until(&mut tour, trace, "partially read request headers", || {
                trace.records()[record_start..]
                    .iter()
                    .any(|line| line.message == "images-tour-awaiting-headers")
            });
            let started = Instant::now();
            click(&mut tour.visual(), OFFLINE);
            let elapsed = started.elapsed();
            wait_until(&mut tour, trace, "shutdown with incomplete headers", || {
                trace.lines()[line_start..]
                    .iter()
                    .any(|line| line.message == "images-tour-server-stopped")
            });
            assert!(TcpStream::connect_timeout(&address, Duration::from_millis(100)).is_err());
            drop(client);
            if elapsed < Duration::from_millis(500) {
                return;
            }
            retries.fail_or_retry(format_args!(
                "Go offline waited for a client that had not finished its request (took {elapsed:?})"
            ));
        }
    });
}

#[test]
fn loopback_server_refuses_oversized_request_headers() {
    let _lock = lock_tests();
    capture_logs(|trace| {
        let mut tour = open_remote(&[]);
        tour.redraw();
        let address = server_address(trace).expect("mounted tour should start a listener");
        let mut client = TcpStream::connect(address).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        client
            .set_write_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        let header = format!(
            "GET /good HTTP/1.1\r\nX-Large: {}\r\n\r\n",
            "x".repeat(256 * 1024)
        );
        if let Err(error) = client.write_all(header.as_bytes()) {
            assert!(matches!(
                error.kind(),
                io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset
            ));
        }
        let mut line = String::new();
        match BufReader::new(client).read_line(&mut line) {
            Ok(0) => {}
            Ok(_) => assert!(
                line.split_ascii_whitespace()
                    .nth(1)
                    .is_some_and(|status| status.starts_with('4')),
                "oversized request was not refused: {line:?}",
            ),
            Err(error) => assert_eq!(error.kind(), io::ErrorKind::ConnectionReset),
        }
    });
}
