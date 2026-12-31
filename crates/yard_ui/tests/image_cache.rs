#[path = "support/image_remote.rs"]
#[allow(dead_code)]
mod remote;
#[path = "support/image.rs"]
#[allow(dead_code)]
mod support;

use gpui::{
    AppContext, AssetSource, Context, IntoElement, ParentElement, Render, SharedString, Window,
    div, px, size,
};
use std::{
    borrow::Cow,
    collections::HashMap,
    fs::{self, FileTimes, OpenOptions},
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};
use support::{Fixture, JPEG, PNG, solid_png};
use yard_ui::{
    Avatar, Image, ImageSource,
    image::test_support::{
        Paint, RemoteImageLimits, install_remote_images_for_test, with_remote_transport_for_test,
    },
};

const RED: [u8; 4] = [255, 0, 0, 255];

fn pixel(paint: &Paint) -> [u8; 4] {
    match paint {
        Paint::Raster { rgba_at_origin, .. } => *rgba_at_origin,
        other => panic!("expected raster paint, got {other:?}"),
    }
}

fn is_red(rgba: [u8; 4]) -> bool {
    rgba[0] > 245 && rgba[1] < 10 && rgba[2] < 10 && rgba[3] == 255
}

fn is_blue(rgba: [u8; 4]) -> bool {
    rgba[0] < 10 && rgba[1] < 10 && rgba[2] > 245 && rgba[3] == 255
}

struct CountingAssets {
    items: Mutex<HashMap<String, Option<Arc<[u8]>>>>,
    calls: Mutex<HashMap<String, usize>>,
}

impl CountingAssets {
    fn new(entries: impl IntoIterator<Item = (impl Into<String>, Option<Arc<[u8]>>)>) -> Self {
        Self {
            items: Mutex::new(entries.into_iter().map(|(k, v)| (k.into(), v)).collect()),
            calls: Mutex::default(),
        }
    }

    fn set(&self, name: &str, value: Option<Arc<[u8]>>) {
        self.items.lock().unwrap().insert(name.to_owned(), value);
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
        Ok(self
            .items
            .lock()
            .unwrap()
            .get(path)
            .cloned()
            .flatten()
            .map(|bytes| Cow::Owned(bytes.to_vec())))
    }

    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

struct SecondWindow(Option<ImageSource>);

impl Render for SecondWindow {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        match &self.0 {
            Some(source) => Image::new(source.clone())
                .decorative()
                .id("win2")
                .into_any_element(),
            None => div().into_any_element(),
        }
    }
}

