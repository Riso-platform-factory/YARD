#[path = "support/image.rs"]
#[allow(dead_code)]
mod support;

use gpui::{
    AnyElement, App, AppContext, AssetSource, Bounds, Context, DevicePixels, HeadlessAppContext,
    IntoElement, NoopTextSystem, ObjectFit, ParentElement, Pixels, Render, SharedString, Size,
    Window, WindowHandle, div, point, px, size,
};
use std::{
    borrow::Cow,
    cell::Cell,
    collections::HashMap,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, SystemTime},
};
use support::{ENCODED_LIMIT, PNG, SVG, bytes};
use yard_ui::image::test_support::{
    DecodeRefusal, ImageProbe, ImageSnapshot, PLACEHOLDER_DELAY, Paint, RemoteImageLimits,
    install_remote_images_for_test,
};
use yard_ui::{Avatar, AvatarSize, Image, ImageSource, Space};

const RED: [u8; 4] = [255, 0, 0, 255];

const SQUARE_9: &[u8] =
    br#"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9"><rect width="9" height="9" fill="red"/></svg>"#;
const WIDE_10X5: &[u8] =
    br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="5"><rect width="10" height="5" fill="red"/></svg>"#;
const BIG_SQUARE_65: &[u8] =
    br#"<svg xmlns="http://www.w3.org/2000/svg" width="65" height="65"><rect width="65" height="65" fill="red"/></svg>"#;
const BIG_WIDE_100X50: &[u8] =
    br#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50"><rect width="100" height="50" fill="red"/></svg>"#;
const HUGE_8192X2048: &[u8] =
    br#"<svg xmlns="http://www.w3.org/2000/svg" width="8192" height="2048"><rect width="8192" height="2048" fill="red"/></svg>"#;
const HUGE_5000X5000: &[u8] =
    br#"<svg xmlns="http://www.w3.org/2000/svg" width="5000" height="5000"><rect width="5000" height="5000" fill="red"/></svg>"#;
const TOO_MANY_PIXELS: &[u8] =
    br#"<svg xmlns="http://www.w3.org/2000/svg" width="10000" height="10000"><rect width="10000" height="10000" fill="red"/></svg>"#;
const EMBEDDED_REF_SVG: &[u8] = include_bytes!("fixtures/images/embedded-image.svg");

const SCALES: [f32; 4] = [1.0, 1.25, 2.0, 3.0];

type Draw = Box<dyn Fn(&mut Window, &mut App) -> AnyElement>;

struct Page(Option<Draw>);

impl Render for Page {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match &self.0 {
            Some(draw) => draw(window, cx),
            None => div().into_any_element(),
        }
    }
}

struct SvgFixture {
    cx: HeadlessAppContext,
    probe: ImageProbe,
    window: WindowHandle<Page>,
}

impl SvgFixture {
    fn with_assets(assets: Arc<dyn AssetSource>) -> Self {
        let mut cx = HeadlessAppContext::with_asset_source(Arc::new(NoopTextSystem), assets);
        let probe = cx.update(|cx| {
            yard_ui::init(cx);
            ImageProbe::install(cx)
        });
        let window = cx
            .open_window(size(px(640.), px(480.)), |_, cx| cx.new(|_| Page(None)))
            .unwrap();
        Self { cx, probe, window }
    }

    fn set_scale(&mut self, scale: f32) {
        self.cx
            .simulate_window_scale_factor_change(self.window.into(), scale);
    }

    fn set_font_size(&mut self, font: f32) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(
            &path,
            serde_json::json!({
                "theme": { "ui_density": "default", "ui_font_size": font, "mode": "dark" }
            })
            .to_string(),
        )
        .unwrap();
        self.cx
            .update_window(self.window.into(), |_, window, cx| {
                yard_settings::init(cx);
                yard_settings::load(cx, path);
                yard_ui::apply_theme_setting(cx);
                window.set_rem_size(yard_ui::ui_font_size(cx));
            })
            .unwrap();
    }

    fn set_memory_limit(&mut self, memory_bytes: usize) {
        self.cx.update(|cx| {
            install_remote_images_for_test(
                cx,
                None,
                Arc::new(|_| {
                    Box::pin(async { Err(std::io::Error::other("unexpected network call").into()) })
                }),
                Arc::new(|| SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000)),
                RemoteImageLimits {
                    memory_bytes,
                    ..RemoteImageLimits::default()
                },
            );
        });
    }

    fn replace(&mut self, body: Draw) {
        self.cx.update(|cx| {
            self.window.entity(cx).unwrap().update(cx, |page, cx| {
                page.0 = Some(body);
                cx.notify();
            });
        });
    }

    fn draw(&mut self) {
        self.cx
            .update_window(self.window.into(), |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })
            .unwrap();
    }

    fn settle(&mut self) {
        self.draw();
        self.cx.run_until_parked();
        self.draw();
    }

    fn advance(&mut self, time: Duration) {
        self.cx.advance_clock(time);
        self.settle();
    }

    fn snapshot(&self, id: &'static str) -> ImageSnapshot {
        self.probe.snapshot(id).expect("component painted")
    }
}

struct CountingAssets {
    items: HashMap<&'static str, Cow<'static, [u8]>>,
    calls: Mutex<HashMap<String, usize>>,
}

impl CountingAssets {
    fn new(entries: impl IntoIterator<Item = (&'static str, &'static [u8])>) -> Self {
        Self {
            items: entries
                .into_iter()
                .map(|(k, v)| (k, Cow::Borrowed(v)))
                .collect(),
            calls: Mutex::default(),
        }
    }

    fn with_owned(mut self, name: &'static str, data: Vec<u8>) -> Self {
        self.items.insert(name, Cow::Owned(data));
        self
    }

    fn calls(&self, name: &str) -> usize {
        self.calls.lock().unwrap().get(name).copied().unwrap_or(0)
    }
}

