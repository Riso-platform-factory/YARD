#[path = "support/image.rs"]
mod support;

use gpui::{
    AssetSource, IntoElement, ObjectFit, ParentElement, Role, SharedString, div, point, px, size,
};
use std::{borrow::Cow, cell::Cell, rc::Rc, sync::Arc, time::Duration};
use support::{ENCODED_LIMIT, Fixture, JPEG, PNG, SVG, bytes, png_header, solid_png};
use yard_ui::image::test_support::{DecodeRefusal, ImageSnapshot, PLACEHOLDER_DELAY, Paint};
use yard_ui::{Avatar, AvatarSize, IconName, Image, ImageSource, Label, Space};

const ALT: &str = "Red landscape";
const RED: [u8; 4] = [255, 0, 0, 255];

struct Artwork;

impl AssetSource for Artwork {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        if path.starts_with("icons/") {
            return yard_ui::Assets.load(path);
        }
        Ok(match path {
            "sample/red.png" => Some(Cow::Borrowed(PNG)),
            "sample/red.svg" => Some(Cow::Borrowed(SVG)),
            "sample/oversized.png" => Some(Cow::Owned(oversized_png())),
            _ => None,
        })
    }

    fn list(&self, prefix: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(["sample/red.png", "sample/red.svg"]
            .into_iter()
            .filter(|name| name.starts_with(prefix))
            .map(SharedString::new_static)
            .collect())
    }
}

fn picture(source: ImageSource) -> Image {
    Image::new(source)
        .alt(ALT)
        .id("picture")
        .size(Space::S32, Space::S24)
}

fn case(source: ImageSource) -> Fixture {
    Fixture::with_assets(
        Box::new(move |_, _| picture(source.clone()).into_any_element()),
        Arc::new(Artwork),
    )
}

fn pixel(snapshot: &ImageSnapshot) -> [u8; 4] {
    let Paint::Raster { rgba_at_origin, .. } = snapshot.paint else {
        panic!("expected raster paint, got {:?}", snapshot.paint);
    };
    rgba_at_origin
}

#[test]
fn paints_bytes_file_and_application_assets() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("blue.jpg");
    std::fs::write(&path, JPEG).unwrap();
    let mut fixture = case(ImageSource::File(path));
    fixture.settle();
    let [r, g, b, a] = pixel(&fixture.snapshot("picture"));
    assert!(r < 10 && g < 10 && b > 245 && a == 255);

    for source in [
        bytes(PNG),
        ImageSource::Asset("sample/red.png".into()),
        ImageSource::Asset("sample/red.svg".into()),
    ] {
        let mut fixture = case(source);
        fixture.settle();
        assert_eq!(pixel(&fixture.snapshot("picture")), RED);
    }
}

#[test]
fn missing_file_and_asset_paint_the_default_fallback() {
    let dir = tempfile::tempdir().unwrap();
    for source in [
        ImageSource::File(dir.path().join("missing.png")),
        ImageSource::Asset("sample/missing.png".into()),
    ] {
        let mut fixture = case(source);
        fixture.settle();
        assert!(matches!(fixture.snapshot("picture").paint, Paint::Fallback));
    }
}

#[test]
fn replacing_a_pending_source_discards_its_late_completion() {
    let mut fixture = case(bytes(PNG));
    fixture.probe.pause_completions();
    fixture.settle();
    let [old] = fixture
        .probe
        .waiting_completions()
        .try_into()
        .expect("old image decoded but unpublished");
    fixture.replace(Box::new(|_, _| picture(bytes(JPEG)).into_any_element()));
    fixture.settle();
    let replacement = fixture
        .probe
        .waiting_completions()
        .into_iter()
        .find(|ticket| *ticket != old)
        .expect("replacement image decoded but unpublished");
    fixture.probe.release_completion(replacement);
    fixture.settle();
    let blue = pixel(&fixture.snapshot("picture"));
    assert!(blue[2] > 245);
    fixture.probe.release_completion(old);
    fixture.settle();
    assert_eq!(pixel(&fixture.snapshot("picture")), blue);
}