fn draw_in_second_window_first_frame(fixture: &mut Fixture, source: ImageSource) -> Paint {
    let probe = fixture.probe.clone();
    let window = fixture
        .cx
        .open_window(size(px(320.), px(240.)), |_, cx| {
            cx.new(|_| SecondWindow(None))
        })
        .unwrap();
    fixture.cx.update(|cx| {
        window.entity(cx).unwrap().update(cx, |view, cx| {
            view.0 = Some(source);
            cx.notify();
        });
    });
    fixture
        .cx
        .update_window(window.into(), |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
    probe.snapshot("win2").expect("win2 painted").paint
}

fn install_remote(
    fixture: &mut Fixture,
    cache_dir: Option<&Path>,
    script: &remote::Script,
    memory_bytes: usize,
) {
    let transport = script.clone();
    fixture.cx.update(|cx| {
        install_remote_images_for_test(
            cx,
            cache_dir.map(Path::to_owned),
            Arc::new(move |req| transport.send(req)),
            Arc::new(|| SystemTime::UNIX_EPOCH + remote::DAY * 20_000),
            RemoteImageLimits {
                memory_bytes,
                ..RemoteImageLimits::default()
            },
        );
    });
}

fn install_remote_with_clock(
    fixture: &mut Fixture,
    cache_dir: Option<&Path>,
    script: &remote::Script,
    clock: Arc<Mutex<SystemTime>>,
    limits: RemoteImageLimits,
) {
    let transport = script.clone();
    fixture.cx.update(|cx| {
        install_remote_images_for_test(
            cx,
            cache_dir.map(Path::to_owned),
            Arc::new(move |req| transport.send(req)),
            Arc::new(move || *clock.lock().unwrap()),
            limits,
        );
    });
}

/// Inserts a valid `tEXt` chunk right before `IEND` so the PNG grows by exact bytes.
fn pad_png(mut png: Vec<u8>, target_len: usize) -> Vec<u8> {
    assert!(
        target_len >= png.len(),
        "target {target_len} < png len {}",
        png.len()
    );
    let extra = target_len - png.len();
    if extra == 0 {
        return png;
    }
    // A chunk takes 4 (length) + 4 (type) + data + 4 (CRC) = data + 12 bytes.
    assert!(extra >= 12, "padding gap {extra} too small for PNG chunk");
    let data_len = extra - 12;
    let mut data = Vec::with_capacity(data_len);
    data.push(b'p');
    if data_len > 1 {
        data.push(0);
        data.resize(data_len, b'x');
    }
    let mut crc = u32::MAX;
    for &byte in b"tEXt".iter().chain(data.iter()) {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    crc = !crc;
    // IEND chunk is always the final 12 bytes of a valid PNG.
    let iend_offset = png.len() - 12;
    let iend = png.split_off(iend_offset);
    png.extend_from_slice(&(data.len() as u32).to_be_bytes());
    png.extend_from_slice(b"tEXt");
    png.extend_from_slice(&data);
    png.extend_from_slice(&crc.to_be_bytes());
    png.extend_from_slice(&iend);
    assert_eq!(png.len(), target_len);
    png
}

fn same_length_red_and_blue_pngs(width: u32, height: u32) -> (Vec<u8>, Vec<u8>) {
    let red = solid_png(width, height, [255, 0, 0]);
    let blue = solid_png(width, height, [0, 0, 255]);
    if red.len() == blue.len() {
        return (red, blue);
    }
    let target = red.len().max(blue.len()) + 16;
    (pad_png(red, target), pad_png(blue, target))
}

fn write_with_mtime(path: &Path, bytes: &[u8], mtime: SystemTime) {
    fs::write(path, bytes).unwrap();
    let file = OpenOptions::new().write(true).open(path).unwrap();
    file.set_times(FileTimes::new().set_modified(mtime))
        .unwrap();
}

#[test]
fn twenty_asset_images_decode_once_and_remount_in_first_frame_across_windows() {
    let assets = Arc::new(CountingAssets::new([(
        "sample/red.png",
        Some(Arc::from(PNG)),
    )]));
    let mut fixture =
        Fixture::with_assets(Box::new(|_, _| div().into_any_element()), assets.clone());

    // Mount 20 at once.
    fixture.replace(Box::new(|_, _| {
        div()
            .children((0usize..20).map(|i| {
                Image::new(ImageSource::Asset("sample/red.png".into()))
                    .decorative()
                    .id(("at-once", i))
            }))
            .into_any_element()
    }));
    fixture.settle();
    for i in 0usize..20 {
        let snapshot = fixture.probe.snapshot(("at-once", i)).unwrap();
        assert_eq!(pixel(&snapshot.paint), RED);
    }
    assert_eq!(fixture.probe.decode_starts().len(), 1);
    assert_eq!(assets.calls("sample/red.png"), 1);

    // Mount 20 more one after another.
    for i in 0usize..20 {
        fixture.replace(Box::new(move |_, _| {
            Image::new(ImageSource::Asset("sample/red.png".into()))
                .decorative()
                .id(("seq", i))
                .into_any_element()
        }));
        fixture.settle();
        assert_eq!(
            pixel(&fixture.probe.snapshot(("seq", i)).unwrap().paint),
            RED
        );
    }
    assert_eq!(fixture.probe.decode_starts().len(), 1);
    assert_eq!(assets.calls("sample/red.png"), 1);

    // Unmount all, then remount and check the FIRST frame without running async work.
    fixture.replace(Box::new(|_, _| div().into_any_element()));
    fixture.settle();
    fixture.replace(Box::new(|_, _| {
        Image::new(ImageSource::Asset("sample/red.png".into()))
            .decorative()
            .id("remount")
            .into_any_element()
    }));
    fixture.draw();
    assert_eq!(pixel(&fixture.snapshot("remount").paint), RED);
    assert_eq!(fixture.probe.decode_starts().len(), 1);
    assert_eq!(assets.calls("sample/red.png"), 1);

    // Unmount again, then check FIRST frame in a second window.
    fixture.replace(Box::new(|_, _| div().into_any_element()));
    fixture.settle();
    let win2 = draw_in_second_window_first_frame(
        &mut fixture,
        ImageSource::Asset("sample/red.png".into()),
    );
    assert_eq!(pixel(&win2), RED);
    assert_eq!(fixture.probe.decode_starts().len(), 1);
    assert_eq!(assets.calls("sample/red.png"), 1);
}

#[test]
fn twenty_bytes_images_same_and_equal_copy_decode_once_and_remount_in_first_frame() {
    for equal_copy in [false, true] {
        let shared: Arc<[u8]> = Arc::from(PNG);
        let make_source = {
            let shared = shared.clone();
            move || {
                if equal_copy {
                    ImageSource::Bytes(Arc::from(PNG))
                } else {
                    ImageSource::Bytes(shared.clone())
                }
            }
        };
        let mut fixture = Fixture::new(Box::new(|_, _| div().into_any_element()));

        let make = make_source.clone();
        fixture.replace(Box::new(move |_, _| {
            div()
                .children((0usize..20).map(|i| Image::new(make()).decorative().id(("at-once", i))))
                .into_any_element()
        }));
        fixture.settle();
        for i in 0usize..20 {
            assert_eq!(
                pixel(&fixture.probe.snapshot(("at-once", i)).unwrap().paint),
                RED,
                "equal_copy={equal_copy}"
            );
        }
        assert_eq!(
            fixture.probe.decode_starts().len(),
            1,
            "equal_copy={equal_copy}"
        );

        for i in 0usize..20 {
            let src = make_source();
            fixture.replace(Box::new(move |_, _| {
                Image::new(src.clone())
                    .decorative()
                    .id(("seq", i))
                    .into_any_element()
            }));
            fixture.settle();
            assert_eq!(
                pixel(&fixture.probe.snapshot(("seq", i)).unwrap().paint),
                RED,
                "equal_copy={equal_copy}"
            );
        }
        assert_eq!(
            fixture.probe.decode_starts().len(),
            1,
            "equal_copy={equal_copy}"
        );

        fixture.replace(Box::new(|_, _| div().into_any_element()));
        fixture.settle();
        let src = make_source();
        fixture.replace(Box::new(move |_, _| {
            Image::new(src.clone())
                .decorative()
                .id("remount")
                .into_any_element()
        }));
        fixture.draw();
        assert_eq!(
            pixel(&fixture.snapshot("remount").paint),
            RED,
            "equal_copy={equal_copy}"
        );
        assert_eq!(
            fixture.probe.decode_starts().len(),
            1,
            "equal_copy={equal_copy}"
        );

        fixture.replace(Box::new(|_, _| div().into_any_element()));
        fixture.settle();
        let win2 = draw_in_second_window_first_frame(&mut fixture, make_source());
        assert_eq!(pixel(&win2), RED, "equal_copy={equal_copy}");
        assert_eq!(
            fixture.probe.decode_starts().len(),
            1,
            "equal_copy={equal_copy}"
        );
    }
}

#[test]
fn twenty_fresh_url_images_decode_once_and_remount_in_first_frame_across_windows() {
    let script = remote::Script::default();
    script.respond(remote::png());
    let mut fixture = Fixture::new(Box::new(|_, _| div().into_any_element()));
    install_remote(
        &mut fixture,
        None,
        &script,
        RemoteImageLimits::default().memory_bytes,
    );

    fixture.replace(Box::new(|_, _| {
        div()
            .children((0usize..20).map(|i| {
                Image::new(ImageSource::Url(remote::URL.into()))
                    .decorative()
                    .id(("at-once", i))
            }))
            .into_any_element()
    }));
    fixture.settle();
    for i in 0usize..20 {
        assert_eq!(
            pixel(&fixture.probe.snapshot(("at-once", i)).unwrap().paint),
            RED
        );
    }
    assert_eq!(script.hits(), [remote::URL]);
    assert_eq!(fixture.probe.decode_starts().len(), 1);

    for i in 0usize..20 {
        fixture.replace(Box::new(move |_, _| {
            Image::new(ImageSource::Url(remote::URL.into()))
                .decorative()
                .id(("seq", i))
                .into_any_element()
        }));
        fixture.settle();
        assert_eq!(
            pixel(&fixture.probe.snapshot(("seq", i)).unwrap().paint),
            RED
        );
    }
    assert_eq!(script.hits(), [remote::URL]);
    assert_eq!(fixture.probe.decode_starts().len(), 1);

    fixture.replace(Box::new(|_, _| div().into_any_element()));
    fixture.settle();
    fixture.replace(Box::new(|_, _| {
        Image::new(ImageSource::Url(remote::URL.into()))
            .decorative()
            .id("remount")
            .into_any_element()
    }));
    fixture.draw();
    assert_eq!(pixel(&fixture.snapshot("remount").paint), RED);
    assert_eq!(script.hits(), [remote::URL]);
    assert_eq!(fixture.probe.decode_starts().len(), 1);

    fixture.replace(Box::new(|_, _| div().into_any_element()));
    fixture.settle();
    let win2 =
        draw_in_second_window_first_frame(&mut fixture, ImageSource::Url(remote::URL.into()));
    assert_eq!(pixel(&win2), RED);
    assert_eq!(script.hits(), [remote::URL]);
    assert_eq!(fixture.probe.decode_starts().len(), 1);
}

#[test]
fn file_cache_skips_unchanged_reloads_and_detects_length_mtime_and_removal() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("picture.png");
    let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let t1 = t0 + Duration::from_secs(60);

    let (same_len_red, same_len_blue) = same_length_red_and_blue_pngs(4, 2);
    assert_eq!(same_len_red.len(), same_len_blue.len());
    assert_ne!(same_len_red.len(), JPEG.len());
    write_with_mtime(&path, &same_len_red, t0);

    let mut fixture = Fixture::new(Box::new(|_, _| div().into_any_element()));
    let mount_file = |fixture: &mut Fixture, id: &'static str| {
        let p = path.clone();
        fixture.replace(Box::new(move |_, _| {
            Image::new(ImageSource::File(p.clone()))
                .decorative()
                .id(id)
                .into_any_element()
        }));
        fixture.settle();
    };
    let unmount = |fixture: &mut Fixture| {
        fixture.replace(Box::new(|_, _| div().into_any_element()));
        fixture.settle();
    };

    // Initial load.
    mount_file(&mut fixture, "file");
    assert!(is_red(pixel(&fixture.snapshot("file").paint)));
    assert_eq!(fixture.probe.decode_starts().len(), 1);

    // Remount unchanged: no second decode.
    unmount(&mut fixture);
    mount_file(&mut fixture, "file");
    assert!(is_red(pixel(&fixture.snapshot("file").paint)));
    assert_eq!(fixture.probe.decode_starts().len(), 1);

    // Same length, different modification time (set explicitly, no waiting): shows new picture.
    unmount(&mut fixture);
    write_with_mtime(&path, &same_len_blue, t1);
    mount_file(&mut fixture, "file");
    assert!(is_blue(pixel(&fixture.snapshot("file").paint)));
    assert_eq!(fixture.probe.decode_starts().len(), 2);

    // Different length with the same modification time: shows new picture.
    unmount(&mut fixture);
    let diff_len_red = pad_png(same_len_red, same_len_blue.len() + 32);
    assert_ne!(same_len_blue.len(), diff_len_red.len());
    write_with_mtime(&path, &diff_len_red, t1);
    mount_file(&mut fixture, "file");
    assert!(is_red(pixel(&fixture.snapshot("file").paint)));
    assert_eq!(fixture.probe.decode_starts().len(), 3);

    // Removed: fails.
    unmount(&mut fixture);
    fs::remove_file(&path).unwrap();
    mount_file(&mut fixture, "file");
    assert!(matches!(fixture.snapshot("file").paint, Paint::Fallback));
}

