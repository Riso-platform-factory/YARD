#![cfg(feature = "dev")]

use gpui::{App, AssetSource, SharedString};
use std::{
    borrow::Cow,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use yard_shell::Extension;
use yard_test::TestApp;

const ART: &str = "sample/logo.svg";
const MISSING: &str = "sample/private-missing.svg";
const YARD_ICON: &str = "icons/close.svg";
const SVG: &[u8] = include_bytes!("../../yard_ui/tests/fixtures/images/red.svg");

struct SampleAssets;

impl AssetSource for SampleAssets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        assert!(path.starts_with("sample/"), "unexpected app lookup: {path}");
        Ok((path == ART).then_some(Cow::Borrowed(SVG)))
    }

    fn list(&self, prefix: &str) -> gpui::Result<Vec<SharedString>> {
        assert!(prefix.is_empty() || prefix.starts_with("sample/"));
        Ok(if ART.starts_with(prefix) {
            vec![ART.into()]
        } else {
            Vec::new()
        })
    }
}

static WARNINGS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static INSPECTED: AtomicBool = AtomicBool::new(false);

struct Diagnostics;

impl log::Log for Diagnostics {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() <= log::Level::Warn
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            WARNINGS.lock().unwrap().push(record.args().to_string());
        }
    }

    fn flush(&self) {}
}

fn inspect_startup_assets(cx: &mut App, _: &Extension) {
    let assets = cx.asset_source();
    let yard = assets
        .load(YARD_ICON)
        .unwrap()
        .expect("startup installed YARD icons");
    assert!(yard.starts_with(b"<svg"));
    assert_eq!(assets.load(ART).unwrap().as_deref(), Some(SVG));
    assert!(assets.load(MISSING).unwrap().is_none());
    let icons = assets.list("icons/").unwrap();
    assert!(icons.iter().any(|name| name.as_ref() == YARD_ICON));
    assert!(icons.iter().all(|name| name.starts_with("icons/")));
    assert_eq!(
        assets.list("sample/").unwrap(),
        [SharedString::new_static(ART)]
    );
    INSPECTED.store(true, Ordering::Relaxed);
}

#[test]
fn boot_routes_injected_application_assets_and_yards_icons() {
    // This binary contains one test because the diagnostic logger is process-wide.
    log::set_logger(&Diagnostics).unwrap();
    log::set_max_level(log::LevelFilter::Warn);
    let (_app, _cx) = TestApp::builder()
        .asset_source("sample/", Arc::new(SampleAssets))
        .extension("asset-inspector", inspect_startup_assets)
        .boot_headless();
    assert!(INSPECTED.load(Ordering::Relaxed));
    let warnings = WARNINGS.lock().unwrap();
    assert!(
        warnings.iter().all(|line| !line.contains(MISSING)),
        "asset miss leaked or invoked YARD icon warnings: {warnings:?}"
    );
}