#[test]
fn fit_controls_the_painted_geometry_and_cover_clips_to_the_box() {
    const WIDE: &[u8] = include_bytes!("fixtures/images/wide.png");
    for (fit, input, dimensions, offset, clipped) in [
        (None, PNG, (32., 16.), (0., 4.), false),
        (Some(ObjectFit::Cover), PNG, (48., 24.), (-8., 0.), true),
        (Some(ObjectFit::Fill), PNG, (32., 24.), (0., 0.), false),
        (Some(ObjectFit::ScaleDown), PNG, (4., 2.), (14., 11.), false),
        (
            Some(ObjectFit::ScaleDown),
            WIDE,
            (32., 16.),
            (0., 4.),
            false,
        ),
        (Some(ObjectFit::None), WIDE, (64., 32.), (0., 0.), true),
    ] {
        let mut fixture = Fixture::new(Box::new(move |_, _| {
            let image = picture(bytes(input));
            match &fit {
                None => image,
                Some(ObjectFit::Cover) => image.fit(ObjectFit::Cover),
                Some(ObjectFit::Fill) => image.fit(ObjectFit::Fill),
                Some(ObjectFit::ScaleDown) => image.fit(ObjectFit::ScaleDown),
                Some(ObjectFit::None) => image.fit(ObjectFit::None),
                Some(ObjectFit::Contain) => image.fit(ObjectFit::Contain),
            }
            .into_any_element()
        }));
        fixture.settle();
        let snapshot = fixture.snapshot("picture");
        assert_eq!(snapshot.bounds.size, size(px(32.), px(24.)));
        let Paint::Raster { bounds, clip, .. } = snapshot.paint else {
            panic!("fit case did not paint a raster");
        };
        assert_eq!(bounds.size, size(px(dimensions.0), px(dimensions.1)));
        assert_eq!(
            bounds.origin - snapshot.bounds.origin,
            point(px(offset.0), px(offset.1))
        );
        if clipped {
            assert_eq!(clip, snapshot.bounds);
        }
    }
}

fn named_image(snapshot: &ImageSnapshot, name: &str) {
    let (_, node) = snapshot
        .accessibility
        .as_ref()
        .expect("registered accessibility node");
    assert_eq!(node.role(), Role::Image);
    assert_eq!(node.label(), Some(name));
}

#[test]
fn loading_delay_and_failure_preserve_the_scaled_box_and_accessible_identity() {
    assert!(PLACEHOLDER_DELAY > Duration::from_millis(1));
    assert!(PLACEHOLDER_DELAY <= Duration::from_millis(300));
    for (density, font) in [("compact", 16.), ("default", 16.), ("comfortable", 24.)] {
        let mut fixture = case(bytes(PNG));
        fixture.probe.pause_decodes();
        let expected = fixture.configured_size(Space::S32, Space::S24, density, font);
        fixture.settle();
        let pending = fixture.snapshot("picture");
        assert!(matches!(pending.paint, Paint::Empty));
        assert_eq!(pending.bounds.size, expected);
        named_image(&pending, ALT);
        let node_id = pending.accessibility.as_ref().unwrap().0;

        fixture.advance(PLACEHOLDER_DELAY - Duration::from_millis(1));
        assert!(matches!(fixture.snapshot("picture").paint, Paint::Empty));
        fixture.advance(Duration::from_millis(1));
        let loading = fixture.snapshot("picture");
        assert!(matches!(loading.paint, Paint::Placeholder));
        assert_eq!(loading.bounds.size, expected);
        named_image(&loading, ALT);

        fixture.probe.resume_decodes();
        fixture.settle();
        let loaded = fixture.snapshot("picture");
        assert_eq!(pixel(&loaded), RED);

        fixture.replace(Box::new(|_, _| {
            picture(bytes(b"not an image")).into_any_element()
        }));
        fixture.settle();
        let failed = fixture.snapshot("picture");
        assert!(matches!(failed.paint, Paint::Fallback));
        for snapshot in [loading, loaded, failed] {
            named_image(&snapshot, ALT);
            assert_eq!(snapshot.accessibility.unwrap().0, node_id);
            assert_eq!(snapshot.bounds.size, expected);
        }
    }
}