#[test]
fn failures_are_not_cached_for_missing_asset_or_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("later.png");
    let assets = Arc::new(CountingAssets::new([("sample/later.png", None)]));
    let mut fixture =
        Fixture::with_assets(Box::new(|_, _| div().into_any_element()), assets.clone());

    let p = path.clone();
    fixture.replace(Box::new(move |_, _| {
        div()
            .child(
                Image::new(ImageSource::File(p.clone()))
                    .decorative()
                    .id("file"),
            )
            .child(
                Image::new(ImageSource::Asset("sample/later.png".into()))
                    .decorative()
                    .id("asset"),
            )
            .into_any_element()
    }));
    fixture.settle();
    assert!(matches!(fixture.snapshot("file").paint, Paint::Fallback));
    assert!(matches!(fixture.snapshot("asset").paint, Paint::Fallback));

    // Both appear later.
    fs::write(&path, PNG).unwrap();
    assets.set("sample/later.png", Some(Arc::from(PNG)));

    fixture.replace(Box::new(|_, _| div().into_any_element()));
    fixture.settle();
    let p = path.clone();
    fixture.replace(Box::new(move |_, _| {
        div()
            .child(
                Image::new(ImageSource::File(p.clone()))
                    .decorative()
                    .id("file"),
            )
            .child(
                Image::new(ImageSource::Asset("sample/later.png".into()))
                    .decorative()
                    .id("asset"),
            )
            .into_any_element()
    }));
    fixture.settle();
    assert_eq!(pixel(&fixture.snapshot("file").paint), RED);
    assert_eq!(pixel(&fixture.snapshot("asset").paint), RED);
    assert_eq!(assets.calls("sample/later.png"), 2);
}