impl AssetSource for CountingAssets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        if path.starts_with("icons/") {
            return yard_ui::Assets.load(path);
        }
        *self
            .calls
            .lock()
            .unwrap()
            .entry(path.to_owned())
            .or_default() += 1;
        Ok(self.items.get(path).cloned())
    }

    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

fn raster(
    snapshot: &ImageSnapshot,
) -> (Bounds<Pixels>, Bounds<Pixels>, Size<DevicePixels>, [u8; 4]) {
    let Paint::Raster {
        bounds,
        clip,
        pixels,
        rgba_at_origin,
        ..
    } = snapshot.paint
    else {
        panic!("expected raster paint, got {:?}", snapshot.paint);
    };
    (bounds, clip, pixels, rgba_at_origin)
}

fn dp(width: i32, height: i32) -> Size<DevicePixels> {
    size(DevicePixels(width), DevicePixels(height))
}

fn psize(width: f32, height: f32) -> Size<Pixels> {
    size(px(width), px(height))
}

#[derive(Clone, Copy, Debug)]
enum Fit {
    Contain,
    Cover,
    Fill,
    ScaleDown,
    None,
}

impl Fit {
    fn to_object_fit(self) -> ObjectFit {
        match self {
            Self::Contain => ObjectFit::Contain,
            Self::Cover => ObjectFit::Cover,
            Self::Fill => ObjectFit::Fill,
            Self::ScaleDown => ObjectFit::ScaleDown,
            Self::None => ObjectFit::None,
        }
    }
}

struct PixelCase {
    asset: &'static str,
    box_space: (Space, Space),
    fit: Fit,
    size: (f32, f32),
    offset: (f32, f32),
    pixels: [(i32, i32); 4],
    clipped: bool,
}

const fn pixel_case(
    asset: &'static str,
    box_space: (Space, Space),
    fit: Fit,
    size: (f32, f32),
    offset: (f32, f32),
    pixels: [(i32, i32); 4],
    clipped: bool,
) -> PixelCase {
    PixelCase {
        asset,
        box_space,
        fit,
        size,
        offset,
        pixels,
        clipped,
    }
}

struct AvatarCase {
    asset: &'static str,
    avatar_size: AvatarSize,
    side: f32,
    size: (f32, f32),
    offset: (f32, f32),
    pixels: [(i32, i32); 4],
}

const fn avatar_case(
    asset: &'static str,
    avatar_size: AvatarSize,
    side: f32,
    size: (f32, f32),
    offset: (f32, f32),
    pixels: [(i32, i32); 4],
) -> AvatarCase {
    AvatarCase {
        asset,
        avatar_size,
        side,
        size,
        offset,
        pixels,
    }
}