#[test]
fn caller_supplied_loading_and_error_elements_are_drawn_at_the_right_time() {
    let loading = Rc::new(Cell::new(0));
    let error = Rc::new(Cell::new(0));
    let load_draws = loading.clone();
    let error_draws = error.clone();
    let mut fixture = Fixture::new(Box::new(move |_, _| {
        let load_draws = load_draws.clone();
        let error_draws = error_draws.clone();
        picture(bytes(b"not an image"))
            .with_loading(move || {
                load_draws.set(load_draws.get() + 1);
                Label::new("Preparing").into_any_element()
            })
            .with_fallback(move || {
                error_draws.set(error_draws.get() + 1);
                Label::new("Unavailable").into_any_element()
            })
            .into_any_element()
    }));
    fixture.probe.pause_loads();
    fixture.settle();
    assert_eq!((loading.get(), error.get()), (0, 0));
    fixture.advance(PLACEHOLDER_DELAY);
    assert!(loading.get() > 0);
    assert_eq!(error.get(), 0);
    assert!(matches!(
        fixture.snapshot("picture").paint,
        Paint::CustomLoading
    ));
    let previous = loading.get();
    fixture.probe.resume_loads();
    fixture.settle();
    assert_eq!(loading.get(), previous);
    assert!(error.get() > 0);
    assert!(matches!(
        fixture.snapshot("picture").paint,
        Paint::CustomFallback
    ));
}

fn assert_scaled_raster(
    snapshot: &ImageSnapshot,
    source_width: u32,
    source_height: u32,
    expected_rgba: Option<[u8; 4]>,
) {
    let Paint::Raster {
        bounds,
        rgba_at_origin,
        ..
    } = snapshot.paint
    else {
        panic!("expected raster paint, got {:?}", snapshot.paint);
    };
    if let Some(expected) = expected_rgba {
        assert_eq!(rgba_at_origin, expected);
    }
    let width = f32::from(bounds.size.width).round() as u32;
    let height = f32::from(bounds.size.height).round() as u32;
    assert!(width > 0 && height > 0, "empty raster: {width}x{height}");
    assert!(
        width.max(height) <= 4096,
        "decoded long side {width}x{height} exceeds 4096"
    );
    let decoded_bytes = u64::from(width) * u64::from(height) * 4;
    assert!(
        decoded_bytes <= 32 * 1024 * 1024,
        "decoded size {width}x{height} ({decoded_bytes} bytes) exceeds 32 MiB"
    );
    let source_ratio = source_width as f64 / source_height as f64;
    let decoded_ratio = width as f64 / height as f64;
    assert!(
        (source_ratio - decoded_ratio).abs() < 0.01,
        "aspect ratio drifted: source {source_width}x{source_height} vs decoded {width}x{height}"
    );
}

#[test]
fn twelve_megapixel_photo_decodes_and_scales_within_result_limits() {
    // 4032 × 3024 is ~12.2 MP (~46.5 MiB RGBA unscaled), allowed under the 64 MP decode cap
    // and scaled down within 4096 px long side and 32 MiB decoded.
    let data = solid_png(4032, 3024, [255, 0, 0]);
    let mut fixture = Fixture::new(Box::new(move |_, _| {
        picture(bytes(&data))
            .fit(ObjectFit::None)
            .into_any_element()
    }));
    fixture.settle();
    assert_scaled_raster(&fixture.snapshot("picture"), 4032, 3024, Some(RED));
    assert!(fixture.probe.refusals().is_empty());
}

#[test]
fn compressed_4096_square_decodes_and_scales_within_result_limits() {
    // 4096 × 4096 is 16.8 MP (64 MiB RGBA unscaled), under the 64 MP decode cap.
    const SQUARE_4096: &[u8] = include_bytes!("fixtures/images/compressed-oversize.png");
    let mut fixture = Fixture::new(Box::new(|_, _| {
        picture(bytes(SQUARE_4096))
            .fit(ObjectFit::None)
            .into_any_element()
    }));
    fixture.settle();
    assert_scaled_raster(&fixture.snapshot("picture"), 4096, 4096, None);
    assert!(fixture.probe.refusals().is_empty());
}

#[test]
fn huge_header_is_refused_before_pixel_decode() {
    for side in [8_007, 100_000] {
        assert_pixel_limit(&png_header(side, side));
    }
}