#[test]
fn memory_limit_evicts_least_recently_used_across_all_source_kinds() {
    let encoded = solid_png(16, 16, [255, 0, 0]);
    let decoded_cost = 16 * 16 * 4;
    let encoded_cost = encoded.len();
    assert!(
        encoded_cost < decoded_cost,
        "expected compressed 16x16 PNG ({encoded_cost}) < decoded ({decoded_cost})"
    );
    let limit = 3 * decoded_cost + encoded_cost;

    let dir = tempfile::tempdir().unwrap();
    let file_path = dir.path().join("evict.png");
    fs::write(&file_path, &encoded).unwrap();
    let assets = Arc::new(CountingAssets::new([(
        "sample/evict.png",
        Some(Arc::from(encoded.clone())),
    )]));
    let script = remote::Script::default();
    script.respond(remote::response(200, "image/png", &encoded));

    let mut fixture =
        Fixture::with_assets(Box::new(|_, _| div().into_any_element()), assets.clone());
    install_remote(&mut fixture, None, &script, limit);

    let mount_one = |fixture: &mut Fixture, source: ImageSource, first_frame_only: bool| {
        fixture.replace(Box::new(|_, _| div().into_any_element()));
        fixture.settle();
        fixture.replace(Box::new(move |_, _| {
            Image::new(source.clone())
                .decorative()
                .id("one")
                .into_any_element()
        }));
        if first_frame_only {
            fixture.draw();
        } else {
            fixture.settle();
        }
    };

    let asset = ImageSource::Asset("sample/evict.png".into());
    let file = ImageSource::File(file_path);
    let url = ImageSource::Url(remote::URL.into());
    let bytes = ImageSource::Bytes(Arc::from(encoded));

    // Order after inserts: [asset, file, url], cost = 3 * decoded_cost.
    mount_one(&mut fixture, asset.clone(), false);
    mount_one(&mut fixture, file.clone(), false);
    mount_one(&mut fixture, url.clone(), false);
    assert_eq!(fixture.probe.decode_starts().len(), 3);

    // Touch asset -> LRU is now `file`. Order: [file, url, asset].
    mount_one(&mut fixture, asset.clone(), true);
    assert_eq!(pixel(&fixture.snapshot("one").paint), RED);
    assert_eq!(fixture.probe.decode_starts().len(), 3);

    // Insert bytes (cost = decoded_cost + encoded_cost). Total would exceed limit,
    // so `file` must be evicted. Remaining: [url, asset, bytes] (exact fit).
    mount_one(&mut fixture, bytes.clone(), false);
    assert_eq!(fixture.probe.decode_starts().len(), 4);

    // url, asset, and bytes are still cached on their first frame.
    mount_one(&mut fixture, url, true);
    assert_eq!(pixel(&fixture.snapshot("one").paint), RED);
    mount_one(&mut fixture, asset, true);
    assert_eq!(pixel(&fixture.snapshot("one").paint), RED);
    mount_one(&mut fixture, bytes, true);
    assert_eq!(pixel(&fixture.snapshot("one").paint), RED);
    assert_eq!(fixture.probe.decode_starts().len(), 4);
    assert_eq!(script.hits().len(), 1);
    assert_eq!(assets.calls("sample/evict.png"), 1);

    // file was evicted, so mounting it decodes again.
    mount_one(&mut fixture, file, false);
    assert_eq!(pixel(&fixture.snapshot("one").paint), RED);
    assert_eq!(fixture.probe.decode_starts().len(), 5);
}

