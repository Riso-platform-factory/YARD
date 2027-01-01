use gpui::TestAppContext;
use std::{
    cell::RefCell,
    fs,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_app::{Application, OpenUrls};
use yard_paths::Paths;
use yard_product::Product;

yard_log_capture::install_before_main!();

#[gpui::test]
fn reload_without_an_effective_extension_change_has_no_next_start_group(cx: &mut TestAppContext) {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let home = std::env::temp_dir().join(format!("yard-toggle-{}-{unique}", std::process::id()));
    let paths = Paths::under(&home);
    let file = paths.settings_file();
    fs::create_dir_all(file.parent().unwrap()).unwrap();

    let names = yard_log_capture::capture_trace(|trace| {
        cx.update(|cx| {
            yard_app::init_with_backends(
                cx,
                Application {
                    product: Product {
                        name: "Toggle Test",
                        version: "0.1.0",
                        identifier: "test.yard.toggle",
                    },
                    url_scheme: "toggletest",
                    update_url: "",
                    packaging: "",
                    window_icon: None,
                    bars: yard_app::Bars::default(),
                    window: Default::default(),
                },
                &paths,
                &[("known", |_, _| {})],
                |_, _| Vec::new(),
                &RefCell::new(OpenUrls::default()),
                yard_app::Backends {
                    tray_backend: Some(yard_shell::TrayBackend::memory()),
                    autostart_backend: Some(yard_shell::AutostartBackend::memory()),
                    ..Default::default()
                },
            );
        });
        cx.run_until_parked();
        fs::write(&file, r#"{"extensions":{"known":true,"misspelled":false}}"#).unwrap();
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        cx.quit();
        trace
            .groups()
            .into_iter()
            .filter(|group| {
                matches!(
                    group.name.as_str(),
                    "settings-reload" | "extensions-setting-changed"
                )
            })
            .map(|group| group.name)
            .collect::<Vec<_>>()
    });

    fs::remove_dir_all(home).unwrap();
    assert_eq!(names, ["settings-reload"]);
}
