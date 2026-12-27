//! Acceptance tests for startup menu localization, live menu rebuilds on
//! `language.locale` change, and the macOS Window menu contract.
//!
//! GPUI's `TestPlatform::set_menus` records `OwnedMenu` values in memory and
//! exposes them through `cx.get_menus()`, so startup and live rebuilds are
//! verified directly against `cx.get_menus()`. Because `TestPlatform` does not
//! create an AppKit `NSMenu` (`NSApp.mainMenu`/`windowsMenu`), the macOS Window
//! menu test verifies both that `cx.get_menus()` preserves `name == "Window"`
//! for GPUI and that `yard_shell::set_menus` translates its shown title through
//! `yard_shell`'s catalog on macOS.

// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
use gpui::{App, Menu, MenuItem, OwnedMenu, OwnedMenuItem, TestAppContext};
use serde_json::json;
use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    sync::{
        Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_app::{Application, Backends, OpenUrls};
use yard_paths::Paths;
use yard_product::Product;
use yard_settings::WriteOutcome;
use yard_shell::{AutostartBackend, NewWindow, Quit, SecretStore, ToggleZoom, TrayBackend};

static TRACE_LOCK: Mutex<()> = Mutex::new(());

fn lock() -> MutexGuard<'static, ()> {
    TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-app-i18n-menus-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn test_app() -> Application {
    Application {
        product: Product {
            name: "North Star",
            version: "0.1.0",
            identifier: "test.yard.northstar",
        },
        url_scheme: "northstar",
        update_url: "",
        packaging: "",
        window_icon: None,
        bars: yard_app::Bars::default(),
        window: Default::default(),
    }
}

fn register_app_catalogs(cx: &mut App) {
    yard_i18n::register(
        cx,
        "app",
        "en",
        r#"{
            "menu.quit": "Quit {name}",
            "menu.file": "File",
            "menu.new_window": "New Window",
            "menu.view": "View",
            "menu.zoom": "Zoom"
        }"#,
    )
    .unwrap();
    yard_i18n::register(
        cx,
        "app",
        "vi",
        r#"{
            "menu.quit": "Thoát {name}",
            "menu.file": "Tệp",
            "menu.new_window": "Cửa sổ mới",
            "menu.view": "Hiển thị",
            "menu.zoom": "Phóng to"
        }"#,
    )
    .unwrap();
}

fn test_menus(product: &Product, cx: &App) -> Vec<Menu> {
    vec![
        Menu::new(product.name).items(vec![MenuItem::action(
            yard_i18n::t_with(cx, "app.menu.quit", &[("name", product.name)]),
            Quit,
        )]),
        Menu::new(yard_i18n::t(cx, "app.menu.file")).items(vec![MenuItem::action(
            yard_i18n::t(cx, "app.menu.new_window"),
            NewWindow,
        )]),
        Menu::new(yard_i18n::t(cx, "app.menu.view")).items(vec![MenuItem::action(
            yard_i18n::t(cx, "app.menu.zoom"),
            ToggleZoom,
        )]),
    ]
}

fn menus_with_window_menu(product: &Product, cx: &App) -> Vec<Menu> {
    vec![
        Menu::new(product.name).items(vec![MenuItem::action(
            yard_i18n::t_with(cx, "app.menu.quit", &[("name", product.name)]),
            Quit,
        )]),
        Menu::new(yard_i18n::t(cx, "app.menu.file")).items(vec![MenuItem::action(
            yard_i18n::t(cx, "app.menu.new_window"),
            NewWindow,
        )]),
        Menu::new("Window").items(vec![MenuItem::action(
            yard_i18n::t(cx, "app.menu.zoom"),
            ToggleZoom,
        )]),
    ]
}

fn memory_backends() -> Backends {
    Backends {
        secret_store: Some(SecretStore::memory()),
        tray_backend: Some(TrayBackend::memory()),
        autostart_backend: Some(AutostartBackend::memory()),
    }
}

// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
fn summarize(menus: &[OwnedMenu]) -> Vec<(String, Vec<(String, &'static str)>)> {
    menus
        .iter()
        .map(|menu| {
            let items = menu
                .items
                .iter()
                .map(|item| match item {
                    OwnedMenuItem::Action { name, action, .. } => (name.to_string(), action.name()),
                    OwnedMenuItem::Separator => (String::new(), ""),
                    OwnedMenuItem::Submenu(sub) => (sub.name.to_string(), ""),
                    OwnedMenuItem::SystemMenu(sys) => (sys.name.to_string(), ""),
                })
                .collect();
            (menu.name.to_string(), items)
        })
        .collect()
}

fn expected_en_menus() -> Vec<(String, Vec<(String, &'static str)>)> {
    vec![
        (
            "North Star".into(),
            vec![("Quit North Star".into(), "yard::Quit")],
        ),
        (
            "File".into(),
            vec![("New Window".into(), "yard::NewWindow")],
        ),
        ("View".into(), vec![("Zoom".into(), "yard::ToggleZoom")]),
    ]
}

fn expected_vi_menus() -> Vec<(String, Vec<(String, &'static str)>)> {
    vec![
        (
            "North Star".into(),
            vec![("Thoát North Star".into(), "yard::Quit")],
        ),
        ("Tệp".into(), vec![("Cửa sổ mới".into(), "yard::NewWindow")]),
        (
            "Hiển thị".into(),
            vec![("Phóng to".into(), "yard::ToggleZoom")],
        ),
    ]
}

#[gpui::test]
fn menus_built_at_startup_use_english_by_default(cx: &mut TestAppContext) {
    let _guard = lock();
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    fs::create_dir_all(paths.settings_file().parent().unwrap()).unwrap();
    fs::write(paths.settings_file(), "{}\n").unwrap();
    let open_urls = RefCell::new(OpenUrls::default());

    cx.update(|cx| {
        register_app_catalogs(cx);
        yard_app::init_with_backends(
            cx,
            test_app(),
            &paths,
            &[],
            test_menus,
            &open_urls,
            memory_backends(),
        );

        assert_eq!(yard_i18n::locale(cx).as_str(), "en");
        let shown = cx.get_menus().expect("GPUI test platform exposes menus");
        assert_eq!(summarize(&shown), expected_en_menus());
    });
}

#[gpui::test]
fn menus_built_at_startup_follow_configured_vietnamese_locale(cx: &mut TestAppContext) {
    let _guard = lock();
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    fs::create_dir_all(paths.settings_file().parent().unwrap()).unwrap();
    fs::write(paths.settings_file(), r#"{"language": {"locale": "vi"}}"#).unwrap();
    let open_urls = RefCell::new(OpenUrls::default());

    cx.update(|cx| {
        register_app_catalogs(cx);
        yard_app::init_with_backends(
            cx,
            test_app(),
            &paths,
            &[],
            test_menus,
            &open_urls,
            memory_backends(),
        );

        assert_eq!(yard_i18n::locale(cx).as_str(), "vi");
        let shown = cx.get_menus().expect("GPUI test platform exposes menus");
        assert_eq!(summarize(&shown), expected_vi_menus());
    });
}

#[gpui::test]
fn changing_language_setting_rebuilds_menus_in_new_language(cx: &mut TestAppContext) {
    let _guard = lock();
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    fs::create_dir_all(paths.settings_file().parent().unwrap()).unwrap();
    fs::write(paths.settings_file(), "{}\n").unwrap();
    let open_urls = RefCell::new(OpenUrls::default());

    cx.update(|cx| {
        register_app_catalogs(cx);
        yard_app::init_with_backends(
            cx,
            test_app(),
            &paths,
            &[],
            test_menus,
            &open_urls,
            memory_backends(),
        );
        let shown = cx.get_menus().expect("GPUI test platform exposes menus");
        assert_eq!(summarize(&shown), expected_en_menus());
    });

    // Live change via `yard_settings::write_value`: `en` -> `vi`.
    let task = cx.update(|cx| yard_settings::write_value(cx, "language", "locale", json!("vi")));
    let outcome = settle(cx, task);
    assert_eq!(outcome, WriteOutcome::Written);
    cx.read(|cx| {
        assert_eq!(yard_i18n::locale(cx).as_str(), "vi");
        let shown = cx.get_menus().expect("GPUI test platform exposes menus");
        assert_eq!(summarize(&shown), expected_vi_menus());
    });

    // Live change via settings.json reload on disk: `vi` -> `en`.
    fs::write(paths.settings_file(), r#"{"language": {"locale": "en"}}"#).unwrap();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    cx.read(|cx| {
        assert_eq!(yard_i18n::locale(cx).as_str(), "en");
        let shown = cx.get_menus().expect("GPUI test platform exposes menus");
        assert_eq!(summarize(&shown), expected_en_menus());
    });
}

#[cfg(target_os = "macos")]
mod macos_window_menu_trace {
    use std::{
        collections::BTreeMap,
        sync::{Arc, Mutex},
    };

    #[derive(Clone, Default)]
    pub struct LookupTrace(Arc<Mutex<Vec<String>>>);

    impl LookupTrace {
        pub fn clear(&self) {
            self.0.lock().unwrap_or_else(|e| e.into_inner()).clear();
        }

        pub fn snapshot(&self) -> Vec<String> {
            self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
        }
    }

    #[derive(Default)]
    struct FieldMap(BTreeMap<String, String>);

    impl tracing::field::Visit for FieldMap {
        fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
            self.0.insert(field.name().to_owned(), value.to_owned());
        }

        fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
            self.0.insert(
                field.name().to_owned(),
                format!("{value:?}").trim_matches('"').to_owned(),
            );
        }
    }

    impl tracing::Subscriber for LookupTrace {
        fn register_callsite(
            &self,
            _: &'static tracing::Metadata<'static>,
        ) -> tracing::subscriber::Interest {
            tracing::subscriber::Interest::sometimes()
        }

        fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
            true
        }

        fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }

        fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

        fn event(&self, event: &tracing::Event<'_>) {
            if !event.metadata().target().starts_with("yard_i18n") {
                return;
            }
            let mut fields = FieldMap::default();
            event.record(&mut fields);
            if fields.0.get("message").map(String::as_str) == Some("translated")
                && let Some(key) = fields.0.get("key")
            {
                self.0
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(key.clone());
            }
        }

        fn enter(&self, _: &tracing::span::Id) {}
        fn exit(&self, _: &tracing::span::Id) {}
    }

    pub fn yard_shell_window_keys() -> Vec<(String, String)> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .expect("workspace root")
            .join("crates/yard_shell/locales");
        let en: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(root.join("en.json")).expect("en.json"))
                .expect("valid en.json");
        let vi: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(root.join("vi.json")).expect("vi.json"))
                .expect("valid vi.json");
        let matches: Vec<(String, String)> = en
            .as_object()
            .expect("en.json object")
            .iter()
            .filter(|(_, value)| value.as_str() == Some("Window"))
            .map(|(key, _)| {
                let vi_val = vi
                    .as_object()
                    .expect("vi.json object")
                    .get(key)
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_else(|| panic!("yard_shell vi.json missing {key:?}"))
                    .to_owned();
                assert_ne!(
                    vi_val, "Window",
                    "yard_shell.{key} must translate \"Window\" into Vietnamese"
                );
                (format!("yard_shell.{key}"), vi_val)
            })
            .collect();
        assert!(
            !matches.is_empty(),
            "crates/yard_shell/locales/en.json must define a \"Window\" key for the macOS Window menu title"
        );
        matches
    }
}