#[test]
fn bytes_source_counts_its_encoded_length_toward_the_memory_limit() {
    let base = solid_png(16, 16, [255, 0, 0]);
    let decoded_cost = 16 * 16 * 4;
    let encoded_len = 2048;
    let padded = pad_png(base, encoded_len);
    let exact_cost = decoded_cost + encoded_len;

    // Exact fit: kept in cache and painted on the first frame of remount.
    let mut fits = Fixture::new(Box::new(|_, _| div().into_any_element()));
    install_remote(&mut fits, None, &remote::Script::default(), exact_cost);
    let src = ImageSource::Bytes(Arc::from(padded.clone()));
    let s = src.clone();
    fits.replace(Box::new(move |_, _| {
        Image::new(s.clone())
            .decorative()
            .id("b")
            .into_any_element()
    }));
    fits.settle();
    assert_eq!(pixel(&fits.snapshot("b").paint), RED);
    assert_eq!(fits.probe.decode_starts().len(), 1);

    fits.replace(Box::new(|_, _| div().into_any_element()));
    fits.settle();
    fits.replace(Box::new(move |_, _| {
        Image::new(src.clone())
            .decorative()
            .id("b")
            .into_any_element()
    }));
    fits.draw();
    assert_eq!(pixel(&fits.snapshot("b").paint), RED);
    assert_eq!(fits.probe.decode_starts().len(), 1);

    // One byte under decoded + encoded: shown, but NOT kept (even though decoded alone fits).
    let mut too_big = Fixture::new(Box::new(|_, _| div().into_any_element()));
    install_remote(
        &mut too_big,
        None,
        &remote::Script::default(),
        exact_cost - 1,
    );
    let src = ImageSource::Bytes(Arc::from(padded));
    let s = src.clone();
    too_big.replace(Box::new(move |_, _| {
        Image::new(s.clone())
            .decorative()
            .id("b")
            .into_any_element()
    }));
    too_big.settle();
    assert_eq!(pixel(&too_big.snapshot("b").paint), RED);
    assert_eq!(too_big.probe.decode_starts().len(), 1);

    too_big.replace(Box::new(|_, _| div().into_any_element()));
    too_big.settle();
    too_big.replace(Box::new(move |_, _| {
        Image::new(src.clone())
            .decorative()
            .id("b")
            .into_any_element()
    }));
    too_big.draw();
    assert!(matches!(too_big.snapshot("b").paint, Paint::Empty));
    too_big.settle();
    assert_eq!(pixel(&too_big.snapshot("b").paint), RED);
    assert_eq!(too_big.probe.decode_starts().len(), 2);
}

