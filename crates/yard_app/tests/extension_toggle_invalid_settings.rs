use gpui::{Global, TestAppContext};
use std::{
    cell::RefCell,
    fs,
    time::{SystemTime, UNIX_EPOCH},
};
use yard_app::{Application, OpenUrls};
use yard_paths::Paths;
use yard_product::Product;

yard_log_capture::install_before_main!();

#[derive(Default)]
struct Started(Vec<&'static str>);

impl Global for Started {}

#[gpui::test]
fn invalid_extension_settings_warn_once_and_preserve_valid_entries(cx: &mut TestAppContext) {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let home = std::env::temp_dir().join(format!(
        "yard-toggle-invalid-{}-{unique}",
        std::process::id()
    ));
    let paths = Paths::under(&home);
    let settings = paths.settings_file();
    fs::create_dir_all(settings.parent().unwrap()).unwrap();

    for (input, started, warning) in [
        (
            r#"{"extensions":{"command_palette":false,"x":"no"}}"#,
            &["other"][..],
            r#"extension "x" in the extensions setting is not true or false"#,
        ),
        (
            r#"{"extensions":3}"#,
            &["command_palette", "other"][..],
            "section extensions cannot be read: the section is not a JSON object",
        ),
    ] {
        fs::write(&settings, input).unwrap();
        let warnings = yard_log_capture::capture_logs(|trace| {
            let app = cx.new_app();
            app.update(|cx| {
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
                    &[
                        ("command_palette", |cx, _| {
                            cx.default_global::<Started>().0.push("command_palette")
                        }),
                        ("other", |cx, _| {
                            cx.default_global::<Started>().0.push("other")
                        }),
                    ],
                    |_, _| Vec::new(),
                    &RefCell::new(OpenUrls::default()),
                    yard_app::Backends {
                        tray_backend: Some(yard_shell::TrayBackend::memory()),
                        autostart_backend: Some(yard_shell::AutostartBackend::memory()),
                        ..Default::default()
                    },
                );
                assert_eq!(cx.global::<Started>().0, started);
            });
            app.quit();
            trace
                .records()
                .into_iter()
                .filter(|record| {
                    record.level == log::Level::Warn
                        && matches!(
                            record.target.as_str(),
                            "yard_app::startup" | "yard_settings::sections"
                        )
                })
                .map(|record| record.message)
                .collect::<Vec<_>>()
        });
        assert_eq!(warnings, [warning]);
    }

    fs::remove_dir_all(home).unwrap();
}
