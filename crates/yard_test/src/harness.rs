use gpui::{
    AnyWindowHandle, App, AssetSource, Global, HeadlessAppContext, KeyUpEvent, Keystroke, Menu,
    NoopTextSystem, TestAppContext, VisualTestContext, WindowHandle,
};
use serde_json::Value;
use std::{cell::RefCell, fs, path::PathBuf, rc::Rc, sync::Arc, time::Duration};
use tempfile::TempDir;
use yard_app::{Application, ApplicationAssets, Backends, Init, OpenUrls};
use yard_paths::Paths;
use yard_product::Product;
use yard_shell::{AutostartBackend, SecretStore, Shell, TrayBackend};

mod dock_taskbar;
mod global_shortcuts;
mod spellcheck;
mod system_events;
use dock_taskbar::{DockTaskbarFixture, install_test_dock_taskbar};
use global_shortcuts::{GlobalShortcutsFixture, install_test_global_shortcuts};
use spellcheck::{SpellcheckFixture, install_test_spellcheck};
use system_events::{SystemEventsFixture, install_test_system_events};

const DEFAULT_APPLICATION: Application = Application {
    product: Product {
        name: "Test App",
        version: "0.0.0",
        identifier: "test.yard.app",
    },
    url_scheme: "yardtest",
    update_url: "",
    packaging: "",
    window_icon: None,
    bars: yard_app::Bars::DEFAULT,
    window: yard_app::WindowDefaults::DEFAULT,
};

/// Sends both phases of a key press, including the key-up that activates focused buttons.
pub fn press_key(visual: &mut VisualTestContext, key: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os(key, os)
        .expect("valid keystroke")
        .with_simulated_ime();
    visual.update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
    visual.simulate_event(KeyUpEvent { keystroke });
}

pub struct TestAppBuilder {
    application: Application,
    extensions: Vec<(&'static str, Init)>,
    menus: fn(&Product, &App) -> Vec<Menu>,
    settings: Value,
    assets: Option<ApplicationAssets>,
    http_client: Option<yard_shell::yard_http::HttpClient>,
}

impl TestAppBuilder {
    pub fn http_client(mut self, client: yard_shell::yard_http::HttpClient) -> Self {
        self.http_client = Some(client);
        self
    }

    pub fn application(mut self, application: Application) -> Self {
        self.application = application;
        self
    }

    pub fn extension(mut self, name: &'static str, init: Init) -> Self {
        self.extensions.push((name, init));
        self
    }

    pub fn menus(mut self, menus: fn(&Product, &App) -> Vec<Menu>) -> Self {
        self.menus = menus;
        self
    }

    pub fn settings(mut self, settings: Value) -> Self {
        self.settings = settings;
        self
    }

    /// Mounts an application asset source for [Self::boot_headless].
    pub fn asset_source(mut self, prefix: impl Into<String>, source: Arc<dyn AssetSource>) -> Self {
        self.assets = Some(ApplicationAssets::new(prefix, source));
        self
    }