#[test]
fn image_larger_than_memory_limit_is_shown_without_evicting_cached_entries_or_being_kept() {
    let small = solid_png(4, 2, [255, 0, 0]); // 32 decoded bytes
    let large = solid_png(8, 8, [0, 0, 255]); // 256 decoded bytes
    let limit = 32;

    let assets = Arc::new(CountingAssets::new([
        ("sample/small.png", Some(Arc::from(small))),
        ("sample/large.png", Some(Arc::from(large))),
    ]));
    let mut fixture = Fixture::with_assets(Box::new(|_, _| div().into_any_element()), assets);
    install_remote(&mut fixture, None, &remote::Script::default(), limit);

    let show = |fixture: &mut Fixture, name: &'static str, first_frame_only: bool| {
        fixture.replace(Box::new(|_, _| div().into_any_element()));
        fixture.settle();
        fixture.replace(Box::new(move |_, _| {
            Image::new(ImageSource::Asset(name.into()))
                .decorative()
                .id("img")
                .into_any_element()
        }));
        if first_frame_only {
            fixture.draw();
        } else {
            fixture.settle();
        }
    };

    show(&mut fixture, "sample/small.png", false);
    assert!(is_red(pixel(&fixture.snapshot("img").paint)));
    assert_eq!(fixture.probe.decode_starts().len(), 1);

    // Oversized image is still shown.
    show(&mut fixture, "sample/large.png", false);
    assert!(is_blue(pixel(&fixture.snapshot("img").paint)));
    assert_eq!(fixture.probe.decode_starts().len(), 2);

    // Existing small entry was NOT evicted.
    show(&mut fixture, "sample/small.png", true);
    assert!(is_red(pixel(&fixture.snapshot("img").paint)));
    assert_eq!(fixture.probe.decode_starts().len(), 2);

    // Oversized image was NOT kept.
    show(&mut fixture, "sample/large.png", true);
    assert!(matches!(fixture.snapshot("img").paint, Paint::Empty));
    fixture.settle();
    assert!(is_blue(pixel(&fixture.snapshot("img").paint)));
    assert_eq!(fixture.probe.decode_starts().len(), 3);
}

#[test]
fn memory_hit_touches_the_disk_entry_modified_time() {
    let cache = tempfile::tempdir().unwrap();
    let t0 = SystemTime::UNIX_EPOCH + remote::DAY * 20_000;
    let clock = Arc::new(Mutex::new(t0));
    let script = remote::Script::default();
    script.respond(remote::png());

    let mut fixture = Fixture::new(Box::new(|_, _| div().into_any_element()));
    install_remote_with_clock(
        &mut fixture,
        Some(cache.path()),
        &script,
        clock.clone(),
        RemoteImageLimits::default(),
    );
    fixture.replace(Box::new(|_, _| {
        Image::new(ImageSource::Url(remote::URL.into()))
            .decorative()
            .id("img")
            .into_any_element()
    }));
    fixture.settle();
    assert_eq!(pixel(&fixture.snapshot("img").paint), RED);
    let entry = remote::entries(cache.path()).pop().unwrap();
    assert_eq!(entry.metadata().unwrap().modified().unwrap(), t0);

    // Advance clock and remount from memory cache.
    let t1 = t0 + Duration::from_secs(120);
    *clock.lock().unwrap() = t1;
    fixture.replace(Box::new(|_, _| div().into_any_element()));
    fixture.settle();
    fixture.replace(Box::new(|_, _| {
        Image::new(ImageSource::Url(remote::URL.into()))
            .decorative()
            .id("img")
            .into_any_element()
    }));
    fixture.draw();
    assert_eq!(pixel(&fixture.snapshot("img").paint), RED);
    fixture.cx.run_until_parked();

    assert_eq!(script.hits(), [remote::URL]);
    assert_eq!(entry.metadata().unwrap().modified().unwrap(), t1);
}

#[test]
fn ordinary_and_injected_transports_never_share_cached_pictures() {
    // Direction 1: ordinary loads RED, injected loads BLUE for the same URL.
    {
        let ordinary = remote::Script::default();
        ordinary.respond(remote::png());
        let injected = remote::Script::default();
        injected.respond(remote::response(200, "image/jpeg", JPEG));
        let transport: yard_ui::image::test_support::RemoteTransport = {
            let injected = injected.clone();
            Arc::new(move |req| injected.send(req))
        };

        let mut fixture = Fixture::new(Box::new(|_, _| div().into_any_element()));
        install_remote(
            &mut fixture,
            None,
            &ordinary,
            RemoteImageLimits::default().memory_bytes,
        );

        fixture.replace(Box::new(|_, _| {
            Image::new(ImageSource::Url(remote::URL.into()))
                .decorative()
                .id("ordinary")
                .into_any_element()
        }));
        fixture.settle();
        assert!(is_red(pixel(&fixture.snapshot("ordinary").paint)));

        fixture.replace(Box::new(move |_, _| {
            with_remote_transport_for_test(
                Image::new(ImageSource::Url(remote::URL.into()))
                    .decorative()
                    .id("injected"),
                transport.clone(),
            )
            .into_any_element()
        }));
        fixture.settle();
        assert!(is_blue(pixel(&fixture.snapshot("injected").paint)));
        assert_eq!(ordinary.hits(), [remote::URL]);
        assert_eq!(injected.hits(), [remote::URL]);
    }

    // Direction 2: injected loads BLUE, ordinary fails (must not take BLUE).
    {
        let ordinary = remote::Script::default();
        ordinary.offline();
        let injected = remote::Script::default();
        injected.respond(remote::response(200, "image/jpeg", JPEG));
        let transport: yard_ui::image::test_support::RemoteTransport = {
            let injected = injected.clone();
            Arc::new(move |req| injected.send(req))
        };

        let mut fixture = Fixture::new(Box::new(|_, _| div().into_any_element()));
        install_remote(
            &mut fixture,
            None,
            &ordinary,
            RemoteImageLimits::default().memory_bytes,
        );

        fixture.replace(Box::new(move |_, _| {
            with_remote_transport_for_test(
                Image::new(ImageSource::Url(remote::URL.into()))
                    .decorative()
                    .id("injected"),
                transport.clone(),
            )
            .into_any_element()
        }));
        fixture.settle();
        assert!(is_blue(pixel(&fixture.snapshot("injected").paint)));

        fixture.replace(Box::new(|_, _| {
            Image::new(ImageSource::Url(remote::URL.into()))
                .decorative()
                .id("ordinary")
                .into_any_element()
        }));
        fixture.settle();
        assert!(matches!(
            fixture.snapshot("ordinary").paint,
            Paint::Fallback
        ));
        assert_eq!(injected.hits(), [remote::URL]);
        assert_eq!(ordinary.hits(), [remote::URL]);
    }
}