#[test]
fn svg_asset_pixels_match_fit_times_scale_rounded_up_and_bounds_stay_constant() {
    let assets = Arc::new(CountingAssets::new([
        ("sample/square.svg", SQUARE_9),
        ("sample/wide.svg", WIDE_10X5),
        ("sample/big-square.svg", BIG_SQUARE_65),
        ("sample/big-wide.svg", BIG_WIDE_100X50),
    ]));

    // Every expected fitted logical size and offset is computed directly from the
    // file's own dimensions and GPUI's ObjectFit::get_bounds. Expected pixel sizes
    // are fitted_size * scale, rounded up on each side.
    let cases = [
        // Square 9x9 (smaller) in 16x16.
        pixel_case(
            "sample/square.svg",
            (Space::S16, Space::S16),
            Fit::Contain,
            (16., 16.),
            (0., 0.),
            [(16, 16), (20, 20), (32, 32), (48, 48)],
            false,
        ),
        pixel_case(
            "sample/square.svg",
            (Space::S16, Space::S16),
            Fit::Cover,
            (16., 16.),
            (0., 0.),
            [(16, 16), (20, 20), (32, 32), (48, 48)],
            true,
        ),
        pixel_case(
            "sample/square.svg",
            (Space::S16, Space::S16),
            Fit::Fill,
            (16., 16.),
            (0., 0.),
            [(16, 16), (20, 20), (32, 32), (48, 48)],
            false,
        ),
        // 9 * 1.25 = 11.25 -> ceil = 12 (catches round/floor).
        pixel_case(
            "sample/square.svg",
            (Space::S16, Space::S16),
            Fit::ScaleDown,
            (9., 9.),
            (3.5, 3.5),
            [(9, 9), (12, 12), (18, 18), (27, 27)],
            false,
        ),
        pixel_case(
            "sample/square.svg",
            (Space::S16, Space::S16),
            Fit::None,
            (9., 9.),
            (0., 0.),
            [(9, 9), (12, 12), (18, 18), (27, 27)],
            false,
        ),
        // Square 9x9 (smaller) in 48x32.
        pixel_case(
            "sample/square.svg",
            (Space::S48, Space::S32),
            Fit::Contain,
            (32., 32.),
            (8., 0.),
            [(32, 32), (40, 40), (64, 64), (96, 96)],
            false,
        ),
        pixel_case(
            "sample/square.svg",
            (Space::S48, Space::S32),
            Fit::Cover,
            (48., 48.),
            (0., -8.),
            [(48, 48), (60, 60), (96, 96), (144, 144)],
            true,
        ),
        pixel_case(
            "sample/square.svg",
            (Space::S48, Space::S32),
            Fit::Fill,
            (48., 32.),
            (0., 0.),
            [(48, 32), (60, 40), (96, 64), (144, 96)],
            false,
        ),
        pixel_case(
            "sample/square.svg",
            (Space::S48, Space::S32),
            Fit::ScaleDown,
            (9., 9.),
            (19.5, 11.5),
            [(9, 9), (12, 12), (18, 18), (27, 27)],
            false,
        ),
        pixel_case(
            "sample/square.svg",
            (Space::S48, Space::S32),
            Fit::None,
            (9., 9.),
            (0., 0.),
            [(9, 9), (12, 12), (18, 18), (27, 27)],
            false,
        ),
        // Wide 10x5 (2:1, smaller) in 16x16.
        pixel_case(
            "sample/wide.svg",
            (Space::S16, Space::S16),
            Fit::Contain,
            (16., 8.),
            (0., 4.),
            [(16, 8), (20, 10), (32, 16), (48, 24)],
            false,
        ),
        pixel_case(
            "sample/wide.svg",
            (Space::S16, Space::S16),
            Fit::Cover,
            (32., 16.),
            (-8., 0.),
            [(32, 16), (40, 20), (64, 32), (96, 48)],
            true,
        ),
        pixel_case(
            "sample/wide.svg",
            (Space::S16, Space::S16),
            Fit::Fill,
            (16., 16.),
            (0., 0.),
            [(16, 16), (20, 20), (32, 32), (48, 48)],
            false,
        ),
        // 10 * 1.25 = 12.5 -> 13; 5 * 1.25 = 6.25 -> ceil = 7 (catches round/floor).
        pixel_case(
            "sample/wide.svg",
            (Space::S16, Space::S16),
            Fit::ScaleDown,
            (10., 5.),
            (3., 5.5),
            [(10, 5), (13, 7), (20, 10), (30, 15)],
            false,
        ),
        pixel_case(
            "sample/wide.svg",
            (Space::S16, Space::S16),
            Fit::None,
            (10., 5.),
            (0., 0.),
            [(10, 5), (13, 7), (20, 10), (30, 15)],
            false,
        ),
        // Wide 10x5 (2:1, smaller) in 48x32.
        pixel_case(
            "sample/wide.svg",
            (Space::S48, Space::S32),
            Fit::Contain,
            (48., 24.),
            (0., 4.),
            [(48, 24), (60, 30), (96, 48), (144, 72)],
            false,
        ),
        pixel_case(
            "sample/wide.svg",
            (Space::S48, Space::S32),
            Fit::Cover,
            (64., 32.),
            (-8., 0.),
            [(64, 32), (80, 40), (128, 64), (192, 96)],
            true,
        ),
        pixel_case(
            "sample/wide.svg",
            (Space::S48, Space::S32),
            Fit::Fill,
            (48., 32.),
            (0., 0.),
            [(48, 32), (60, 40), (96, 64), (144, 96)],
            false,
        ),
        pixel_case(
            "sample/wide.svg",
            (Space::S48, Space::S32),
            Fit::ScaleDown,
            (10., 5.),
            (19., 13.5),
            [(10, 5), (13, 7), (20, 10), (30, 15)],
            false,
        ),
        pixel_case(
            "sample/wide.svg",
            (Space::S48, Space::S32),
            Fit::None,
            (10., 5.),
            (0., 0.),
            [(10, 5), (13, 7), (20, 10), (30, 15)],
            false,
        ),
        // ScaleDown and None for SVGs larger than both boxes.
        // 65 * 1.25 = 81.25 -> 82.
        pixel_case(
            "sample/big-square.svg",
            (Space::S16, Space::S16),
            Fit::ScaleDown,
            (16., 16.),
            (0., 0.),
            [(16, 16), (20, 20), (32, 32), (48, 48)],
            false,
        ),
        pixel_case(
            "sample/big-square.svg",
            (Space::S16, Space::S16),
            Fit::None,
            (65., 65.),
            (0., 0.),
            [(65, 65), (82, 82), (130, 130), (195, 195)],
            true,
        ),
        pixel_case(
            "sample/big-square.svg",
            (Space::S48, Space::S32),
            Fit::ScaleDown,
            (32., 32.),
            (8., 0.),
            [(32, 32), (40, 40), (64, 64), (96, 96)],
            false,
        ),
        pixel_case(
            "sample/big-square.svg",
            (Space::S48, Space::S32),
            Fit::None,
            (65., 65.),
            (0., 0.),
            [(65, 65), (82, 82), (130, 130), (195, 195)],
            true,
        ),
        // 100 * 1.25 = 125; 50 * 1.25 = 62.5 -> 63.
        pixel_case(
            "sample/big-wide.svg",
            (Space::S16, Space::S16),
            Fit::ScaleDown,
            (16., 8.),
            (0., 4.),
            [(16, 8), (20, 10), (32, 16), (48, 24)],
            false,
        ),
        pixel_case(
            "sample/big-wide.svg",
            (Space::S16, Space::S16),
            Fit::None,
            (100., 50.),
            (0., 0.),
            [(100, 50), (125, 63), (200, 100), (300, 150)],
            true,
        ),
        pixel_case(
            "sample/big-wide.svg",
            (Space::S48, Space::S32),
            Fit::ScaleDown,
            (48., 24.),
            (0., 4.),
            [(48, 24), (60, 30), (96, 48), (144, 72)],
            false,
        ),
        pixel_case(
            "sample/big-wide.svg",
            (Space::S48, Space::S32),
            Fit::None,
            (100., 50.),
            (0., 0.),
            [(100, 50), (125, 63), (200, 100), (300, 150)],
            true,
        ),
    ];

    let mut fixture = SvgFixture::with_assets(assets);
    for case in &cases {
        let (bw, bh) = case.box_space;
        let box_size = match (bw, bh) {
            (Space::S16, Space::S16) => psize(16., 16.),
            (Space::S48, Space::S32) => psize(48., 32.),
            _ => unreachable!(),
        };
        let mut scale1_bounds = None;
        for (scale, &(pw, ph)) in SCALES.iter().zip(case.pixels.iter()) {
            let asset = case.asset;
            let fit = case.fit;
            fixture.set_scale(*scale);
            fixture.replace(Box::new(move |_, _| {
                Image::new(ImageSource::Asset(asset.into()))
                    .decorative()
                    .id("svg")
                    .size(bw, bh)
                    .fit(fit.to_object_fit())
                    .into_any_element()
            }));
            fixture.settle();
            let snapshot = fixture.snapshot("svg");
            let label = format!("{asset} box=({bw:?},{bh:?}) fit={fit:?} scale={scale}");
            assert_eq!(snapshot.bounds.size, box_size, "{label}");
            let (image_bounds, clip, pixels, _) = raster(&snapshot);
            assert_eq!(pixels, dp(pw, ph), "{label}");
            assert_eq!(
                image_bounds.size,
                psize(case.size.0, case.size.1),
                "{label}"
            );
            assert_eq!(
                image_bounds.origin - snapshot.bounds.origin,
                point(px(case.offset.0), px(case.offset.1)),
                "{label}"
            );
            if case.clipped {
                assert_eq!(clip, snapshot.bounds, "{label}");
            }
            match scale1_bounds {
                None => scale1_bounds = Some(image_bounds),
                Some(first) => {
                    assert_eq!(image_bounds, first, "bounds changed across scale: {label}")
                }
            }
        }
    }
}

