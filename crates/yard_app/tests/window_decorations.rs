#[path = "../src/startup/decorations.rs"]
mod decorations;
#[path = "../../yard_shell/tests/support/window_state_platform.rs"]
mod platform;
#[allow(dead_code)]
#[path = "support/window_sizes.rs"]
mod support;

use gpui::{
    AnyWindowHandle, App, AppContext, Decorations, EmptyView, TestAppContext, Tiling,
    VisualTestContext, WindowDecorations, WindowOptions, px, size,
};
use platform::{PlatformConfig, run_with_window_platform};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use support::{Fixture, application};
use yard_settings::{Settings, WriteOutcome};

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct OtherSettings {
    flag: bool,
}

impl Settings for OtherSettings {
    const KEY: &'static str = "other";
}

struct SettingsFile {
    dir: PathBuf,
    path: PathBuf,
}

impl SettingsFile {
    fn new(contents: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "yard-window-decorations-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        fs::write(&path, contents).unwrap();
        Self { dir, path }
    }
}

impl Drop for SettingsFile {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn setup_settings(cx: &mut App, contents: &str) -> SettingsFile {
    let file = SettingsFile::new(contents);
    yard_settings::init(cx);
    yard_settings::load(cx, file.path.clone());
    decorations::register(cx);
    file
}

fn allowed_values(schema: &Value) -> Vec<String> {
    if let Some(items) = schema["enum"].as_array() {
        return items
            .iter()
            .filter_map(|item| item.as_str().map(str::to_owned))
            .collect();
    }
    if let Some(branches) = schema["oneOf"].as_array() {
        let mut out = Vec::new();
        for branch in branches {
            if let Some(value) = branch["const"].as_str() {
                out.push(value.to_owned());
            } else if let Some(items) = branch["enum"].as_array() {
                out.extend(items.iter().filter_map(|v| v.as_str().map(str::to_owned)));
            }
        }
        return out;
    }
    Vec::new()
}

fn assert_window_section_described(cx: &App) {
    let sections = yard_settings::described_sections(cx);
    let section = sections
        .iter()
        .find(|section| section.key == "window")
        .expect("window settings section is registered and described");
    assert_eq!(section.defaults["decorations"], json!("client"));
    assert_eq!(section.schema["x-yard-page"], json!("appearance"));
    let groups = section.schema["x-yard-groups"]
        .as_array()
        .expect("window section declares x-yard-groups");
    assert!(
        groups.iter().any(|group| {
            group["key"] == json!("window")
                && group["fields"]
                    .as_array()
                    .is_some_and(|fields| fields.iter().any(|f| f == "decorations"))
        }),
        "window section puts decorations in the window group: {groups:?}"
    );
    assert_eq!(
        allowed_values(&section.schema["properties"]["decorations"]),
        vec!["client".to_owned(), "server".to_owned()]
    );
}

#[gpui::test]
fn default_is_client_and_describes_the_window_section(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let _file = setup_settings(cx, "{}");
        assert_window_section_described(cx);
        assert_eq!(
            decorations::window_decorations(cx),
            WindowDecorations::Client
        );
    });
}

#[gpui::test]
fn server_value_is_read_from_settings(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let _file = setup_settings(cx, r#"{"window":{"decorations":"server"}}"#);
        assert_window_section_described(cx);
        assert_eq!(
            decorations::window_decorations(cx),
            WindowDecorations::Server
        );
    });
}