#[test]
fn shrinking_memory_limit_drops_least_recently_used_images_at_once() {
    let decoded_cost = 16 * 16 * 4;
    let names = [
        "sample/a0.png",
        "sample/a1.png",
        "sample/a2.png",
        "sample/a3.png",
    ];
    let assets = Arc::new(CountingAssets::new(names.iter().enumerate().map(
        |(i, &name)| {
            (
                name,
                Some(Arc::from(solid_png(16, 16, [i as u8 * 60, 0, 255]))),
            )
        },
    )));
    let mut fixture = Fixture::with_assets(Box::new(|_, _| div().into_any_element()), assets);
    install_remote(
        &mut fixture,
        None,
        &remote::Script::default(),
        4 * decoded_cost,
    );

    let mount = |fixture: &mut Fixture, name: &'static str, first_frame_only: bool| {
        fixture.replace(Box::new(move |_, _| {
            Image::new(ImageSource::Asset(name.into()))
                .decorative()
                .id("slot")
                .into_any_element()
        }));
        if first_frame_only {
            fixture.draw();
        } else {
            fixture.settle();
        }
    };

    for name in names {
        mount(&mut fixture, name, false);
        assert!(matches!(
            fixture.snapshot("slot").paint,
            Paint::Raster { .. }
        ));
    }
    assert_eq!(fixture.probe.decode_starts().len(), 4);

    // Touch a0 so LRU order is [a1, a2, a3, a0].
    mount(&mut fixture, names[0], true);
    assert!(matches!(
        fixture.snapshot("slot").paint,
        Paint::Raster { .. }
    ));
    assert_eq!(fixture.probe.decode_starts().len(), 4);

    // Unmount everything, then shrink the limit from 4 images to 2 images.
    fixture.replace(Box::new(|_, _| div().into_any_element()));
    fixture.settle();
    install_remote(
        &mut fixture,
        None,
        &remote::Script::default(),
        2 * decoded_cost,
    );

    // a3 and a0 remain cached on the first frame.
    mount(&mut fixture, names[3], true);
    assert!(matches!(
        fixture.snapshot("slot").paint,
        Paint::Raster { .. }
    ));
    mount(&mut fixture, names[0], true);
    assert!(matches!(
        fixture.snapshot("slot").paint,
        Paint::Raster { .. }
    ));
    assert_eq!(fixture.probe.decode_starts().len(), 4);

    // a1 and a2 were evicted immediately when the limit shrank.
    mount(&mut fixture, names[1], true);
    assert!(matches!(fixture.snapshot("slot").paint, Paint::Empty));
    mount(&mut fixture, names[2], true);
    assert!(matches!(fixture.snapshot("slot").paint, Paint::Empty));

    // Shrinking to 0 drops the remaining images immediately too.
    fixture.replace(Box::new(|_, _| div().into_any_element()));
    fixture.settle();
    install_remote(&mut fixture, None, &remote::Script::default(), 0);
    mount(&mut fixture, names[3], true);
    assert!(matches!(fixture.snapshot("slot").paint, Paint::Empty));
    mount(&mut fixture, names[0], true);
    assert!(matches!(fixture.snapshot("slot").paint, Paint::Empty));
}