#[test]
fn avatar_svg_asset_scales_cover_pixels_and_keeps_constant_bounds() {
    let assets = Arc::new(CountingAssets::new([
        ("sample/square.svg", SQUARE_9),
        ("sample/wide.svg", WIDE_10X5),
    ]));
    let cases = [
        avatar_case(
            "sample/square.svg",
            AvatarSize::Small,
            16.,
            (16., 16.),
            (0., 0.),
            [(16, 16), (20, 20), (32, 32), (48, 48)],
        ),
        avatar_case(
            "sample/square.svg",
            AvatarSize::Medium,
            24.,
            (24., 24.),
            (0., 0.),
            [(24, 24), (30, 30), (48, 48), (72, 72)],
        ),
        avatar_case(
            "sample/square.svg",
            AvatarSize::Large,
            32.,
            (32., 32.),
            (0., 0.),
            [(32, 32), (40, 40), (64, 64), (96, 96)],
        ),
        avatar_case(
            "sample/wide.svg",
            AvatarSize::Small,
            16.,
            (32., 16.),
            (-8., 0.),
            [(32, 16), (40, 20), (64, 32), (96, 48)],
        ),
        avatar_case(
            "sample/wide.svg",
            AvatarSize::Medium,
            24.,
            (48., 24.),
            (-12., 0.),
            [(48, 24), (60, 30), (96, 48), (144, 72)],
        ),
        avatar_case(
            "sample/wide.svg",
            AvatarSize::Large,
            32.,
            (64., 32.),
            (-16., 0.),
            [(64, 32), (80, 40), (128, 64), (192, 96)],
        ),
    ];

    let mut fixture = SvgFixture::with_assets(assets);
    for case in &cases {
        let mut scale1_bounds = None;
        for (scale, &(pw, ph)) in SCALES.iter().zip(case.pixels.iter()) {
            let asset = case.asset;
            let avatar_size = case.avatar_size;
            fixture.set_scale(*scale);
            fixture.replace(Box::new(move |_, _| {
                Avatar::new("Ada Lovelace")
                    .id("avatar")
                    .size(avatar_size)
                    .image(ImageSource::Asset(asset.into()))
                    .into_any_element()
            }));
            fixture.settle();
            let snapshot = fixture.snapshot("avatar");
            let label = format!("{asset} avatar={avatar_size:?} scale={scale}");
            assert_eq!(snapshot.bounds.size, psize(case.side, case.side), "{label}");
            let (image_bounds, clip, pixels, _) = raster(&snapshot);
            assert_eq!(pixels, dp(pw, ph), "{label}");
            assert_eq!(
                image_bounds.size,
                psize(case.size.0, case.size.1),
                "{label}"
            );
            assert_eq!(
                image_bounds.origin - snapshot.bounds.origin,
                point(px(case.offset.0), px(case.offset.1)),
                "{label}"
            );
            assert_eq!(clip, snapshot.bounds, "{label}");
            match scale1_bounds {
                None => scale1_bounds = Some(image_bounds),
                Some(first) => {
                    assert_eq!(image_bounds, first, "bounds changed across scale: {label}")
                }
            }
        }
    }
}

#[test]
fn large_svg_respects_result_limits_and_none_uses_own_size() {
    let assets = Arc::new(CountingAssets::new([
        ("sample/huge-wide.svg", HUGE_8192X2048),
        ("sample/huge-square.svg", HUGE_5000X5000),
    ]));
    let mut fixture = SvgFixture::with_assets(assets);
    fixture.set_scale(2.0);

    // 8192x2048 with None: bounds stay the file's own size; pixels capped to 4096x1024.
    fixture.replace(Box::new(|_, _| {
        Image::new(ImageSource::Asset("sample/huge-wide.svg".into()))
            .decorative()
            .id("huge-wide")
            .size(Space::S32, Space::S24)
            .fit(ObjectFit::None)
            .into_any_element()
    }));
    fixture.settle();
    let (image_bounds, _, pixels, rgba) = raster(&fixture.snapshot("huge-wide"));
    assert_eq!(rgba, RED);
    assert_eq!(image_bounds.size, psize(8192., 2048.));
    assert_eq!(pixels, dp(4096, 1024));
    assert!(fixture.probe.refusals().is_empty());

    // 5000x5000 with None: 32 MiB limit binds before 4096 side limit -> 2896x2896 pixels.
    fixture.replace(Box::new(|_, _| {
        Image::new(ImageSource::Asset("sample/huge-square.svg".into()))
            .decorative()
            .id("huge-square")
            .size(Space::S32, Space::S24)
            .fit(ObjectFit::None)
            .into_any_element()
    }));
    fixture.settle();
    let (image_bounds, _, pixels, _) = raster(&fixture.snapshot("huge-square"));
    assert_eq!(image_bounds.size, psize(5000., 5000.));
    let pw = pixels.width.0;
    let ph = pixels.height.0;
    assert!(pw > 0 && ph > 0 && pw.max(ph) <= 4096, "pixels={pixels:?}");
    assert!(
        i64::from(pw) * i64::from(ph) * 4 <= 32 * 1024 * 1024,
        "pixels={pixels:?} exceeds 32 MiB"
    );
    let ratio_diff = (f64::from(pw) / f64::from(ph) - 1.0).abs();
    assert!(ratio_diff < 0.01, "aspect drifted: {pixels:?}");
    assert!(fixture.probe.refusals().is_empty());

    // 8192x2048 in a 48x48 box with Contain at scale 2: pixels match the box, not 4096.
    fixture.replace(Box::new(|_, _| {
        Image::new(ImageSource::Asset("sample/huge-wide.svg".into()))
            .decorative()
            .id("small-box")
            .size(Space::S48, Space::S48)
            .fit(ObjectFit::Contain)
            .into_any_element()
    }));
    fixture.settle();
    let (image_bounds, _, pixels, _) = raster(&fixture.snapshot("small-box"));
    assert_eq!(image_bounds.size, psize(48., 12.));
    assert_eq!(pixels, dp(96, 24));
}

