use gpui::{AnyWindowHandle, App, Bounds, Pixels, Size, TestAppContext, WindowBounds, point, px};
use serde_json::json;
use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_app::{Application, Backends, OpenUrls, Product};
use yard_paths::Paths;
use yard_shell::{AutostartBackend, Extension, SecretStore, TrayBackend};

pub(super) fn application() -> Application {
    Application {
        product: Product {
            name: "Window Sizes Test",
            version: "0.1.0",
            identifier: "test.yard.window-sizes",
        },
        url_scheme: "window-sizes",
        update_url: "",
        packaging: "",
        window_icon: None,
        bars: Default::default(),
        window: Default::default(),
    }
}

pub(super) struct Fixture {
    directory: PathBuf,
    pub(super) paths: Paths,
}

struct SizeProbe(Extension);

impl gpui::Global for SizeProbe {}

impl Fixture {
    pub(super) fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "yard-window-sizes-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir(&directory).unwrap();
        let paths = Paths::under(&directory);
        Self { directory, paths }
    }

    pub(super) fn init(&self, cx: &mut App, app: Application) -> Extension {
        cx.set_app_identity(app.product.identifier, app.product.name);
        yard_app::init_with_backends(
            cx,
            app,
            &self.paths,
            &[("size-probe", |cx, extension| {
                cx.set_global(SizeProbe(extension.clone()));
            })],
            |_, _| Vec::new(),
            &RefCell::new(OpenUrls::default()),
            Backends {
                tray_backend: Some(TrayBackend::memory()),
                autostart_backend: Some(AutostartBackend::memory()),
                secret_store: Some(SecretStore::memory()),
            },
        );
        cx.global::<SizeProbe>().0.clone()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

pub(super) fn dimensions(width: f32, height: f32) -> Size<Pixels> {
    gpui::size(px(width), px(height))
}

pub(super) fn rect(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
    Bounds::new(point(px(x), px(y)), dimensions(width, height))
}

pub(super) fn bounds(cx: &mut TestAppContext, window: AnyWindowHandle) -> Bounds<Pixels> {
    let WindowBounds::Windowed(bounds) = window
        .update(cx, |_, window, _| window.window_bounds())
        .unwrap()
    else {
        panic!("expected a windowed window");
    };
    bounds
}

pub(super) fn write_json(file: &Path, json: serde_json::Value) {
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, json.to_string()).unwrap();
}

pub(super) fn saved_rect(x: f32, y: f32, width: f32, height: f32) -> serde_json::Value {
    json!({"state": "windowed", "x": x, "y": y, "width": width, "height": height})
}

pub(super) fn save_window(file: &Path, display: &str, bounds: serde_json::Value) {
    write_json(
        file,
        json!({"version": 1, "display": display, "bounds": bounds}),
    );
}
