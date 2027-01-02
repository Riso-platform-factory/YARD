#![cfg(all(feature = "dev", debug_assertions))]

#[allow(dead_code)]
#[path = "../../../crates/yard_ui/tests/support/a11y.rs"]
mod a11y;
use gpui::{AnyWindowHandle, Pixels, Role, TestAppContext, VisualTestContext, accesskit, px, size};
use serde_json::json;
use yard_test::{TestApp, capture_trace, press_key};

yard_test::install_before_main!();

const INSPECTOR_ACTION: &str = "yard_dev::ToggleInspector";

#[cfg(target_os = "macos")]
const INSPECTOR_KEY: &str = "cmd-alt-i";
#[cfg(not(target_os = "macos"))]
const INSPECTOR_KEY: &str = "ctrl-alt-i";

#[cfg(target_os = "macos")]
const PALETTE_KEY: &str = "cmd-shift-p";
#[cfg(not(target_os = "macos"))]
const PALETTE_KEY: &str = "ctrl-shift-p";

type A11yNodes = Vec<(accesskit::NodeId, accesskit::Node)>;

fn boot_dev(cx: &mut TestAppContext) -> TestApp {
    let mut builder = TestApp::builder()
        .application(yard::startup::application())
        .settings(json!({"language": {"locale": "en"}}));
    for (name, init) in yard::dev::extensions() {
        builder = builder.extension(name, init);
    }
    let app = builder.boot(cx);
    let handle: AnyWindowHandle = app.window().into();
    cx.simulate_window_resize(handle, size(px(1400.), px(900.)));
    let mut visual = app.visual(cx);
    visual.update(|window, _| window.activate_window());
    settle(&app, cx);
    app
}

fn boot_production(cx: &mut TestAppContext) -> TestApp {
    let mut builder = TestApp::builder()
        .application(yard::startup::application())
        .settings(json!({"language": {"locale": "en"}}));
    for &(name, init) in yard::startup::EXTENSIONS {
        builder = builder.extension(name, init);
    }
    let app = builder.boot(cx);
    let handle: AnyWindowHandle = app.window().into();
    cx.simulate_window_resize(handle, size(px(1400.), px(900.)));
    let mut visual = app.visual(cx);
    visual.update(|window, _| window.activate_window());
    settle(&app, cx);
    app
}

fn settle(app: &TestApp, cx: &mut TestAppContext) {
    // Two draw/park rounds let a deferred `window.toggle_inspector(cx)` run
    // and then lay out the frame with the updated window width.
    for _ in 0..2 {
        app.draw(cx);
    }
}

fn body_width(app: &TestApp, cx: &mut TestAppContext) -> Pixels {
    app.visual(cx)
        .debug_bounds("yard-body")
        .expect("yard-body must be drawn")
        .size
        .width
}

fn dispatch_toggle_inspector(app: &TestApp, cx: &mut TestAppContext) {
    let action = cx.update(|cx| {
        cx.build_action(INSPECTOR_ACTION, None)
            .unwrap_or_else(|error| panic!("{INSPECTOR_ACTION} must be registered: {error}"))
    });
    let mut visual: VisualTestContext = app.visual(cx);
    visual.update(|window, cx| window.dispatch_action(action, cx));
    settle(app, cx);
}

fn nodes(app: &TestApp, cx: &mut TestAppContext) -> A11yNodes {
    app.visual(cx).simulate_accessibility_activation();
    app.draw(cx);
    app.visual(cx)
        .update(|window, _| a11y::last_tree(window))
        .nodes
}

#[gpui::test]
fn the_action_opens_and_closes_the_inspector(cx: &mut TestAppContext) {
    let app = boot_dev(cx);
    let closed_width = body_width(&app, cx);

    dispatch_toggle_inspector(&app, cx);
    let open_width = body_width(&app, cx);
    assert!(
        open_width < closed_width,
        "opening the inspector must narrow yard-body (before={closed_width:?}, open={open_width:?})"
    );

    dispatch_toggle_inspector(&app, cx);
    let reclosed_width = body_width(&app, cx);
    assert_eq!(
        reclosed_width, closed_width,
        "closing the inspector must restore yard-body width"
    );
}