#[test]
fn avatar_changing_from_source_to_none_and_back_shows_current_image_and_resets_failure() {
    let assets = Arc::new(CountingAssets::new([
        ("sample/photo.png", Some(Arc::from(PNG))),
        ("sample/missing.png", None),
    ]));
    let mut fixture =
        Fixture::with_assets(Box::new(|_, _| div().into_any_element()), assets.clone());
    let show = |fixture: &mut Fixture, source: Option<ImageSource>, first_frame_only: bool| {
        fixture.replace(Box::new(move |_, _| {
            let mut avatar = Avatar::new("Ada").id("same");
            if let Some(src) = &source {
                avatar = avatar.image(src.clone());
            }
            avatar.into_any_element()
        }));
        if first_frame_only {
            fixture.draw();
        } else {
            fixture.settle();
        }
    };

    // Cached source -> None -> same source reuses memory cache on first frame.
    show(
        &mut fixture,
        Some(ImageSource::Asset("sample/photo.png".into())),
        false,
    );
    assert_eq!(pixel(&fixture.snapshot("same").paint), RED);
    assert_eq!(assets.calls("sample/photo.png"), 1);
    assert_eq!(fixture.probe.decode_starts().len(), 1);

    show(&mut fixture, None, false);
    assert!(matches!(&fixture.snapshot("same").paint, Paint::Initials(s) if s == "A"));

    show(
        &mut fixture,
        Some(ImageSource::Asset("sample/photo.png".into())),
        true,
    );
    assert_eq!(pixel(&fixture.snapshot("same").paint), RED);
    assert_eq!(assets.calls("sample/photo.png"), 1);
    assert_eq!(fixture.probe.decode_starts().len(), 1);

    // Failing source -> None -> same source (now available) starts a fresh load even with retry=0.
    show(
        &mut fixture,
        Some(ImageSource::Asset("sample/missing.png".into())),
        false,
    );
    assert!(matches!(&fixture.snapshot("same").paint, Paint::Initials(s) if s == "A"));
    assert_eq!(assets.calls("sample/missing.png"), 1);

    assets.set("sample/missing.png", Some(Arc::from(PNG)));
    show(&mut fixture, None, false);
    assert!(matches!(&fixture.snapshot("same").paint, Paint::Initials(s) if s == "A"));

    show(
        &mut fixture,
        Some(ImageSource::Asset("sample/missing.png".into())),
        false,
    );
    assert_eq!(pixel(&fixture.snapshot("same").paint), RED);
    assert_eq!(assets.calls("sample/missing.png"), 2);
    assert_eq!(fixture.probe.decode_starts().len(), 2);
}

#[test]
fn image_changing_transport_for_same_url_shows_right_image_and_starts_right_loads() {
    let ordinary = remote::Script::default();
    ordinary.offline();
    let script_a = remote::Script::default();
    script_a.respond(remote::png());
    let script_b = remote::Script::default();
    script_b.respond(remote::response(200, "image/jpeg", JPEG));

    let transport_a: yard_ui::image::test_support::RemoteTransport = {
        let s = script_a.clone();
        Arc::new(move |req| s.send(req))
    };
    let transport_b: yard_ui::image::test_support::RemoteTransport = {
        let s = script_b.clone();
        Arc::new(move |req| s.send(req))
    };

    let mut fixture = Fixture::new(Box::new(|_, _| div().into_any_element()));
    install_remote(
        &mut fixture,
        None,
        &ordinary,
        RemoteImageLimits::default().memory_bytes,
    );

    let show = |fixture: &mut Fixture,
                transport: Option<yard_ui::image::test_support::RemoteTransport>,
                first_frame_only: bool| {
        fixture.replace(Box::new(move |_, _| {
            let mut image = Image::new(ImageSource::Url(remote::URL.into()))
                .decorative()
                .id("same-url");
            if let Some(t) = &transport {
                image = with_remote_transport_for_test(image, t.clone());
            }
            image.into_any_element()
        }));
        if first_frame_only {
            fixture.draw();
        } else {
            fixture.settle();
        }
    };

    // Start on transport A -> RED.
    show(&mut fixture, Some(transport_a.clone()), false);
    assert!(is_red(pixel(&fixture.snapshot("same-url").paint)));
    assert_eq!(script_a.hits(), [remote::URL]);
    assert!(script_b.hits().is_empty());
    assert!(ordinary.hits().is_empty());

    // Switch same element to transport B -> BLUE, one load on B.
    show(&mut fixture, Some(transport_b), false);
    assert!(is_blue(pixel(&fixture.snapshot("same-url").paint)));
    assert_eq!(script_a.hits(), [remote::URL]);
    assert_eq!(script_b.hits(), [remote::URL]);
    assert!(ordinary.hits().is_empty());

    // Switch back to transport A -> RED on first frame from cache, no new load.
    show(&mut fixture, Some(transport_a), true);
    assert!(is_red(pixel(&fixture.snapshot("same-url").paint)));
    assert_eq!(script_a.hits(), [remote::URL]);
    assert_eq!(script_b.hits(), [remote::URL]);
    assert!(ordinary.hits().is_empty());

    // Switch to ordinary transport (offline) -> Fallback, one load on ordinary.
    show(&mut fixture, None, false);
    assert!(matches!(
        fixture.snapshot("same-url").paint,
        Paint::Fallback
    ));
    assert_eq!(script_a.hits(), [remote::URL]);
    assert_eq!(script_b.hits(), [remote::URL]);
    assert_eq!(ordinary.hits(), [remote::URL]);
}