#[test]
fn scale_change_keeps_old_picture_at_new_bounds_until_ready_even_after_delay() {
    let assets = Arc::new(CountingAssets::new([("sample/wide.svg", WIDE_10X5)]));
    let mut fixture = SvgFixture::with_assets(assets);
    fixture.set_scale(1.0);
    fixture.replace(Box::new(|_, _| {
        Image::new(ImageSource::Asset("sample/wide.svg".into()))
            .decorative()
            .id("svg")
            .size(Space::S48, Space::S32)
            .fit(ObjectFit::Contain)
            .into_any_element()
    }));
    fixture.settle();
    let (bounds, _, pixels, _) = raster(&fixture.snapshot("svg"));
    assert_eq!(bounds.size, psize(48., 24.));
    assert_eq!(pixels, dp(48, 24));

    fixture.probe.pause_decodes();
    fixture.set_scale(3.0);
    fixture.draw();
    let (bounds, _, pixels, _) = raster(&fixture.snapshot("svg"));
    assert_eq!(bounds.size, psize(48., 24.));
    assert_eq!(pixels, dp(48, 24));

    fixture.advance(PLACEHOLDER_DELAY);
    let (bounds, _, pixels, _) = raster(&fixture.snapshot("svg"));
    assert_eq!(bounds.size, psize(48., 24.));
    assert_eq!(pixels, dp(48, 24));

    fixture.advance(PLACEHOLDER_DELAY);
    let (bounds, _, pixels, _) = raster(&fixture.snapshot("svg"));
    assert_eq!(bounds.size, psize(48., 24.));
    assert_eq!(pixels, dp(48, 24));

    fixture.probe.resume_decodes();
    fixture.settle();
    let (bounds, _, pixels, _) = raster(&fixture.snapshot("svg"));
    assert_eq!(bounds.size, psize(48., 24.));
    assert_eq!(pixels, dp(144, 72));
}

#[test]
fn font_size_change_keeps_old_picture_at_new_bounds_until_ready_even_after_delay() {
    let assets = Arc::new(CountingAssets::new([("sample/wide.svg", WIDE_10X5)]));
    let mut fixture = SvgFixture::with_assets(assets);
    fixture.set_scale(2.0);
    fixture.replace(Box::new(|_, _| {
        Image::new(ImageSource::Asset("sample/wide.svg".into()))
            .decorative()
            .id("svg")
            .size(Space::S32, Space::S32)
            .fit(ObjectFit::Contain)
            .into_any_element()
    }));
    fixture.settle();
    let (bounds, _, pixels, _) = raster(&fixture.snapshot("svg"));
    assert_eq!(bounds.size, psize(32., 16.));
    assert_eq!(pixels, dp(64, 32));

    fixture.probe.pause_decodes();
    fixture.set_font_size(24.);
    fixture.draw();
    let (bounds, _, pixels, _) = raster(&fixture.snapshot("svg"));
    assert_eq!(bounds.size, psize(48., 24.));
    assert_eq!(pixels, dp(64, 32));

    fixture.advance(PLACEHOLDER_DELAY);
    let (bounds, _, pixels, _) = raster(&fixture.snapshot("svg"));
    assert_eq!(bounds.size, psize(48., 24.));
    assert_eq!(pixels, dp(64, 32));

    fixture.probe.resume_decodes();
    fixture.settle();
    let (bounds, _, pixels, _) = raster(&fixture.snapshot("svg"));
    assert_eq!(bounds.size, psize(48., 24.));
    assert_eq!(pixels, dp(96, 48));
}

#[test]
fn fit_change_keeps_old_picture_at_new_bounds_until_ready_even_after_delay() {
    let assets = Arc::new(CountingAssets::new([("sample/wide.svg", WIDE_10X5)]));
    let mut fixture = SvgFixture::with_assets(assets);
    fixture.set_scale(2.0);
    let fit = Rc::new(Cell::new(Fit::Contain));
    let f = fit.clone();
    fixture.replace(Box::new(move |_, _| {
        Image::new(ImageSource::Asset("sample/wide.svg".into()))
            .decorative()
            .id("svg")
            .size(Space::S32, Space::S32)
            .fit(f.get().to_object_fit())
            .into_any_element()
    }));
    fixture.settle();
    let (bounds, _, pixels, _) = raster(&fixture.snapshot("svg"));
    assert_eq!(bounds.size, psize(32., 16.));
    assert_eq!(pixels, dp(64, 32));

    fixture.probe.pause_decodes();
    fit.set(Fit::Cover);
    fixture.draw();
    let (bounds, clip, pixels, _) = raster(&fixture.snapshot("svg"));
    assert_eq!(bounds.size, psize(64., 32.));
    assert_eq!(clip.size, psize(32., 32.));
    assert_eq!(pixels, dp(64, 32));

    fixture.advance(PLACEHOLDER_DELAY);
    let (bounds, clip, pixels, _) = raster(&fixture.snapshot("svg"));
    assert_eq!(bounds.size, psize(64., 32.));
    assert_eq!(clip.size, psize(32., 32.));
    assert_eq!(pixels, dp(64, 32));

    fixture.probe.resume_decodes();
    fixture.settle();
    let (bounds, clip, pixels, _) = raster(&fixture.snapshot("svg"));
    assert_eq!(bounds.size, psize(64., 32.));
    assert_eq!(clip.size, psize(32., 32.));
    assert_eq!(pixels, dp(128, 64));
}