#[test]
fn animated_gif_with_oversized_canvas_is_refused_before_decoding() {
    let mut gif = include_bytes!("fixtures/images/two-frames.gif").to_vec();
    gif[6..8].copy_from_slice(&8_007u16.to_le_bytes());
    gif[8..10].copy_from_slice(&8_007u16.to_le_bytes());
    assert_pixel_limit(&gif);
}

fn assert_pixel_limit(data: &[u8]) {
    let mut fixture = case(bytes(data));
    fixture.settle();
    assert!(matches!(fixture.snapshot("picture").paint, Paint::Fallback));
    assert_eq!(fixture.probe.refusals(), [DecodeRefusal::DecodedSize]);
    assert!(fixture.probe.decode_starts().is_empty());
}

fn intrinsic_snapshot(data: Vec<u8>) -> ImageSnapshot {
    let source = ImageSource::Bytes(data.into());
    let mut fixture = Fixture::new(Box::new(move |_, _| {
        picture(source.clone())
            .fit(ObjectFit::None)
            .into_any_element()
    }));
    fixture.settle();
    assert!(fixture.probe.refusals().is_empty());
    fixture.snapshot("picture")
}

#[test]
fn exactly_sixty_four_megapixels_is_accepted() {
    use image::{
        ExtendedColorType, ImageEncoder,
        codecs::png::{CompressionType, FilterType, PngEncoder},
    };
    let mut data = Vec::new();
    PngEncoder::new_with_quality(&mut data, CompressionType::Fast, FilterType::NoFilter)
        .write_image(&vec![255; 64_000_000], 8000, 8000, ExtendedColorType::L8)
        .unwrap();
    assert_scaled_raster(&intrinsic_snapshot(data), 8000, 8000, Some([255; 4]));
}

#[test]
fn very_tall_png_keeps_a_one_pixel_short_side() {
    let snapshot = intrinsic_snapshot(solid_png(1, 100_000, [255, 0, 0]));
    let Paint::Raster { bounds, .. } = snapshot.paint else {
        panic!("{:?}", snapshot.paint)
    };
    assert_eq!(bounds.size, size(px(1.), px(4096.)));
}

#[test]
fn queued_photos_leave_room_for_a_small_asset_and_release_on_unmount() {
    // Distinct file paths force three independent 12 MP decodes.
    let dir = tempfile::tempdir().unwrap();
    let data = solid_png(4032, 3024, [255, 0, 0]);
    let paths = (0..3)
        .map(|i| {
            let path = dir.path().join(format!("{i}.png"));
            std::fs::write(&path, &data).unwrap();
            path
        })
        .collect::<Vec<_>>();
    let show_small = Rc::new(Cell::new(false));
    let visible = show_small.clone();
    let mut fixture = Fixture::with_assets(
        Box::new(move |_, _| {
            let mut row = div().children(paths.iter().enumerate().map(|(i, path)| {
                Image::new(ImageSource::File(path.clone()))
                    .decorative()
                    .id(("photo", i))
            }));
            if visible.get() {
                row = row.child(
                    Image::new(ImageSource::Asset("sample/red.png".into()))
                        .decorative()
                        .id("small"),
                );
            }
            row.into_any_element()
        }),
        Arc::new(Artwork),
    );
    fixture.probe.pause_decodes();
    fixture.settle();
    let [photo] = fixture
        .probe
        .waiting_decodes()
        .try_into()
        .expect("only one photo decodes");
    show_small.set(true);
    fixture.settle();
    let active = fixture.probe.waiting_decodes();
    assert_eq!(
        active.len(),
        2,
        "a small asset should join the active photo"
    );
    fixture
        .probe
        .release_decode(*active.iter().find(|&&ticket| ticket != photo).unwrap());
    fixture.settle();
    assert_eq!(pixel(&fixture.snapshot("small")), RED);
    assert_eq!(fixture.probe.waiting_decodes(), [photo]);
    // Drop both waiting photos and the active photo while it owns the large slot.
    fixture.replace(Box::new(|_, _| div().into_any_element()));
    fixture.settle();
    fixture.probe.resume_decodes();
    let source = ImageSource::Bytes(data.into());
    fixture.replace(Box::new(move |_, _| {
        picture(source.clone()).into_any_element()
    }));
    fixture.settle();
    assert_eq!(pixel(&fixture.snapshot("picture")), RED);
    assert_eq!(fixture.probe.decode_starts().len(), 2);
}

