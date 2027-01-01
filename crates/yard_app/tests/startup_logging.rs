//! `yard_app::init_with_backends` opens `app-init`, `extensions-load{count=1}`, and
//! `extension-init{extension=…}` at `INFO`, and logs no `ERROR`.

use gpui::{App, Menu, MenuItem, TestAppContext};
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
use yard_shell::{Extension, Quit};

yard_log_capture::install_before_main!();

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-app-startup-logging-{}-{}-{nanos:x}",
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

fn probe_extension(_: &mut App, _: &Extension) {
    tracing::debug!(target: "startup_logging_probe", "probe extension initialized");
}

fn test_menus(product: &Product, _: &gpui::App) -> Vec<Menu> {
    vec![Menu::new(product.name).items(vec![MenuItem::action(
        format!("Quit {}", product.name),
        Quit,
    )])]
}

#[gpui::test]
fn init_opens_startup_groups_at_info_and_logs_no_error(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let paths = Paths::under(temp.path());
    let app = Application {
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
    };
    let extensions: &[(&'static str, Init)] = &[("probe", probe_extension)];
    let open_urls = RefCell::new(OpenUrls::default());

    yard_log_capture::capture_logs(|trace| {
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
        });

        let groups = trace.groups();
        let lines = trace.lines();

        let trace_errors: Vec<_> = lines
            .iter()
            .filter(|line| line.level == tracing::Level::ERROR)
            .collect();
        assert!(
            trace_errors.is_empty(),
            "init logged tracing ERRORs: {trace_errors:#?}"
        );

        let diagnostic_errors: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|record| record.target.starts_with("yard") && record.level == log::Level::Error)
            .collect();
        assert!(
            diagnostic_errors.is_empty(),
            "init logged diagnostic ERRORs: {diagnostic_errors:#?}"
        );

        let find_startup_group = |expected_name: &str| {
            let mut matches = groups.iter().enumerate().filter(|(_, group)| {
                group.name == expected_name && group.target.starts_with("yard_app")
            });
            let (index, found) = matches
                .next()
                .unwrap_or_else(|| panic!("missing `{expected_name}` group in trace: {groups:#?}"));
            assert!(
                matches.next().is_none(),
                "expected exactly one `{expected_name}` group in trace: {groups:#?}"
            );
            (index, found)
        };

        let (app_init_index, app_init) = find_startup_group("app-init");
        assert_eq!(app_init.level, tracing::Level::INFO);
        assert!(app_init.entered, "`app-init` was entered for the work");
        assert!(app_init.parent.is_none(), "`app-init` is a top-level group");
        assert!(
            app_init.fields.is_empty(),
            "`app-init` has no fields: {:?}",
            app_init.fields
        );
        assert!(
            groups.iter().any(|group| group.parent == Some(app_init.id)),
            "`app-init` surrounded initialization work: {groups:#?}"
        );

        let (extensions_load_index, extensions_load) = find_startup_group("extensions-load");
        assert_eq!(extensions_load.level, tracing::Level::INFO);
        assert!(
            extensions_load.entered,
            "`extensions-load` was entered for the work"
        );
        assert!(
            extensions_load.parent.is_none(),
            "`extensions-load` is a top-level group"
        );
        assert_eq!(
            extensions_load
                .fields
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect::<Vec<_>>(),
            [("count", "1"), ("off", "0")],
            "`extensions-load` records count=1 and off=0"
        );
        assert!(
            extensions_load_index > app_init_index,
            "`extensions-load` opens after `app-init`"
        );

        let (extension_init_index, extension_init) = find_startup_group("extension-init");
        assert_eq!(extension_init.level, tracing::Level::INFO);
        assert!(
            extension_init.entered,
            "`extension-init` was entered for the work"
        );
        assert_eq!(
            extension_init.parent,
            Some(extensions_load.id),
            "`extension-init` is nested inside `extensions-load`"
        );
        assert_eq!(
            extension_init
                .fields
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect::<Vec<_>>(),
            [("extension", "probe")],
            "`extension-init` records extension=probe"
        );
        assert!(
            extension_init_index > extensions_load_index,
            "`extension-init` opens inside `extensions-load`"
        );
        assert!(
            lines.iter().any(|line| {
                line.group == Some(extension_init.id)
                    && line.target == "startup_logging_probe"
                    && line.message == "probe extension initialized"
            }),
            "`extension-init` surrounded the probe extension's init: {lines:#?}"
        );
    });
}