#[test]
fn two_quick_changes_finished_out_of_order_keep_the_last_size() {
    let assets = Arc::new(CountingAssets::new([("sample/wide.svg", WIDE_10X5)]));
    let mut fixture = SvgFixture::with_assets(assets);
    fixture.set_scale(2.0);
    let side = Rc::new(Cell::new(Space::S16));
    let s = side.clone();
    fixture.replace(Box::new(move |_, _| {
        Image::new(ImageSource::Asset("sample/wide.svg".into()))
            .decorative()
            .id("svg")
            .size(s.get(), s.get())
            .fit(ObjectFit::Contain)
            .into_any_element()
    }));
    fixture.settle();
    let (_, _, pixels, _) = raster(&fixture.snapshot("svg"));
    assert_eq!(pixels, dp(32, 16));

    fixture.probe.pause_completions();
    side.set(Space::S32);
    fixture.settle();
    let [mid] = fixture
        .probe
        .waiting_completions()
        .try_into()
        .expect("middle size waiting for completion");

    side.set(Space::S48);
    fixture.settle();
    let last = fixture
        .probe
        .waiting_completions()
        .into_iter()
        .find(|ticket| *ticket != mid)
        .expect("last size waiting for completion");

    // Finish the last change first, then let the earlier change arrive late.
    fixture.probe.release_completion(last);
    fixture.settle();
    let (bounds, _, pixels, _) = raster(&fixture.snapshot("svg"));
    assert_eq!(bounds.size, psize(48., 24.));
    assert_eq!(pixels, dp(96, 48));

    fixture.probe.release_completion(mid);
    fixture.settle();
    let (bounds, _, pixels, _) = raster(&fixture.snapshot("svg"));
    assert_eq!(bounds.size, psize(48., 24.));
    assert_eq!(pixels, dp(96, 48));
}

#[test]
fn dropping_svg_while_resize_decode_is_pending_leaves_nothing_waiting() {
    let assets = Arc::new(CountingAssets::new([("sample/wide.svg", WIDE_10X5)]));
    let mut fixture = SvgFixture::with_assets(assets);
    fixture.set_scale(2.0);
    let side = Rc::new(Cell::new(Space::S16));
    let s = side.clone();
    fixture.replace(Box::new(move |_, _| {
        Image::new(ImageSource::Asset("sample/wide.svg".into()))
            .decorative()
            .id("svg")
            .size(s.get(), s.get())
            .fit(ObjectFit::Contain)
            .into_any_element()
    }));
    fixture.settle();
    assert_eq!(raster(&fixture.snapshot("svg")).2, dp(32, 16));

    fixture.probe.pause_decodes();
    side.set(Space::S48);
    fixture.settle();
    assert_eq!(fixture.probe.waiting_decodes().len(), 1);

    fixture.replace(Box::new(|_, _| div().into_any_element()));
    fixture.settle();
    assert!(fixture.probe.waiting_decodes().is_empty());
    assert!(fixture.probe.waiting_completions().is_empty());

    fixture.probe.resume_decodes();
    fixture.settle();
    assert!(fixture.probe.waiting_decodes().is_empty());
    assert!(fixture.probe.waiting_completions().is_empty());
}

#[test]
fn svg_sharing_loads_once_per_size_and_reuses_cached_sizes_immediately() {
    let assets = Arc::new(CountingAssets::new([("sample/wide.svg", WIDE_10X5)]));
    let mut fixture = SvgFixture::with_assets(assets.clone());
    fixture.set_scale(2.0);

    // Two images of the same size share one load and decode.
    fixture.replace(Box::new(|_, _| {
        div()
            .child(
                Image::new(ImageSource::Asset("sample/wide.svg".into()))
                    .decorative()
                    .id("first")
                    .size(Space::S16, Space::S16)
                    .fit(ObjectFit::Contain),
            )
            .child(
                Image::new(ImageSource::Asset("sample/wide.svg".into()))
                    .decorative()
                    .id("second")
                    .size(Space::S16, Space::S16)
                    .fit(ObjectFit::Contain),
            )
            .into_any_element()
    }));
    fixture.settle();
    assert_eq!(raster(&fixture.snapshot("first")).2, dp(32, 16));
    assert_eq!(raster(&fixture.snapshot("second")).2, dp(32, 16));
    assert_eq!(assets.calls("sample/wide.svg"), 1);
    assert_eq!(fixture.probe.decode_starts().len(), 1);

    // Two different sizes load twice.
    fixture.replace(Box::new(|_, _| {
        div()
            .child(
                Image::new(ImageSource::Asset("sample/wide.svg".into()))
                    .decorative()
                    .id("small")
                    .size(Space::S16, Space::S16)
                    .fit(ObjectFit::Contain),
            )
            .child(
                Image::new(ImageSource::Asset("sample/wide.svg".into()))
                    .decorative()
                    .id("large")
                    .size(Space::S48, Space::S48)
                    .fit(ObjectFit::Contain),
            )
            .into_any_element()
    }));
    fixture.settle();
    assert_eq!(raster(&fixture.snapshot("small")).2, dp(32, 16));
    assert_eq!(raster(&fixture.snapshot("large")).2, dp(96, 48));
    assert_eq!(assets.calls("sample/wide.svg"), 2);
    assert_eq!(fixture.probe.decode_starts().len(), 2);

    // Unmount and go back to the first size: paints on the very first frame with no decode.
    fixture.replace(Box::new(|_, _| div().into_any_element()));
    fixture.settle();
    fixture.replace(Box::new(|_, _| {
        Image::new(ImageSource::Asset("sample/wide.svg".into()))
            .decorative()
            .id("back")
            .size(Space::S16, Space::S16)
            .fit(ObjectFit::Contain)
            .into_any_element()
    }));
    fixture.draw();
    assert_eq!(raster(&fixture.snapshot("back")).2, dp(32, 16));
    assert_eq!(assets.calls("sample/wide.svg"), 2);
    assert_eq!(fixture.probe.decode_starts().len(), 2);
}

