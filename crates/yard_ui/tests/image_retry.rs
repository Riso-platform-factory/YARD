#[path = "support/image.rs"]
#[allow(dead_code)]
mod support;

use gpui::{AssetSource, IntoElement, ParentElement, SharedString, div};
use std::{
    borrow::Cow,
    cell::Cell,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};
use support::{Fixture, PNG};
use yard_ui::{
    Avatar, Image, ImageSource,
    image::test_support::{PLACEHOLDER_DELAY, Paint},
};

const RED: [u8; 4] = [255, 0, 0, 255];

struct ToggleAsset {
    available: AtomicBool,
    calls: AtomicUsize,
}

impl ToggleAsset {
    fn new(available: bool) -> Self {
        Self {
            available: AtomicBool::new(available),
            calls: AtomicUsize::new(0),
        }
    }

    fn set_available(&self, available: bool) {
        self.available.store(available, Ordering::SeqCst);
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl AssetSource for ToggleAsset {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        if path.starts_with("icons/") {
            return yard_ui::Assets.load(path);
        }
        if path == "sample/retry.png" {
            self.calls.fetch_add(1, Ordering::SeqCst);
            return Ok(self
                .available
                .load(Ordering::SeqCst)
                .then_some(Cow::Borrowed(PNG)));
        }
        Ok(None)
    }

    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

fn pixel(paint: &Paint) -> [u8; 4] {
    match paint {
        Paint::Raster { rgba_at_origin, .. } => *rgba_at_origin,
        other => panic!("expected raster paint, got {other:?}"),
    }
}

#[test]
fn failed_image_retries_once_per_new_count_and_ignores_repeated_counts() {
    let assets = Arc::new(ToggleAsset::new(false));
    let attempt = Rc::new(Cell::new(0usize));
    let a = attempt.clone();
    let mut fixture = Fixture::with_assets(
        Box::new(move |_, _| {
            Image::new(ImageSource::Asset("sample/retry.png".into()))
                .decorative()
                .id("img")
                .retry(a.get())
                .into_any_element()
        }),
        assets.clone(),
    );

    // Initial failure.
    fixture.settle();
    assert!(matches!(fixture.snapshot("img").paint, Paint::Fallback));
    assert_eq!(assets.calls(), 1);

    // Same count does nothing however often it is drawn.
    for _ in 0..5 {
        fixture.draw();
        fixture.settle();
    }
    assert!(matches!(fixture.snapshot("img").paint, Paint::Fallback));
    assert_eq!(assets.calls(), 1);

    // New count while source still fails -> loads once more, shows failure again.
    attempt.set(1);
    fixture.settle();
    assert!(matches!(fixture.snapshot("img").paint, Paint::Fallback));
    assert_eq!(assets.calls(), 2);

    // Source recovers, but count stays 1 -> does NOT retry on its own.
    assets.set_available(true);
    for _ in 0..5 {
        fixture.draw();
        fixture.settle();
    }
    assert!(matches!(fixture.snapshot("img").paint, Paint::Fallback));
    assert_eq!(assets.calls(), 2);

    // New count 2 -> loads once more and shows the picture.
    attempt.set(2);
    fixture.settle();
    assert_eq!(pixel(&fixture.snapshot("img").paint), RED);
    assert_eq!(assets.calls(), 3);
    assert_eq!(fixture.probe.decode_starts().len(), 1);

    // Loaded image ignores further new counts and redraws.
    attempt.set(3);
    fixture.settle();
    attempt.set(4);
    fixture.settle();
    assert_eq!(pixel(&fixture.snapshot("img").paint), RED);
    assert_eq!(assets.calls(), 3);
    assert_eq!(fixture.probe.decode_starts().len(), 1);
}

#[test]
fn count_seen_while_loading_does_not_retry_when_that_load_fails() {
    let assets = Arc::new(ToggleAsset::new(false));
    let attempt = Rc::new(Cell::new(0usize));
    let a = attempt.clone();
    let mut fixture = Fixture::with_assets(
        Box::new(move |_, _| {
            Image::new(ImageSource::Asset("sample/retry.png".into()))
                .decorative()
                .id("img")
                .retry(a.get())
                .into_any_element()
        }),
        assets.clone(),
    );

    fixture.probe.pause_loads();
    fixture.settle();
    assert!(matches!(fixture.snapshot("img").paint, Paint::Empty));

    // Bump count while the initial load is still running.
    attempt.set(1);
    fixture.settle();
    attempt.set(2);
    fixture.settle();

    // Let the initial load fail. Count 2 was already seen while loading, so no retry.
    fixture.probe.resume_loads();
    fixture.settle();
    assert!(matches!(fixture.snapshot("img").paint, Paint::Fallback));
    assert_eq!(assets.calls(), 1);

    for _ in 0..3 {
        fixture.draw();
        fixture.settle();
    }
    assert!(matches!(fixture.snapshot("img").paint, Paint::Fallback));
    assert_eq!(assets.calls(), 1);

    // A brand-new count after failure retries and loads.
    assets.set_available(true);
    attempt.set(3);
    fixture.settle();
    assert_eq!(pixel(&fixture.snapshot("img").paint), RED);
    assert_eq!(assets.calls(), 2);
}

#[test]
fn two_failed_images_of_one_source_retried_together_make_one_load() {
    let assets = Arc::new(ToggleAsset::new(false));
    let attempt = Rc::new(Cell::new(0usize));
    let a = attempt.clone();
    let mut fixture = Fixture::with_assets(
        Box::new(move |_, _| {
            div()
                .child(
                    Image::new(ImageSource::Asset("sample/retry.png".into()))
                        .decorative()
                        .id("first")
                        .retry(a.get()),
                )
                .child(
                    Image::new(ImageSource::Asset("sample/retry.png".into()))
                        .decorative()
                        .id("second")
                        .retry(a.get()),
                )
                .into_any_element()
        }),
        assets.clone(),
    );

    fixture.settle();
    assert!(matches!(fixture.snapshot("first").paint, Paint::Fallback));
    assert!(matches!(fixture.snapshot("second").paint, Paint::Fallback));
    assert_eq!(assets.calls(), 1);

    assets.set_available(true);
    attempt.set(1);
    fixture.settle();
    assert_eq!(pixel(&fixture.snapshot("first").paint), RED);
    assert_eq!(pixel(&fixture.snapshot("second").paint), RED);
    assert_eq!(assets.calls(), 2);
    assert_eq!(fixture.probe.decode_starts().len(), 1);
}

#[test]
fn retry_hides_failure_and_shows_placeholder_after_the_usual_delay() {
    let assets = Arc::new(ToggleAsset::new(false));
    let attempt = Rc::new(Cell::new(0usize));
    let a = attempt.clone();
    let mut fixture = Fixture::with_assets(
        Box::new(move |_, _| {
            Image::new(ImageSource::Asset("sample/retry.png".into()))
                .decorative()
                .id("img")
                .retry(a.get())
                .into_any_element()
        }),
        assets.clone(),
    );

    fixture.settle();
    assert!(matches!(fixture.snapshot("img").paint, Paint::Fallback));

    fixture.probe.pause_loads();
    assets.set_available(true);
    attempt.set(1);
    fixture.settle();
    assert!(
        matches!(fixture.snapshot("img").paint, Paint::Empty),
        "failure must not remain shown while retrying"
    );

    fixture.advance(PLACEHOLDER_DELAY - Duration::from_millis(1));
    assert!(matches!(fixture.snapshot("img").paint, Paint::Empty));
    fixture.advance(Duration::from_millis(1));
    assert!(matches!(fixture.snapshot("img").paint, Paint::Placeholder));

    fixture.probe.resume_loads();
    fixture.settle();
    assert_eq!(pixel(&fixture.snapshot("img").paint), RED);
}

#[test]
fn avatar_retries_with_initials_and_ignores_counts_while_loading_or_loaded() {
    let assets = Arc::new(ToggleAsset::new(false));
    let attempt = Rc::new(Cell::new(0usize));
    let a = attempt.clone();
    let mut fixture = Fixture::with_assets(
        Box::new(move |_, _| {
            Avatar::new("Ada Lovelace")
                .id("avatar")
                .image(ImageSource::Asset("sample/retry.png".into()))
                .retry(a.get())
                .into_any_element()
        }),
        assets.clone(),
    );

    fixture.probe.pause_loads();
    fixture.settle();
    assert!(matches!(&fixture.snapshot("avatar").paint, Paint::Initials(s) if s == "AL"));

    // Count bumped while loading does not trigger a retry when it fails.
    attempt.set(1);
    fixture.settle();
    fixture.probe.resume_loads();
    fixture.settle();
    assert!(matches!(&fixture.snapshot("avatar").paint, Paint::Initials(s) if s == "AL"));
    assert_eq!(assets.calls(), 1);

    // Same count does nothing even after source recovers.
    assets.set_available(true);
    for _ in 0..3 {
        fixture.draw();
        fixture.settle();
    }
    assert!(matches!(&fixture.snapshot("avatar").paint, Paint::Initials(s) if s == "AL"));
    assert_eq!(assets.calls(), 1);

    // New count loads the photo.
    attempt.set(2);
    fixture.settle();
    assert_eq!(pixel(&fixture.snapshot("avatar").paint), RED);
    assert_eq!(assets.calls(), 2);

    // Loaded avatar ignores further new counts.
    attempt.set(3);
    fixture.settle();
    assert_eq!(pixel(&fixture.snapshot("avatar").paint), RED);
    assert_eq!(assets.calls(), 2);
}