#[gpui::test]
fn macos_window_menu_keeps_english_name_and_translates_shown_title(cx: &mut TestAppContext) {
    let _guard = lock();
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    fs::create_dir_all(paths.settings_file().parent().unwrap()).unwrap();
    fs::write(paths.settings_file(), "{}\n").unwrap();
    let open_urls = RefCell::new(OpenUrls::default());

    let run_test = || {
        cx.update(|cx| {
            register_app_catalogs(cx);
            yard_app::init_with_backends(
                cx,
                test_app(),
                &paths,
                &[],
                menus_with_window_menu,
                &open_urls,
                memory_backends(),
            );
            let shown = cx.get_menus().expect("GPUI test platform exposes menus");
            let names: Vec<&str> = shown.iter().map(|menu| menu.name.as_ref()).collect();
            assert_eq!(names, ["North Star", "File", "Window"]);
        });
    };

    #[cfg(not(target_os = "macos"))]
    {
        run_test();
        let task =
            cx.update(|cx| yard_settings::write_value(cx, "language", "locale", json!("vi")));
        let outcome = settle(cx, task);
        assert_eq!(outcome, WriteOutcome::Written);
        cx.read(|cx| {
            let shown = cx.get_menus().expect("GPUI test platform exposes menus");
            let names: Vec<&str> = shown.iter().map(|menu| menu.name.as_ref()).collect();
            assert_eq!(names, ["North Star", "Tệp", "Window"]);
        });
    }

    #[cfg(target_os = "macos")]
    {
        let window_keys = macos_window_menu_trace::yard_shell_window_keys();
        let trace = macos_window_menu_trace::LookupTrace::default();
        tracing::subscriber::with_default(trace.clone(), || {
            tracing::callsite::rebuild_interest_cache();
            run_test();

            trace.clear();
            let task =
                cx.update(|cx| yard_settings::write_value(cx, "language", "locale", json!("vi")));
            let outcome = settle(cx, task);
            assert_eq!(outcome, WriteOutcome::Written);

            // GPUI's macOS platform identifies the OS Windows menu by literal `name == "Window"`,
            // so `OwnedMenu.name` must stay `"Window"` while sibling menus and items translate.
            cx.read(|cx| {
                assert_eq!(yard_i18n::locale(cx).as_str(), "vi");
                let shown = cx.get_menus().expect("GPUI test platform exposes menus");
                assert_eq!(
                    summarize(&shown),
                    vec![
                        (
                            "North Star".into(),
                            vec![("Thoát North Star".into(), "yard::Quit")],
                        ),
                        ("Tệp".into(), vec![("Cửa sổ mới".into(), "yard::NewWindow")],),
                        (
                            "Window".into(),
                            vec![("Phóng to".into(), "yard::ToggleZoom")],
                        ),
                    ]
                );
            });

            // Verify `yard_shell::set_menus` looked up the translated shown title for `"Window"`.
            let lookups = trace.snapshot();
            let matched = window_keys
                .iter()
                .find(|(full_key, _)| lookups.contains(full_key));
            let (full_key, expected_vi) = matched.unwrap_or_else(|| {
                panic!(
                    "expected yard_shell::set_menus to translate the macOS Window menu title in \"vi\" via one of {:?}, got {lookups:#?}",
                    window_keys.iter().map(|(k, _)| k).collect::<Vec<_>>()
                )
            });
            cx.read(|cx| {
                assert_eq!(yard_i18n::t(cx, full_key).as_str(), expected_vi.as_str());
            });
        });
    }
}

fn settle<T: 'static>(cx: &TestAppContext, task: gpui::Task<T>) -> T {
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    slot.borrow_mut().take().expect("task did not complete")
}