#[gpui::test]
fn the_shortcut_opens_and_closes_the_inspector(cx: &mut TestAppContext) {
    let app = boot_dev(cx);
    let closed_width = body_width(&app, cx);

    let mut visual = app.visual(cx);
    press_key(&mut visual, INSPECTOR_KEY);
    settle(&app, cx);
    let open_width = body_width(&app, cx);
    assert!(
        open_width < closed_width,
        "{INSPECTOR_KEY} must open the inspector and narrow yard-body (before={closed_width:?}, open={open_width:?})"
    );

    let mut visual = app.visual(cx);
    press_key(&mut visual, INSPECTOR_KEY);
    settle(&app, cx);
    let reclosed_width = body_width(&app, cx);
    assert_eq!(
        reclosed_width, closed_width,
        "{INSPECTOR_KEY} must close the inspector and restore yard-body width"
    );
}

#[gpui::test]
fn the_action_is_listed_in_the_dev_command_palette(cx: &mut TestAppContext) {
    let app = boot_dev(cx);
    let closed_width = body_width(&app, cx);

    let available: Vec<&'static str> = app.visual(cx).update(|window, cx| {
        window
            .available_actions(cx)
            .into_iter()
            .map(|action| action.name())
            .collect()
    });
    assert!(
        available.contains(&INSPECTOR_ACTION),
        "{INSPECTOR_ACTION} must be available in the dev command palette"
    );

    let mut visual = app.visual(cx);
    press_key(&mut visual, PALETTE_KEY);
    visual.simulate_input(INSPECTOR_ACTION);
    visual.run_until_parked();
    app.draw(cx);
    assert!(
        app.visual(cx).debug_bounds("PALETTE-ROW-0").is_some(),
        "command palette must list a row matching {INSPECTOR_ACTION}"
    );
    assert!(
        nodes(&app, cx)
            .iter()
            .any(|(_, node)| node.role() == Role::ListBoxOption
                && node.label().is_some_and(|label| !label.is_empty())),
        "command palette row for {INSPECTOR_ACTION} must have an accessible label"
    );

    let mut visual = app.visual(cx);
    press_key(&mut visual, "enter");
    settle(&app, cx);
    let open_width = body_width(&app, cx);
    assert!(
        open_width < closed_width,
        "running {INSPECTOR_ACTION} from the palette must open the inspector"
    );
}

#[gpui::test]
fn the_production_extensions_do_not_register_the_action(cx: &mut TestAppContext) {
    let app = boot_production(cx);
    let closed_width = body_width(&app, cx);

    assert!(
        cx.update(|cx| cx.build_action(INSPECTOR_ACTION, None))
            .is_err(),
        "production extensions must not register {INSPECTOR_ACTION}"
    );
    let available: Vec<&'static str> = app.visual(cx).update(|window, cx| {
        window
            .available_actions(cx)
            .into_iter()
            .map(|action| action.name())
            .collect()
    });
    assert!(
        !available.contains(&INSPECTOR_ACTION),
        "production extensions must not expose {INSPECTOR_ACTION}"
    );

    let mut visual = app.visual(cx);
    press_key(&mut visual, INSPECTOR_KEY);
    settle(&app, cx);
    assert_eq!(
        body_width(&app, cx),
        closed_width,
        "{INSPECTOR_KEY} must not open an inspector in production"
    );
}

#[gpui::test]
fn toggling_the_inspector_logs_one_debug_line(cx: &mut TestAppContext) {
    let app = boot_dev(cx);
    capture_trace(|trace| {
        dispatch_toggle_inspector(&app, cx);
        let toggled = trace
            .lines()
            .into_iter()
            .filter(|line| {
                line.level == tracing::Level::DEBUG && line.message == "inspector toggled"
            })
            .count();
        assert_eq!(
            toggled,
            1,
            "one debug line `inspector toggled` expected on open; lines: {:?}",
            trace.lines()
        );

        dispatch_toggle_inspector(&app, cx);
        let toggled = trace
            .lines()
            .into_iter()
            .filter(|line| {
                line.level == tracing::Level::DEBUG && line.message == "inspector toggled"
            })
            .count();
        assert_eq!(
            toggled,
            2,
            "one debug line `inspector toggled` expected per toggle; lines: {:?}",
            trace.lines()
        );
    });
}