    /// Boots with the same icon and application asset routing as native startup.
    pub fn boot_headless(mut self) -> (TestApp, HeadlessAppContext) {
        let _group =
            tracing::info_span!("test-app-boot", extensions = self.extensions.len()).entered();
        let assets = self.assets.take().unwrap_or_default();
        let mut cx =
            HeadlessAppContext::with_asset_source(Arc::new(NoopTextSystem), Arc::new(assets));
        let (pending, opened) = cx.update(|cx| self.initialize(cx));
        cx.run_until_parked();
        let window = opened
            .borrow_mut()
            .take()
            .expect("application opened a window");
        let app = cx.update(|cx| pending.finish(window, cx));
        cx.update_window(app.window.into(), |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .expect("draw test application window");
        cx.run_until_parked();
        tracing::debug!("window drawn");
        (app, cx)
    }

    pub fn boot(self, cx: &mut TestAppContext) -> TestApp {
        assert!(
            self.assets.is_none(),
            "use boot_headless to install application assets"
        );
        let _group =
            tracing::info_span!("test-app-boot", extensions = self.extensions.len()).entered();
        let (pending, opened) = cx.update(|cx| self.initialize(cx));
        cx.run_until_parked();
        let window = opened
            .borrow_mut()
            .take()
            .expect("application opened a window");
        let app = cx.update(|cx| pending.finish(window, cx));
        app.draw(cx);
        tracing::debug!("window drawn");
        app
    }

    fn initialize(self, cx: &mut App) -> (PendingTestApp, Rc<RefCell<Option<AnyWindowHandle>>>) {
        assert!(
            !cx.has_global::<BootStarted>(),
            "TestApp::boot requires a fresh TestAppContext"
        );
        cx.set_global(BootStarted);
        if let Some(client) = self.http_client {
            yard_shell::set_http_client(cx, client);
        }
        let home = TestHome(Rc::new(
            TempDir::new().expect("create test application home"),
        ));
        let home_path = home.path();
        fs::create_dir_all(&home_path).expect("create test application home");
        let paths = Paths::under(&home_path);
        tracing::debug!("home created");
        save_settings(&paths, &self.settings);
        tracing::debug!("settings written");

        let tray_backend = TrayBackend::memory();
        let dock_taskbar_backend = install_test_dock_taskbar(cx);
        let system_events_backend = install_test_system_events(cx);
        let global_shortcuts_backend = install_test_global_shortcuts(cx);
        let spellcheck_backend = install_test_spellcheck(cx);
        let opened = Rc::new(RefCell::new(None));
        let slot = opened.clone();
        yard_app::init_with_backends(
            cx,
            self.application,
            &paths,
            &self.extensions,
            self.menus,
            &RefCell::new(OpenUrls::default()),
            Backends {
                secret_store: Some(SecretStore::memory()),
                tray_backend: Some(tray_backend.clone()),
                autostart_backend: Some(AutostartBackend::memory()),
            },
        );
        let pending = yard_app::open_window(cx, self.application, None, None);
        cx.spawn(async move |_| {
            *slot.borrow_mut() = Some(pending.await);
        })
        .detach();
        cx.set_global(HomeRoot {
            _dir: home.0.clone(),
        });
        cx.on_app_quit(move |_| {
            let home_path = home_path.clone();
            async move {
                // The test home may already be gone.
                fs::remove_dir_all(home_path).ok();
            }
        })
        .detach();

        (
            PendingTestApp {
                dock_taskbar_backend,
                paths,
                tray_backend,
                system_events_backend,
                global_shortcuts_backend,
                spellcheck_backend,
                home,
            },
            opened,
        )
    }
}

struct PendingTestApp {
    dock_taskbar_backend: DockTaskbarFixture,
    paths: Paths,
    tray_backend: TrayBackend,
    system_events_backend: SystemEventsFixture,
    global_shortcuts_backend: GlobalShortcutsFixture,
    spellcheck_backend: SpellcheckFixture,
    home: TestHome,
}

impl PendingTestApp {
    fn finish(self, window: AnyWindowHandle, cx: &mut App) -> TestApp {
        let window = window
            .downcast::<Shell>()
            .expect("application opened a Shell window");
        yard_shell::files_ready(cx);
        TestApp {
            _dock_taskbar_backend: self.dock_taskbar_backend,
            paths: self.paths,
            window,
            tray_backend: self.tray_backend,
            _system_events_backend: self.system_events_backend,
            _global_shortcuts_backend: self.global_shortcuts_backend,
            _spellcheck_backend: self.spellcheck_backend,
            _home: self.home,
        }
    }
}

/// An isolated headless application. Boot one `TestApp` per test on a fresh GPUI test context.
/// A context is used as soon as boot begins, including when initialization panics.
/// Boot before capturing logs for a single operation. GPUI's test context has no asset source,
/// so icons and images from `yard_ui`'s bundled assets cannot load.
///
/// If a test panics with a data request still queued, the database worker may recreate the
/// test home under the system's temporary directory after the test ends.
pub struct TestApp {
    _dock_taskbar_backend: DockTaskbarFixture,
    paths: Paths,
    window: WindowHandle<Shell>,
    tray_backend: TrayBackend,
    _system_events_backend: SystemEventsFixture,
    _global_shortcuts_backend: GlobalShortcutsFixture,
    _spellcheck_backend: SpellcheckFixture,
    _home: TestHome,
}

impl TestApp {
    pub fn builder() -> TestAppBuilder {
        TestAppBuilder {
            application: DEFAULT_APPLICATION,
            extensions: Vec::new(),
            menus: |_, _| Vec::new(),
            settings: serde_json::json!({}),
            assets: None,
            http_client: None,
        }
    }

    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    pub fn window(&self) -> WindowHandle<Shell> {
        self.window
    }

    pub fn tray_backend(&self) -> &TrayBackend {
        &self.tray_backend
    }

    pub fn visual(&self, cx: &TestAppContext) -> VisualTestContext {
        VisualTestContext::from_window(self.window.into(), cx)
    }

    pub fn draw(&self, cx: &mut TestAppContext) {
        AnyWindowHandle::from(self.window)
            .update(cx, |_, window, cx| {
                window.refresh();
                let _arena_clear_needed = window.draw(cx);
            })
            .expect("draw test application window");
        cx.run_until_parked();
    }

    pub fn write_settings(&self, cx: &mut TestAppContext, settings: Value) {
        let _group = tracing::info_span!("test-settings-write").entered();
        save_settings(&self.paths, &settings);
        tracing::debug!("settings written");
        // The startup watcher owns the reload operation. Advance its virtual timer.
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        tracing::debug!("settings watcher polled");
    }
}

struct TestHome(Rc<TempDir>);

impl TestHome {
    fn parent(&self) -> PathBuf {
        self.0.path().join("app")
    }

    fn path(&self) -> PathBuf {
        self.parent().join("home")
    }
}

impl Drop for TestHome {
    fn drop(&mut self) {
        // Shell state saves can still fire on the test clock after this handle drops.
        // A file at the parent path stops queued writes from recreating the home.
        let parent = self.parent();
        // The quit hook may already have removed the parent.
        fs::remove_dir_all(&parent).ok();
        // A sentinel may already exist to stop late test saves.
        fs::File::create_new(parent).ok();
    }
}

struct BootStarted;

impl Global for BootStarted {}

// Keep the parent file until the GPUI context releases its globals.
struct HomeRoot {
    _dir: Rc<TempDir>,
}

impl Global for HomeRoot {}

fn save_settings(paths: &Paths, settings: &Value) {
    let mut bytes = serde_json::to_vec_pretty(settings).expect("encode test settings");
    bytes.push(b'\n');
    yard_paths::write_atomic(&paths.settings_file(), &bytes).expect("write test settings");
}
