//! Acceptance tests for `yard_app`'s `window_options` and `init` with a
//! non-sample `Application` (North Star).

use gpui::{App, Global, Menu, MenuItem, TestAppContext};
use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_app::{Application, Init, OpenUrls};
use yard_paths::Paths;
use yard_product::Product;
use yard_shell::{Extension, NewWindow, Quit};

yard_log_capture::install_before_main!();

static ROUTING: std::sync::Mutex<()> = std::sync::Mutex::new(());

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-app-startup-{}-{}-{nanos:x}",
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

fn north_star(window_icon: Option<&'static [u8]>) -> Application {
    Application {
        product: Product {
            name: "North Star",
            version: "0.1.0",
            identifier: "test.yard.northstar",
        },
        url_scheme: "northstar",
        update_url: "",
        packaging: "",
        window_icon,
        bars: yard_app::Bars::default(),
        window: Default::default(),
    }
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn test_icon(blue: u8) -> (&'static [u8], gpui::BgraImage) {
    let rgba = image::RgbaImage::from_fn(4, 4, |x, y| {
        image::Rgba([(x * 60) as u8, (y * 60) as u8, blue, 255])
    });
    let mut bytes = std::io::Cursor::new(Vec::new());
    rgba.write_to(&mut bytes, image::ImageFormat::Png)
        .expect("test icon encodes as PNG");
    let png: &'static [u8] = Box::leak(bytes.into_inner().into_boxed_slice());
    let pixels = rgba
        .pixels()
        .flat_map(|&image::Rgba([r, g, b, a])| [b, g, r, a])
        .collect();
    (png, gpui::BgraImage::from_bgra(4, 4, pixels).unwrap())
}

#[derive(Default)]
struct Probe {
    init_calls: usize,
    urls: Vec<String>,
}

impl Global for Probe {}

fn probe_extension(cx: &mut App, extension: &Extension) {
    cx.default_global::<Probe>().init_calls += 1;
    extension.on_open_url(cx, |url, cx| {
        cx.default_global::<Probe>().urls.push(url.to_owned());
    });
}

fn test_menus(product: &Product, _: &gpui::App) -> Vec<Menu> {
    vec![
        Menu::new(product.name).items(vec![MenuItem::action(
            format!("Quit {}", product.name),
            Quit,
        )]),
        Menu::new("File").items(vec![MenuItem::action("New Window", NewWindow)]),
    ]
}

fn describe_item(item: &MenuItem) -> (&'static str, &str, &'static str) {
    match item {
        MenuItem::Separator => ("separator", "", ""),
        MenuItem::Action { name, action, .. } => ("action", name.as_str(), action.name()),
        MenuItem::Submenu(menu) => ("submenu", menu.name.as_ref(), ""),
        MenuItem::SystemMenu(menu) => ("system", menu.name.as_ref(), ""),
    }
}

#[gpui::test]
fn window_options_use_the_applications_title_app_id_and_icon(cx: &mut TestAppContext) {
    let _lock = ROUTING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    let (png, expected_icon) = test_icon(128);
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    let app = north_star(Some(png));
    #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
    let app = north_star(None);

    cx.update(|cx| {
        yard_ui::init(cx);
        let options = yard_app::window_options(app, cx);

        let title = options
            .titlebar
            .as_ref()
            .and_then(|bar| bar.title.as_deref());
        assert_eq!(title, Some("North Star"));
        assert_eq!(options.app_id.as_deref(), Some("test.yard.northstar"));

        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        {
            let icon = options
                .icon
                .as_deref()
                .expect("window_options decodes the window icon on Linux and FreeBSD");
            assert_eq!(icon, &expected_icon);
        }

        #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
        {
            assert!(
                options.icon.is_none(),
                "window_options leaves icon unset outside Linux and FreeBSD"
            );
        }
    });
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
#[gpui::test]
fn window_options_decode_each_applications_icon_independently(cx: &mut TestAppContext) {
    let _lock = ROUTING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    const INVALID_PNG: &[u8] = b"not a valid png";
    let (first_png, first_expected) = test_icon(32);
    let (second_png, second_expected) = test_icon(224);
    assert_ne!(first_expected, second_expected);

    let invalid_app = north_star(Some(INVALID_PNG));
    let first_app = north_star(Some(first_png));
    let second_app = Application {
        product: Product {
            name: "South Star",
            version: "0.2.0",
            identifier: "test.yard.southstar",
        },
        url_scheme: "southstar",
        update_url: "",
        packaging: "",
        window_icon: Some(second_png),
        bars: yard_app::Bars::default(),
        window: Default::default(),
    };

    cx.update(|cx| {
        yard_ui::init(cx);

        let invalid = yard_app::window_options(invalid_app, cx);
        assert!(
            invalid.icon.is_none(),
            "an undecodable window icon leaves options.icon unset"
        );

        let first = yard_app::window_options(first_app, cx);
        assert_eq!(
            first.icon.as_deref(),
            Some(&first_expected),
            "a valid icon after an undecodable one still decodes"
        );

        let second = yard_app::window_options(second_app, cx);
        assert_eq!(
            second.icon.as_deref(),
            Some(&second_expected),
            "a second application gets its own decoded icon"
        );

        let first_again = yard_app::window_options(first_app, cx);
        assert_eq!(
            first_again.icon.as_deref(),
            Some(&first_expected),
            "revisiting the first application keeps its own decoded icon"
        );
    });
}

#[gpui::test]
fn init_runs_the_extension_once_sets_menus_and_uses_the_applications_url_scheme(
    cx: &mut TestAppContext,
) {
    let _lock = ROUTING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    let app = north_star(None);
    let extensions: &[(&'static str, Init)] = &[("probe", probe_extension)];
    let open_urls = RefCell::new(OpenUrls::default());

    cx.update(|cx| {
        yard_app::init_with_backends(
            cx,
            app,
            &paths,
            extensions,
            test_menus,
            &open_urls,
            yard_app::Backends {
                tray_backend: Some(yard_shell::TrayBackend::memory()),
                autostart_backend: Some(yard_shell::AutostartBackend::memory()),
                ..Default::default()
            },
        );

        assert_eq!(
            cx.global::<Probe>().init_calls,
            1,
            "the test extension's init runs once"
        );

        assert_eq!(
            cx.cursor_hide_mode(),
            if cfg!(windows) {
                gpui::CursorHideMode::Never
            } else {
                gpui::CursorHideMode::default()
            }
        );
        let shown = cx.get_menus().expect("GPUI App stores the menus");
        let names: Vec<&str> = shown.iter().map(|menu| menu.name.as_ref()).collect();
        assert_eq!(names, ["North Star", "File"]);
        let items: Vec<Vec<(&'static str, &str, &'static str)>> = shown
            .iter()
            .map(|menu| menu.items.iter().map(describe_item).collect())
            .collect();
        assert_eq!(
            items,
            vec![
                vec![("action", "Quit North Star", "yard::Quit")],
                vec![("action", "New Window", "yard::NewWindow")],
            ]
        );

        // `northstar://` reaches the extension while the sample's `yard://` scheme is refused.
        yard_shell::open_urls(
            cx,
            vec![
                "yard://probe/wrong-scheme".to_owned(),
                "northstar://probe/hello?x=1".to_owned(),
            ],
        );
        assert_eq!(
            cx.global::<Probe>().urls,
            ["northstar://probe/hello?x=1"],
            "the shell takes the application's URL scheme `northstar`"
        );
    });
}

#[gpui::test]
fn platform_batches_split_files_from_urls_at_cold_and_warm_start(cx: &mut TestAppContext) {
    #[derive(Default)]
    struct Files(Vec<PathBuf>);
    impl Global for Files {}

    fn enabled(cx: &mut App, extension: &Extension) {
        probe_extension(cx, extension);
        extension.on_open_files(cx, &["labnote"], |paths, cx| {
            assert!(
                !cx.windows().is_empty(),
                "a window exists before document delivery"
            );
            cx.default_global::<Files>().0.extend_from_slice(paths);
        });
    }
    fn disabled(cx: &mut App, extension: &Extension) {
        extension.on_open_files(cx, &["labnote"], |_, _| panic!("disabled handler ran"));
        panic!("disabled extension initialized");
    }

    let _lock = ROUTING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    let settings = paths.settings_file();
    fs::create_dir_all(settings.parent().unwrap()).unwrap();
    fs::write(settings, r#"{"extensions":{"disabled":false}}"#).unwrap();
    let app = north_star(None);
    let pending = RefCell::new(OpenUrls::default());
    let (prefix, directory) = if cfg!(windows) {
        ("file:///C:/tmp", Path::new(r"C:\tmp"))
    } else {
        ("file:///tmp", Path::new("/tmp"))
    };

    yard_log_capture::capture_trace(|trace| {
        yard_app::deliver_urls(
            &pending,
            vec![
                format!("{prefix}/a%20note%20%231.labnote"),
                "northstar://probe/cold?x=1".into(),
            ],
        );
        cx.update(|cx| {
            cx.set_app_identity(app.product.identifier, app.product.name);
            yard_app::init_with_backends(
                cx,
                app,
                &paths,
                &[("disabled", disabled), ("probe", enabled)],
                test_menus,
                &pending,
                yard_app::Backends {
                    tray_backend: Some(yard_shell::TrayBackend::memory()),
                    autostart_backend: Some(yard_shell::AutostartBackend::memory()),
                    secret_store: Some(yard_shell::SecretStore::memory()),
                },
            );
            assert_eq!(cx.global::<Probe>().urls, ["northstar://probe/cold?x=1"]);
            assert!(cx.try_global::<Files>().is_none());
        });
        let window_task = cx.update(|cx| yard_app::open_window(cx, app, None, None));
        cx.run_until_parked();
        let _window = futures::FutureExt::now_or_never(window_task).expect("window open completed");
        cx.update(yard_shell::files_ready);
        cx.run_until_parked();
        yard_app::deliver_urls(
            &pending,
            vec![
                "northstar://probe/warm?x=2".into(),
                format!("{prefix}/a%20second.LABNOTE"),
            ],
        );
        cx.run_until_parked();
        cx.update(|cx| {
            assert_eq!(
                cx.global::<Probe>().urls,
                ["northstar://probe/cold?x=1", "northstar://probe/warm?x=2",]
            );
            assert_eq!(
                cx.global::<Files>().0,
                [
                    directory.join("a note #1.labnote"),
                    directory.join("a second.LABNOTE"),
                ]
            );
        });
        let lines = trace.lines();
        assert!(
            trace.groups().iter().any(|group| {
                group.name == "url-open"
                    && trace.lines_in(group).iter().any(|line| {
                        line.target.starts_with("yard_shell") && line.message.contains("handled")
                    })
            }),
            "{lines:#?}"
        );
        trace.assert_absent(
            &["wrong scheme"],
            "platform_batches_split_files_from_urls_at_cold_and_warm_start",
        );
    });
}

#[gpui::test]
fn restoring_two_windows_delivers_queued_files_once_after_the_first_opens(cx: &mut TestAppContext) {
    #[derive(Default)]
    struct Deliveries(Vec<(usize, Vec<PathBuf>)>);
    impl Global for Deliveries {}

    fn notes(cx: &mut App, extension: &Extension) {
        extension.on_open_files(cx, &["labnote"], |paths, cx| {
            let windows = cx.windows().len();
            cx.default_global::<Deliveries>()
                .0
                .push((windows, paths.to_vec()));
        });
    }

    let _lock = ROUTING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    let session = paths.session_file();
    fs::create_dir_all(session.parent().unwrap()).unwrap();
    let window = serde_json::json!({
        "display": null,
        "bounds": {"state": "windowed", "x": 0., "y": 0., "width": 800., "height": 600.},
        "layout": "yard.default",
        "layers": {"yard.default": []},
    });
    fs::write(
        session,
        serde_json::json!({"version": 1, "windows": [window.clone(), window]}).to_string(),
    )
    .unwrap();

    let app = north_star(None);
    let pending = RefCell::new(OpenUrls::default());
    let path = temp.path().join("queued.labnote");
    cx.update(|cx| {
        cx.set_app_identity(app.product.identifier, app.product.name);
        yard_app::init_with_backends(
            cx,
            app,
            &paths,
            &[("notes", notes)],
            test_menus,
            &pending,
            yard_app::Backends {
                tray_backend: Some(yard_shell::TrayBackend::memory()),
                autostart_backend: Some(yard_shell::AutostartBackend::memory()),
                secret_store: Some(yard_shell::SecretStore::memory()),
            },
        );
        yard_shell::open_files(cx, vec![path.clone()]);
        assert!(cx.try_global::<Deliveries>().is_none());
        yard_app::open_initial_windows(cx, app, &paths);
    });
    cx.run_until_parked();
    cx.update(|cx| {
        assert_eq!(cx.windows().len(), 2);
        assert_eq!(cx.global::<Deliveries>().0, [(1, vec![path])]);
    });
}