#[test]
fn oversized_encoded_bytes_are_refused_before_decode() {
    // An invalid image header would fail format detection. The size refusal takes precedence.
    let data = vec![0; ENCODED_LIMIT + 1];
    assert_encoded_refusal(ImageSource::Bytes(Arc::from(data)));
}

#[test]
fn oversized_encoded_asset_is_refused_before_decode() {
    assert_encoded_refusal(ImageSource::Asset("sample/oversized.png".into()));
}

fn assert_encoded_refusal(source: ImageSource) {
    let mut fixture = case(source);
    fixture.settle();
    assert_eq!(fixture.probe.refusals().len(), 1);
    assert!(matches!(fixture.snapshot("picture").paint, Paint::Fallback));
    assert!(fixture.probe.decode_starts().is_empty());
}

fn oversized_png() -> Vec<u8> {
    // The small PNG is valid. Only the encoded input size should cause refusal.
    let mut data = PNG.to_vec();
    data.resize(ENCODED_LIMIT + 1, 0);
    data
}

#[test]
fn untrusted_svg_is_refused_for_bytes_and_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("red.svg");
    std::fs::write(&path, SVG).unwrap();
    for source in [bytes(SVG), ImageSource::File(path)] {
        let mut fixture = case(source);
        fixture.settle();
        assert!(matches!(fixture.snapshot("picture").paint, Paint::Fallback));
        assert_eq!(fixture.probe.refusals(), [DecodeRefusal::SvgSource]);
        assert!(fixture.probe.decode_starts().is_empty());
    }
}

#[test]
fn animated_formats_paint_only_frame_zero_even_after_its_delay() {
    for data in [
        &include_bytes!("fixtures/images/two-frames.gif")[..],
        &include_bytes!("fixtures/images/two-frames.webp")[..],
    ] {
        let mut fixture = case(bytes(data));
        fixture.settle();
        for _ in 0..5 {
            let snapshot = fixture.snapshot("picture");
            assert_eq!(pixel(&snapshot), RED);
            assert!(matches!(
                snapshot.paint,
                Paint::Raster { frame_count: 1, .. }
            ));
            fixture.advance(Duration::from_millis(125));
        }
    }
}

#[test]
fn animated_png_shows_its_default_image() {
    // The red IDAT poster precedes the first fcTL. The sole animation frame is blue.
    let mut fixture = case(bytes(include_bytes!("fixtures/images/default-image.apng")));
    fixture.settle();
    for _ in 0..2 {
        let snapshot = fixture.snapshot("picture");
        assert_eq!(pixel(&snapshot), RED);
        assert!(matches!(
            snapshot.paint,
            Paint::Raster { frame_count: 1, .. }
        ));
        fixture.advance(Duration::from_millis(150));
    }
}

#[test]
fn decodes_use_a_bounded_background_queue() {
    // Distinct asset names prevent source deduplication.
    const JOBS: usize = 8;
    let mut fixture = Fixture::with_assets(
        Box::new(|_, _| {
            div()
                .children((0..JOBS).map(|index| {
                    Image::new(ImageSource::Asset(format!("sample/{index}.png").into()))
                        .decorative()
                        .id(("job", index))
                        .size(Space::S16, Space::S16)
                }))
                .into_any_element()
        }),
        Arc::new(QueueArtwork),
    );
    fixture.probe.pause_decodes();
    fixture.settle();
    let pending = fixture.probe.waiting_decodes();
    assert!((1..=4).contains(&pending.len()), "active jobs: {pending:?}");
    let capacity = pending.len();
    for _ in 0..JOBS {
        let active = fixture.probe.waiting_decodes();
        assert!(
            active.len() <= capacity,
            "decode queue exceeded its initial bound"
        );
        fixture
            .probe
            .release_decode(*active.first().expect("queued decode acquired a slot"));
        fixture.settle();
    }
    assert!(fixture.probe.waiting_decodes().is_empty());
    let starts = fixture.probe.decode_starts();
    assert_eq!(starts.len(), JOBS);
    assert!(starts.iter().all(|start| !start.on_ui_thread));
}