#[gpui::test]
fn invalid_decorations_value_is_flagged_and_leaves_default_client(cx: &mut TestAppContext) {
    for input in [
        r#"{"window":{"decorations":"bogus"}}"#,
        r#"{"window":{"decorations":42}}"#,
    ] {
        let app = cx.new_app();
        app.update(|cx| {
            let _file = setup_settings(cx, input);
            assert_window_section_described(cx);
            assert_eq!(
                yard_settings::invalid_fields(cx, "window"),
                vec!["decorations".to_owned()],
                "input: {input}"
            );
            assert_eq!(
                decorations::window_decorations(cx),
                WindowDecorations::Client,
                "input: {input}"
            );
        });
    }

    let app = cx.new_app();
    app.update(|cx| {
        let _file = setup_settings(cx, r#"{"window":3}"#);
        assert_window_section_described(cx);
        assert_eq!(
            decorations::window_decorations(cx),
            WindowDecorations::Client
        );
    });
}

#[test]
fn changing_the_setting_requests_decorations_once_per_open_window() {
    run_with_window_platform(
        PlatformConfig::x11_with_client_decorations(),
        |cx, control| {
            let file = setup_settings(cx, "{}");
            yard_settings::register::<OtherSettings>(cx);
            assert_window_section_described(cx);

            let open_with_current = |cx: &mut App| {
                let options = WindowOptions {
                    window_decorations: Some(decorations::window_decorations(cx)),
                    ..Default::default()
                };
                cx.open_window(options, |_, cx| cx.new(|_| EmptyView))
            };

            let pending_first = open_with_current(cx);
            cx.spawn(async move |cx| {
                let _keep_file = file;
                let first: AnyWindowHandle = pending_first.await.expect("open first window").into();
                assert_eq!(
                    control.decoration_requests(),
                    vec![(first, WindowDecorations::Client)]
                );
                control.clear_decoration_requests();

                // One open window: changing client -> server asks it once.
                let write = cx.update(|cx| {
                    yard_settings::write_value(cx, "window", "decorations", json!("server"))
                });
                assert_eq!(write.await, WriteOutcome::Written);
                assert_eq!(
                    control.decoration_requests(),
                    vec![(first, WindowDecorations::Server)]
                );
                control.clear_decoration_requests();

                // Writing the same value asks nothing.
                let write = cx.update(|cx| {
                    yard_settings::write_value(cx, "window", "decorations", json!("server"))
                });
                assert_eq!(write.await, WriteOutcome::Unchanged);
                assert!(control.decoration_requests().is_empty());

                // Changing another section asks nothing.
                let write =
                    cx.update(|cx| yard_settings::write::<OtherSettings>(cx, "flag", json!(true)));
                assert_eq!(write.await, WriteOutcome::Written);
                assert!(control.decoration_requests().is_empty());

                // A window opened after the change gets the new value from its options.
                let pending_second = cx.update(|cx| {
                    assert_eq!(
                        decorations::window_decorations(cx),
                        WindowDecorations::Server
                    );
                    let options = WindowOptions {
                        window_decorations: Some(decorations::window_decorations(cx)),
                        ..Default::default()
                    };
                    cx.open_window(options, |_, cx| cx.new(|_| EmptyView))
                });
                let second: AnyWindowHandle =
                    pending_second.await.expect("open second window").into();
                assert_eq!(
                    control.decoration_requests(),
                    vec![(second, WindowDecorations::Server)]
                );
                control.clear_decoration_requests();

                // Two open windows: changing server -> client asks each window once.
                let write = cx.update(|cx| {
                    yard_settings::write_value(cx, "window", "decorations", json!("client"))
                });
                assert_eq!(write.await, WriteOutcome::Written);
                let requests = control.decoration_requests();
                assert_eq!(
                    requests.len(),
                    2,
                    "expected one request per open window: {requests:?}"
                );
                assert_eq!(
                    requests
                        .iter()
                        .filter(|&&(handle, value)| {
                            handle == first && value == WindowDecorations::Client
                        })
                        .count(),
                    1
                );
                assert_eq!(
                    requests
                        .iter()
                        .filter(|&&(handle, value)| {
                            handle == second && value == WindowDecorations::Client
                        })
                        .count(),
                    1
                );

                control.finish();
            })
            .detach();
        },
    );
}

fn open_shell_window(cx: &mut TestAppContext, contents: &str) -> (SettingsFile, VisualTestContext) {
    let file = cx.update(|cx| {
        let file = setup_settings(cx, contents);
        yard_ui::init(cx);
        file
    });
    let pending = cx.update(|cx| {
        let options = WindowOptions {
            window_decorations: Some(decorations::window_decorations(cx)),
            ..Default::default()
        };
        cx.open_window(options, yard_shell::new_shell)
    });
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(pending.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let window = slot.borrow_mut().take().unwrap().unwrap();
    cx.simulate_window_resize(window.into(), size(px(900.), px(600.)));
    let visual = VisualTestContext::from_window(window.into(), cx);
    (file, visual)
}

#[gpui::test]
fn frame_follows_reported_state_when_setting_and_platform_disagree(cx: &mut TestAppContext) {
    // Setting asks for server, but GPUI reports client: the frame must be drawn.
    {
        let mut app = cx.new_app();
        let (_file, mut visual) =
            open_shell_window(&mut app, r#"{"window":{"decorations":"server"}}"#);
        visual.read(|cx| {
            assert_window_section_described(cx);
            assert_eq!(
                decorations::window_decorations(cx),
                WindowDecorations::Server
            );
        });
        let handle = visual.update(|window, _| window.window_handle());
        visual.simulate_window_decorations_change(
            handle,
            Decorations::Client {
                tiling: Tiling::default(),
            },
        );
        visual.update(|window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        });
        let inset = visual.update(|window, _| window.client_inset());
        assert_eq!(inset, Some(px(10.)));
        let title_bar = visual
            .debug_bounds("yard-title-bar")
            .expect("title bar is drawn");
        assert!(
            title_bar.origin.x >= px(10.) && title_bar.origin.y >= px(10.),
            "client frame reserves space around the title bar: {title_bar:?}"
        );
    }

    // Setting asks for client, but GPUI reports server: no frame must be drawn.
    {
        let mut app = cx.new_app();
        let (_file, mut visual) =
            open_shell_window(&mut app, r#"{"window":{"decorations":"client"}}"#);
        visual.read(|cx| {
            assert_window_section_described(cx);
            assert_eq!(
                decorations::window_decorations(cx),
                WindowDecorations::Client
            );
        });
        let handle = visual.update(|window, _| window.window_handle());
        visual.simulate_window_decorations_change(handle, Decorations::Server);
        visual.update(|window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        });
        let inset = visual.update(|window, _| window.client_inset());
        assert_eq!(inset, Some(px(0.)));
        let title_bar = visual
            .debug_bounds("yard-title-bar")
            .expect("title bar is drawn");
        assert_eq!(
            title_bar.origin.x,
            px(0.),
            "server frame reserves no left inset: {title_bar:?}"
        );
        assert_eq!(
            title_bar.origin.y,
            px(0.),
            "server frame reserves no top inset: {title_bar:?}"
        );
    }
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
#[gpui::test]
fn startup_registers_window_section_and_window_options_follow_it(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    let app = application();
    fs::create_dir_all(fixture.paths.settings_file().parent().unwrap()).unwrap();
    fs::write(
        fixture.paths.settings_file(),
        r#"{"window":{"decorations":"server"}}"#,
    )
    .unwrap();
    cx.update(|cx| {
        fixture.init(cx, app);
        assert_window_section_described(cx);
        assert_eq!(
            yard_app::window_options(app, cx).window_decorations,
            Some(WindowDecorations::Server)
        );
    });

    let default_fixture = Fixture::new();
    let default_app = cx.new_app();
    default_app.update(|cx| {
        default_fixture.init(cx, app);
        assert_window_section_described(cx);
        assert_eq!(
            yard_app::window_options(app, cx).window_decorations,
            Some(WindowDecorations::Client)
        );
    });
}

#[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
#[gpui::test]
fn startup_does_not_register_window_section_outside_linux_and_freebsd(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    let app = application();
    cx.update(|cx| {
        fixture.init(cx, app);
        let has_window = yard_settings::described_sections(cx)
            .iter()
            .any(|section| section.key == "window");
        assert!(
            !has_window,
            "window settings section must not be registered outside Linux and FreeBSD"
        );
    });
}