#[test]
fn png_asset_decodes_once_across_sizes_and_scales() {
    let assets = Arc::new(CountingAssets::new([("sample/red.png", PNG)]));
    let mut fixture = SvgFixture::with_assets(assets.clone());

    fixture.set_scale(1.0);
    fixture.replace(Box::new(|_, _| {
        div()
            .child(
                Image::new(ImageSource::Asset("sample/red.png".into()))
                    .decorative()
                    .id("small")
                    .size(Space::S16, Space::S16),
            )
            .child(
                Image::new(ImageSource::Asset("sample/red.png".into()))
                    .decorative()
                    .id("large")
                    .size(Space::S48, Space::S48),
            )
            .into_any_element()
    }));
    fixture.settle();
    assert_eq!(raster(&fixture.snapshot("small")).2, dp(4, 2));
    assert_eq!(raster(&fixture.snapshot("large")).2, dp(4, 2));
    assert_eq!(assets.calls("sample/red.png"), 1);
    assert_eq!(fixture.probe.decode_starts().len(), 1);

    fixture.set_scale(3.0);
    fixture.settle();
    assert_eq!(raster(&fixture.snapshot("small")).2, dp(4, 2));
    assert_eq!(raster(&fixture.snapshot("large")).2, dp(4, 2));
    assert_eq!(assets.calls("sample/red.png"), 1);
    assert_eq!(fixture.probe.decode_starts().len(), 1);
}