struct QueueArtwork;

impl AssetSource for QueueArtwork {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        if path.starts_with("icons/") {
            return yard_ui::Assets.load(path);
        }
        Ok(path.starts_with("sample/").then_some(Cow::Borrowed(PNG)))
    }

    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

#[test]
fn decorative_picture_paints_without_accesskit_registration() {
    let mut fixture = Fixture::new(Box::new(|_, _| {
        Image::new(bytes(PNG))
            .decorative()
            .id("picture")
            .into_any_element()
    }));
    fixture.settle();
    let snapshot = fixture.snapshot("picture");
    assert_eq!(pixel(&snapshot), RED);
    assert!(snapshot.accessibility.is_none());
}

#[test]
fn avatar_paints_grapheme_initials_or_the_person_icon_and_has_a_name() {
    for (name, initials) in [
        ("  Ada   Lovelace  ", Some("AL")),
        ("Đặng Ánh", Some("ĐÁ")),
        ("李 小龍", Some("李小")),
        ("👩🏽‍💻 Nguyen", Some("👩🏽‍💻N")),
        ("zelda", Some("Z")),
        ("", None),
        ("  ", None),
    ] {
        let mut fixture = Fixture::new(Box::new(move |_, _| {
            Avatar::new(name).id("avatar").into_any_element()
        }));
        fixture.settle();
        let snapshot = fixture.snapshot("avatar");
        match initials {
            Some(expected) => {
                assert!(matches!(&snapshot.paint, Paint::Initials(actual) if actual == expected));
                named_image(&snapshot, name);
            }
            None => assert!(matches!(snapshot.paint, Paint::Icon(IconName::Person))),
        }
        assert_eq!(snapshot.bounds.size.width, snapshot.bounds.size.height);
        assert_eq!(snapshot.corner_radius, snapshot.bounds.size.width / 2.);
    }
}

#[test]
fn avatar_sizes_follow_density_and_font_size() {
    for (avatar_size, step) in [
        (AvatarSize::Small, Space::S16),
        (AvatarSize::Medium, Space::S24),
        (AvatarSize::Large, Space::S32),
    ] {
        for (density, font) in [("compact", 16.), ("default", 16.), ("comfortable", 24.)] {
            let mut fixture = Fixture::new(Box::new(move |_, _| {
                Avatar::new("Ada Lovelace")
                    .id("avatar")
                    .size(avatar_size)
                    .into_any_element()
            }));
            let expected = fixture.configured_size(step, step, density, font);
            fixture.settle();
            assert_eq!(fixture.snapshot("avatar").bounds.size, expected);
        }
    }
}

#[test]
fn avatar_uses_initials_while_loading_and_after_failure_and_can_be_decorative_in_a_row() {
    let mut fixture = Fixture::new(Box::new(|_, _| {
        Avatar::new("Ada Lovelace")
            .id("avatar")
            .image(bytes(b"invalid raster"))
            .into_any_element()
    }));
    fixture.probe.pause_loads();
    fixture.settle();
    let pending = fixture.snapshot("avatar");
    fixture.probe.resume_loads();
    fixture.settle();
    let failed = fixture.snapshot("avatar");
    for snapshot in [pending, failed] {
        assert!(matches!(&snapshot.paint, Paint::Initials(text) if text == "AL"));
        named_image(&snapshot, "Ada Lovelace");
    }
    fixture.replace(Box::new(|_, _| {
        div()
            .child(Label::new("Ada Lovelace"))
            .child(
                Avatar::new("Ada Lovelace")
                    .id("avatar")
                    .image(bytes(PNG))
                    .decorative(),
            )
            .into_any_element()
    }));
    fixture.settle();
    let decorative = fixture.snapshot("avatar");
    assert_eq!(pixel(&decorative), RED);
    assert!(decorative.accessibility.is_none());
    let Paint::Raster { bounds, clip, .. } = decorative.paint else {
        unreachable!()
    };
    assert_eq!(bounds.size.height, decorative.bounds.size.height);
    assert_eq!(bounds.size.width, decorative.bounds.size.width * 2.);
    assert_eq!(clip, decorative.bounds);
}
