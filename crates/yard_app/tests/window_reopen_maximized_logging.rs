//! Logging test: reopening a saved maximized window runs inside the
//! `window-open` lifecycle group and logs no `ERROR`.

#[path = "../../yard_shell/tests/support/window_state_platform.rs"]
mod platform;
#[allow(dead_code)]
#[path = "support/window_sizes.rs"]
mod support;

use platform::{PlatformConfig, run_with_window_platform};
use serde_json::json;
use support::{Fixture, application, save_window};
use yard_shell::{
    DockTaskbarBackend, GlobalShortcutBackend, set_dock_taskbar_backend,
    set_global_shortcuts_backend,
};
use yard_ui::{SpellcheckBackend, set_spellcheck_backend};

fn assert_no_yard_errors(trace: &yard_log_capture::Trace) {
    let error_lines: Vec<_> = trace
        .lines()
        .into_iter()
        .filter(|line| line.target.starts_with("yard") && line.level == tracing::Level::ERROR)
        .collect();
    assert!(
        error_lines.is_empty(),
        "unexpected lifecycle ERROR lines: {error_lines:?}"
    );
    let diagnostic_errors: Vec<_> = trace
        .records()
        .into_iter()
        .filter(|record| record.target.starts_with("yard") && record.level == log::Level::Error)
        .collect();
    assert!(
        diagnostic_errors.is_empty(),
        "unexpected diagnostic ERROR logs: {diagnostic_errors:?}"
    );
}

#[test]
fn reopen_maximized_runs_in_window_open_group_without_errors() {
    yard_log_capture::capture_logs(|trace| {
        run_with_window_platform(
            PlatformConfig {
                honor_maximized_on_open: false,
                ..Default::default()
            },
            |cx, control| {
                set_dock_taskbar_backend(cx, DockTaskbarBackend::memory());
                set_global_shortcuts_backend(cx, GlobalShortcutBackend::memory());
                set_spellcheck_backend(cx, SpellcheckBackend::memory());
                let fixture = Fixture::new();
                fixture.init(cx, application());
                save_window(
                    &fixture.paths.window_file(),
                    &control.display_uuid(),
                    json!({
                        "state": "maximized",
                        "x": 87.,
                        "y": 64.,
                        "width": 846.,
                        "height": 553.,
                    }),
                );
                let paths = fixture.paths.clone();
                yard_app::open_initial_windows_with_completion(
                    cx,
                    application(),
                    &paths,
                    move |cx| {
                        let _keep_fixture = fixture;
                        yard_shell::prepare_to_quit(cx, |cx| cx.quit());
                    },
                );
            },
        );

        let groups = trace.groups();
        let window_open_groups = groups
            .iter()
            .filter(|group| group.name == "window-open")
            .count();
        assert!(
            window_open_groups >= 1,
            "expected at least one window-open lifecycle group, got: {groups:?}"
        );
        assert_no_yard_errors(trace);
    });
}

#[test]
fn reopen_maximized_windows_style_logs_zoom_request_debug_in_open_group() {
    yard_log_capture::capture_logs(|trace| {
        run_with_window_platform(
            PlatformConfig {
                maximized_hidden_windowed_when_shown: true,
                ..Default::default()
            },
            |cx, control| {
                set_dock_taskbar_backend(cx, DockTaskbarBackend::memory());
                set_global_shortcuts_backend(cx, GlobalShortcutBackend::memory());
                set_spellcheck_backend(cx, SpellcheckBackend::memory());
                let fixture = Fixture::new();
                fixture.init(cx, application());
                save_window(
                    &fixture.paths.window_file(),
                    &control.display_uuid(),
                    json!({
                        "state": "maximized",
                        "x": 87.,
                        "y": 64.,
                        "width": 846.,
                        "height": 553.,
                    }),
                );
                let paths = fixture.paths.clone();
                let control_done = control.clone();
                yard_app::open_initial_windows_with_completion(
                    cx,
                    application(),
                    &paths,
                    move |cx| {
                        let handle = cx.windows()[0];
                        cx.spawn(async move |cx| {
                            control_done.show_window(handle);
                            control_done.activate_window(handle);
                            cx.update(|cx| {
                                let _keep_fixture = fixture;
                                yard_shell::prepare_to_quit(cx, |cx| cx.quit());
                            });
                        })
                        .detach();
                    },
                );
            },
        );

        let lines = trace.lines();
        let zoom_debug_events: Vec<_> = lines
            .iter()
            .filter(|line| {
                line.target.starts_with("yard")
                    && line.level == tracing::Level::DEBUG
                    && line
                        .message
                        .contains("requesting maximization after window activation")
            })
            .collect();
        assert_eq!(
            zoom_debug_events.len(),
            1,
            "expected one DEBUG 'requesting maximization after window activation' event, got: {lines:?}"
        );
        assert!(
            zoom_debug_events[0].group.is_some(),
            "expected DEBUG zoom request inside an open lifecycle group, got: {:?}",
            zoom_debug_events[0]
        );
        assert_no_yard_errors(trace);
    });
}