#[test]
fn two_windows_with_different_scales_get_their_own_svg_pixels() {
    let assets = Arc::new(CountingAssets::new([("sample/wide.svg", WIDE_10X5)]));
    let mut fixture = SvgFixture::with_assets(assets);
    fixture.set_scale(1.0);
    fixture.replace(Box::new(|_, _| {
        Image::new(ImageSource::Asset("sample/wide.svg".into()))
            .decorative()
            .id("win1")
            .size(Space::S32, Space::S32)
            .fit(ObjectFit::Contain)
            .into_any_element()
    }));
    fixture.settle();

    let win2 = fixture
        .cx
        .open_window(size(px(320.), px(240.)), |_, cx| {
            cx.new(|_| {
                Page(Some(Box::new(|_, _| {
                    Image::new(ImageSource::Asset("sample/wide.svg".into()))
                        .decorative()
                        .id("win2")
                        .size(Space::S32, Space::S32)
                        .fit(ObjectFit::Contain)
                        .into_any_element()
                })))
            })
        })
        .unwrap();
    fixture
        .cx
        .simulate_window_scale_factor_change(win2.into(), 3.0);
    fixture
        .cx
        .update_window(win2.into(), |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
    fixture.cx.run_until_parked();
    fixture
        .cx
        .update_window(win2.into(), |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
    fixture.draw();

    assert_eq!(raster(&fixture.snapshot("win1")).2, dp(32, 16));
    assert_eq!(raster(&fixture.snapshot("win2")).2, dp(96, 48));
    assert_eq!(fixture.probe.decode_starts().len(), 2);
}

#[test]
fn memory_limit_counts_and_evicts_svg_sizes_independently() {
    let assets = Arc::new(CountingAssets::new([("sample/square.svg", SQUARE_9)]));
    let mut fixture = SvgFixture::with_assets(assets);
    fixture.set_scale(1.0);
    // Size A: 16x16x4 = 1024; Size B: 24x24x4 = 2304; Size C: 32x32x4 = 4096.
    // Limit holds A + C (5120), not A + B + C (7424).
    fixture.set_memory_limit(1024 + 4096);

    let mount = |fixture: &mut SvgFixture, step: Space, first_frame_only: bool| {
        fixture.replace(Box::new(|_, _| div().into_any_element()));
        fixture.settle();
        fixture.replace(Box::new(move |_, _| {
            Image::new(ImageSource::Asset("sample/square.svg".into()))
                .decorative()
                .id("svg")
                .size(step, step)
                .fit(ObjectFit::Contain)
                .into_any_element()
        }));
        if first_frame_only {
            fixture.draw();
        } else {
            fixture.settle();
        }
    };

    mount(&mut fixture, Space::S16, false);
    assert_eq!(raster(&fixture.snapshot("svg")).2, dp(16, 16));
    mount(&mut fixture, Space::S24, false);
    assert_eq!(raster(&fixture.snapshot("svg")).2, dp(24, 24));
    assert_eq!(fixture.probe.decode_starts().len(), 2);

    // Touch A so B becomes least recently used.
    mount(&mut fixture, Space::S16, true);
    assert_eq!(raster(&fixture.snapshot("svg")).2, dp(16, 16));
    assert_eq!(fixture.probe.decode_starts().len(), 2);

    // Insert C: must evict B, keeping A and C.
    mount(&mut fixture, Space::S32, false);
    assert_eq!(raster(&fixture.snapshot("svg")).2, dp(32, 32));
    assert_eq!(fixture.probe.decode_starts().len(), 3);

    mount(&mut fixture, Space::S16, true);
    assert_eq!(raster(&fixture.snapshot("svg")).2, dp(16, 16));
    mount(&mut fixture, Space::S32, true);
    assert_eq!(raster(&fixture.snapshot("svg")).2, dp(32, 32));
    assert_eq!(fixture.probe.decode_starts().len(), 3);

    // B was evicted: empty on the first frame, decoded again once settled.
    mount(&mut fixture, Space::S24, true);
    assert!(matches!(fixture.snapshot("svg").paint, Paint::Empty));
    fixture.settle();
    assert_eq!(raster(&fixture.snapshot("svg")).2, dp(24, 24));
    assert_eq!(fixture.probe.decode_starts().len(), 4);
}

#[test]
fn svg_extension_case_and_mismatched_content_follow_contract() {
    let assets = Arc::new(CountingAssets::new([
        ("sample/upper.SVG", SQUARE_9),
        ("sample/mixed.SvG", SQUARE_9),
        ("sample/actually-png.svg", PNG),
        ("sample/actually-svg.dat", WIDE_10X5),
    ]));
    let mut fixture = SvgFixture::with_assets(assets);
    fixture.set_scale(2.0);

    for name in ["sample/upper.SVG", "sample/mixed.SvG"] {
        fixture.replace(Box::new(move |_, _| {
            Image::new(ImageSource::Asset(name.into()))
                .decorative()
                .id("svg")
                .size(Space::S32, Space::S32)
                .fit(ObjectFit::Contain)
                .into_any_element()
        }));
        fixture.settle();
        assert_eq!(raster(&fixture.snapshot("svg")).2, dp(64, 64), "{name}");
    }

    // PNG bytes under a .svg name are shown as a raster at their own pixel size.
    fixture.replace(Box::new(|_, _| {
        Image::new(ImageSource::Asset("sample/actually-png.svg".into()))
            .decorative()
            .id("png-in-svg")
            .size(Space::S32, Space::S24)
            .fit(ObjectFit::Contain)
            .into_any_element()
    }));
    fixture.settle();
    let (_, _, pixels, rgba) = raster(&fixture.snapshot("png-in-svg"));
    assert_eq!(rgba, RED);
    assert_eq!(pixels, dp(4, 2));

    // SVG bytes under another extension are drawn at their own size as today.
    fixture.replace(Box::new(|_, _| {
        Image::new(ImageSource::Asset("sample/actually-svg.dat".into()))
            .decorative()
            .id("svg-in-dat")
            .size(Space::S32, Space::S32)
            .fit(ObjectFit::Contain)
            .into_any_element()
    }));
    fixture.settle();
    let (image_bounds, _, pixels, rgba) = raster(&fixture.snapshot("svg-in-dat"));
    assert_eq!(rgba, RED);
    assert_eq!(pixels, dp(10, 5));
    assert_eq!(image_bounds.size, psize(32., 16.));
}

#[test]
fn refusals_are_unchanged_at_scale_three() {
    let mut oversized = WIDE_10X5.to_vec();
    oversized.resize(ENCODED_LIMIT + 1, b' ');
    let assets = Arc::new(
        CountingAssets::new([
            ("sample/reference.svg", EMBEDDED_REF_SVG),
            ("sample/too-many-pixels.svg", TOO_MANY_PIXELS),
        ])
        .with_owned("sample/oversized.svg", oversized),
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("red.svg");
    std::fs::write(&path, SVG).unwrap();

    let cases = [
        (bytes(SVG), DecodeRefusal::SvgSource),
        (ImageSource::File(path), DecodeRefusal::SvgSource),
        (
            ImageSource::Asset("sample/reference.svg".into()),
            DecodeRefusal::SvgReference,
        ),
        (
            ImageSource::Asset("sample/oversized.svg".into()),
            DecodeRefusal::EncodedSize,
        ),
        (
            ImageSource::Asset("sample/too-many-pixels.svg".into()),
            DecodeRefusal::DecodedSize,
        ),
    ];

    for (source, expected_refusal) in cases {
        let mut fixture = SvgFixture::with_assets(assets.clone());
        fixture.set_scale(3.0);
        fixture.replace(Box::new(move |_, _| {
            Image::new(source.clone())
                .decorative()
                .id("refused")
                .size(Space::S16, Space::S16)
                .into_any_element()
        }));
        fixture.settle();
        assert!(matches!(fixture.snapshot("refused").paint, Paint::Fallback));
        assert_eq!(fixture.probe.refusals(), [expected_refusal]);
        assert!(fixture.probe.decode_starts().is_empty());
    }
}

struct ToggleSvgAsset {
    available: AtomicBool,
    calls: AtomicUsize,
}

impl AssetSource for ToggleSvgAsset {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        if path.starts_with("icons/") {
            return yard_ui::Assets.load(path);
        }
        if path == "sample/retry.svg" {
            self.calls.fetch_add(1, Ordering::SeqCst);
            return Ok(self
                .available
                .load(Ordering::SeqCst)
                .then_some(Cow::Borrowed(WIDE_10X5)));
        }
        Ok(None)
    }

    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

#[test]
fn retry_of_missing_svg_asset_loads_at_the_right_size() {
    let assets = Arc::new(ToggleSvgAsset {
        available: AtomicBool::new(false),
        calls: AtomicUsize::new(0),
    });
    let attempt = Rc::new(Cell::new(0usize));
    let a = attempt.clone();
    let mut fixture = SvgFixture::with_assets(assets.clone());
    fixture.set_scale(3.0);
    fixture.replace(Box::new(move |_, _| {
        Image::new(ImageSource::Asset("sample/retry.svg".into()))
            .decorative()
            .id("svg")
            .size(Space::S48, Space::S32)
            .fit(ObjectFit::Contain)
            .retry(a.get())
            .into_any_element()
    }));
    fixture.settle();
    assert!(matches!(fixture.snapshot("svg").paint, Paint::Fallback));
    assert_eq!(assets.calls.load(Ordering::SeqCst), 1);

    assets.available.store(true, Ordering::SeqCst);
    attempt.set(1);
    fixture.settle();
    let (image_bounds, _, pixels, rgba) = raster(&fixture.snapshot("svg"));
    assert_eq!(rgba, RED);
    assert_eq!(image_bounds.size, psize(48., 24.));
    assert_eq!(pixels, dp(144, 72));
    assert_eq!(assets.calls.load(Ordering::SeqCst), 2);
}
