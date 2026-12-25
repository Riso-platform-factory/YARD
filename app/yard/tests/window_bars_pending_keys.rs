mod window_bars_support;

use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, FocusHandle, InteractiveElement, IntoElement,
    Keystroke, Pixels, Render, Role, StatefulInteractiveElement, Styled, TestAppContext,
    VisualTestContext, div,
};
use std::{sync::Arc, time::Duration};
use window_bars_support::{
    BODY, Probe, STATUS, TextRecorder, absent, bounds, click, draw, large_app, resize, root,
    text_item,
};
use yard_app::{Bar, Bars, Side};
use yard_shell::Extension;
use yard_test::{TestApp, press_key};

#[cfg(target_os = "macos")]
const CHORD_PREFIX: &str = "cmd-k";
#[cfg(not(target_os = "macos"))]
const CHORD_PREFIX: &str = "ctrl-k";

#[cfg(target_os = "macos")]
const CHORD_SECOND: &str = "cmd-left";
#[cfg(not(target_os = "macos"))]
const CHORD_SECOND: &str = "ctrl-left";

const STATUS_RIGHT_GROUP: &str = "yard-status-right";
const STATUS_LEFT_ID: &str = "status-left";
const STATUS_CENTER_ID: &str = "status-center";
const STATUS_RIGHT_ID: &str = "status-right";
const STATUS_RIGHT_ITEM: &str = "yard-item-status-right";
const STATUS_LEFT_ITEM: &str = "yard-item-status-left";
const STATUS_LEFT_TEXT: &str = "Status Left";
const STATUS_CENTER_TEXT: &str = "Status Center";
const STATUS_RIGHT_TEXT: &str = "Status Right";

struct TestPane {
    selector: String,
    focus: FocusHandle,
}

impl Render for TestPane {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let selector = self.selector.clone();
        div()
            .id(self.selector.clone())
            .role(Role::Button)
            .aria_label(self.selector.clone())
            .size_full()
            .track_focus(&self.focus)
            .debug_selector(move || selector.clone())
    }
}

fn status_bars_fixture(cx: &mut App, ext: &Extension) {
    root(cx, ext);
    text_item(
        cx,
        ext,
        STATUS_LEFT_ID,
        Bar::Status(Side::Left),
        STATUS_LEFT_TEXT,
    );
    text_item(
        cx,
        ext,
        STATUS_CENTER_ID,
        Bar::Status(Side::Center),
        STATUS_CENTER_TEXT,
    );
    text_item(
        cx,
        ext,
        STATUS_RIGHT_ID,
        Bar::Status(Side::Right),
        STATUS_RIGHT_TEXT,
    );
}

fn split_status_bars_fixture(cx: &mut App, ext: &Extension) {
    cx.set_global(Probe(ext.clone()));
    ext.register(cx, "probe.pane", &[], |node, _, _, cx| {
        let selector = node.to_string();
        let focus = yard_shell::focus_handle(cx, &selector)
            .expect("shell node focus handle")
            .tab_index(0)
            .tab_stop(true);
        cx.new(|_| TestPane { selector, focus }).into()
    });
    ext.place_root(cx, "root", "yard.row");
    ext.place(cx, "pane-left", "probe.pane", "root", "children");
    ext.place(cx, "pane-right", "probe.pane", "root", "children");
    text_item(
        cx,
        ext,
        STATUS_LEFT_ID,
        Bar::Status(Side::Left),
        STATUS_LEFT_TEXT,
    );
    text_item(
        cx,
        ext,
        STATUS_CENTER_ID,
        Bar::Status(Side::Center),
        STATUS_CENTER_TEXT,
    );
    text_item(
        cx,
        ext,
        STATUS_RIGHT_ID,
        Bar::Status(Side::Right),
        STATUS_RIGHT_TEXT,
    );
}

type StatusRig = (TestAppContext, TestApp, Arc<TextRecorder>);

fn build_with_text(init: yard_app::Init) -> StatusRig {
    let text = Arc::new(TextRecorder::default());
    let mut cx =
        TestAppContext::build_with_text_system(gpui::TestDispatcher::new(0), None, text.clone());
    let app = large_app(&mut cx, Bars::default(), init);
    (cx, app, text)
}

fn displayed(visual: &mut VisualTestContext, key: &str) -> String {
    let os = visual.read(|cx| cx.platform_info().os);
    Keystroke::parse_with_os(key, os)
        .expect("valid keystroke")
        .display(os)
        .to_string()
}

fn focus_node(visual: &mut VisualTestContext, node: &str) {
    visual.update(|window, cx| {
        yard_shell::node_focus_handle(cx, node)
            .unwrap_or_else(|| panic!("missing focus handle for {node}"))
            .focus(window, cx);
    });
}

fn pending_keys(visual: &mut VisualTestContext) -> Option<Vec<Keystroke>> {
    visual.update(|window, _| window.pending_input_keystrokes().map(<[Keystroke]>::to_vec))
}

fn settle(window: AnyWindowHandle, cx: &mut TestAppContext) {
    cx.run_until_parked();
    window
        .update(cx, |_, window, cx| {
            window.draw(cx).clear(cx);
        })
        .unwrap();
    cx.run_until_parked();
}

fn capture_redraw(
    window: AnyWindowHandle,
    cx: &mut TestAppContext,
    text: &TextRecorder,
) -> Vec<String> {
    cx.update(|cx| cx.text_system().add_fonts(Vec::new()).unwrap());
    text.lines.lock().unwrap().clear();
    settle(window, cx);
    text.lines.lock().unwrap().clone()
}

fn capture_full_draw(
    window: AnyWindowHandle,
    cx: &mut TestAppContext,
    text: &TextRecorder,
) -> Vec<String> {
    cx.update(|cx| cx.text_system().add_fonts(Vec::new()).unwrap());
    text.lines.lock().unwrap().clear();
    draw(window, cx);
    text.lines.lock().unwrap().clone()
}

type RightGroupMetrics = (Bounds<Pixels>, Bounds<Pixels>, Pixels);

fn right_group_metrics(visual: &mut VisualTestContext) -> RightGroupMetrics {
    let group = bounds(visual, STATUS_RIGHT_GROUP);
    let item = bounds(visual, STATUS_RIGHT_ITEM);
    let leading = item.left() - group.left();
    (group, item, leading)
}

fn assert_key_first_in_right_group(
    lines: &[String],
    expected: &str,
    before: RightGroupMetrics,
    after: RightGroupMetrics,
) {
    let key_pos = lines
        .iter()
        .position(|line| line == expected)
        .unwrap_or_else(|| panic!("expected pending key label {expected:?} in {lines:?}"));
    let left_pos = lines
        .iter()
        .position(|line| line == STATUS_LEFT_TEXT)
        .unwrap_or_else(|| panic!("missing {STATUS_LEFT_TEXT} in {lines:?}"));
    let right_pos = lines
        .iter()
        .position(|line| line == STATUS_RIGHT_TEXT)
        .unwrap_or_else(|| panic!("missing {STATUS_RIGHT_TEXT} in {lines:?}"));
    assert!(
        left_pos < key_pos && key_pos < right_pos,
        "expected {expected:?} between {STATUS_LEFT_TEXT:?} and {STATUS_RIGHT_TEXT:?} in {lines:?}"
    );
    assert!(
        after.0.size.width > before.0.size.width,
        "expected {STATUS_RIGHT_GROUP} to widen for {expected:?}: before={:?}, after={:?}",
        before.0,
        after.0
    );
    assert!(
        after.2 > before.2,
        "expected {expected:?} before {STATUS_RIGHT_ITEM}: before leading={:?}, after leading={:?}",
        before.2,
        after.2
    );
    assert_eq!(
        after.1.right(),
        before.1.right(),
        "expected {STATUS_RIGHT_ITEM} to stay anchored at the right edge"
    );
}

#[test]
fn a_waiting_shortcut_shows_its_keys_in_the_status_bar() {
    let (mut cx, app, text) = build_with_text(status_bars_fixture);
    let window = AnyWindowHandle::from(app.window());
    let mut visual = app.visual(&cx);
    let expected = displayed(&mut visual, CHORD_PREFIX);

    let initial_lines = capture_full_draw(window, &mut cx, &text);
    for label in [STATUS_LEFT_TEXT, STATUS_CENTER_TEXT, STATUS_RIGHT_TEXT] {
        assert!(
            initial_lines.iter().any(|line| line == label),
            "missing status item {label:?} in {initial_lines:?}"
        );
    }
    assert!(
        !initial_lines.iter().any(|line| line == &expected),
        "unexpected pending key label {expected:?} before pressing prefix: {initial_lines:?}"
    );
    assert!(pending_keys(&mut visual).is_none());
    let before = right_group_metrics(&mut visual);

    focus_node(&mut visual, "document");
    settle(window, &mut cx);
    press_key(&mut visual, CHORD_PREFIX);
    let lines = capture_redraw(window, &mut cx, &text);

    assert!(
        pending_keys(&mut visual).is_some(),
        "prefix should stay pending"
    );
    let after = right_group_metrics(&mut visual);
    assert_key_first_in_right_group(&lines, &expected, before, after);
}

#[test]
fn completing_the_shortcut_removes_the_keys() {
    let (mut cx, app, text) = build_with_text(split_status_bars_fixture);
    let window = AnyWindowHandle::from(app.window());
    let mut visual = app.visual(&cx);
    let expected = displayed(&mut visual, CHORD_PREFIX);

    let before = right_group_metrics(&mut visual);
    focus_node(&mut visual, "pane-right");
    settle(window, &mut cx);
    assert_eq!(
        visual
            .update(|window, cx| yard_shell::focused_node(window, cx))
            .map(|node| node.to_string())
            .as_deref(),
        Some("pane-right")
    );

    press_key(&mut visual, CHORD_PREFIX);
    let waiting_lines = capture_redraw(window, &mut cx, &text);
    assert!(pending_keys(&mut visual).is_some());
    assert_key_first_in_right_group(
        &waiting_lines,
        &expected,
        before,
        right_group_metrics(&mut visual),
    );

    press_key(&mut visual, CHORD_SECOND);
    let after_lines = capture_redraw(window, &mut cx, &text);
    assert!(pending_keys(&mut visual).is_none());
    assert_eq!(
        visual
            .update(|window, cx| yard_shell::focused_node(window, cx))
            .map(|node| node.to_string())
            .as_deref(),
        Some("pane-left"),
        "expected {CHORD_PREFIX} {CHORD_SECOND} to move focus to pane-left"
    );
    assert!(
        !after_lines.iter().any(|line| line == &expected),
        "expected pending key label {expected:?} to be removed: {after_lines:?}"
    );
    assert_eq!(right_group_metrics(&mut visual), before);
}

#[test]
fn another_key_or_a_focus_change_removes_the_keys() {
    let (mut cx, app, text) = build_with_text(status_bars_fixture);
    let window = AnyWindowHandle::from(app.window());
    let mut visual = app.visual(&cx);
    let expected = displayed(&mut visual, CHORD_PREFIX);
    let before = right_group_metrics(&mut visual);

    // Cancel with another key.
    focus_node(&mut visual, "document");
    settle(window, &mut cx);
    press_key(&mut visual, CHORD_PREFIX);
    let waiting_lines = capture_redraw(window, &mut cx, &text);
    assert!(pending_keys(&mut visual).is_some());
    assert_key_first_in_right_group(
        &waiting_lines,
        &expected,
        before,
        right_group_metrics(&mut visual),
    );

    press_key(&mut visual, "x");
    let after_key_lines = capture_redraw(window, &mut cx, &text);
    assert!(pending_keys(&mut visual).is_none());
    assert!(
        !after_key_lines.iter().any(|line| line == &expected),
        "expected pending key label {expected:?} to disappear after another key: {after_key_lines:?}"
    );
    assert_eq!(right_group_metrics(&mut visual), before);

    // Cancel by moving focus to another control.
    press_key(&mut visual, CHORD_PREFIX);
    let waiting_again = capture_redraw(window, &mut cx, &text);
    assert!(pending_keys(&mut visual).is_some());
    assert_key_first_in_right_group(
        &waiting_again,
        &expected,
        before,
        right_group_metrics(&mut visual),
    );

    click(&mut visual, STATUS_LEFT_ITEM);
    let after_focus_lines = capture_redraw(window, &mut cx, &text);
    assert!(pending_keys(&mut visual).is_none());
    assert!(
        !after_focus_lines.iter().any(|line| line == &expected),
        "expected pending key label {expected:?} to disappear after focus change: {after_focus_lines:?}"
    );
    assert_eq!(right_group_metrics(&mut visual), before);
}

#[test]
fn a_hidden_status_bar_stays_hidden_while_a_shortcut_waits() {
    let (mut cx, app, text) = build_with_text(root);
    let window = AnyWindowHandle::from(app.window());
    let mut visual = app.visual(&cx);
    let expected = displayed(&mut visual, CHORD_PREFIX);

    absent(&mut visual, &[STATUS]);
    let body_bottom_before = bounds(&mut visual, BODY).bottom();

    focus_node(&mut visual, "document");
    settle(window, &mut cx);
    press_key(&mut visual, CHORD_PREFIX);
    let lines = capture_full_draw(window, &mut cx, &text);

    assert!(
        pending_keys(&mut visual).is_some(),
        "prefix should stay pending"
    );
    absent(&mut visual, &[STATUS]);
    assert_eq!(bounds(&mut visual, BODY).bottom(), body_bottom_before);
    assert!(
        !lines.iter().any(|line| line == &expected),
        "hidden status bar must not draw {expected:?}: {lines:?}"
    );
}

#[test]
fn the_keys_show_only_in_the_window_that_waits() {
    let (mut cx, app, text) = build_with_text(status_bars_fixture);
    let first = AnyWindowHandle::from(app.window());
    let mut one = app.visual(&cx);
    let expected = displayed(&mut one, CHORD_PREFIX);

    one.update(|window, cx| {
        let action = cx.build_action("yard::NewWindow", None).unwrap();
        window.dispatch_action(action, cx);
    });
    cx.run_until_parked();
    let second = cx
        .windows()
        .into_iter()
        .find(|window| *window != first)
        .expect("second window");
    resize(second, &mut cx, 1200., 900.);
    let mut two = VisualTestContext::from_window(second, &cx);

    let before_one = right_group_metrics(&mut one);
    let before_two = right_group_metrics(&mut two);

    focus_node(&mut one, "document");
    settle(first, &mut cx);
    press_key(&mut one, CHORD_PREFIX);

    let lines_one = capture_redraw(first, &mut cx, &text);
    let lines_two = capture_full_draw(second, &mut cx, &text);

    assert!(pending_keys(&mut one).is_some());
    assert!(pending_keys(&mut two).is_none());
    assert_key_first_in_right_group(
        &lines_one,
        &expected,
        before_one,
        right_group_metrics(&mut one),
    );
    assert!(
        !lines_two.iter().any(|line| line == &expected),
        "other window must not draw {expected:?}: {lines_two:?}"
    );
    assert_eq!(right_group_metrics(&mut two), before_two);
}

#[test]
fn the_wait_has_no_one_second_timeout() {
    let (mut cx, app, text) = build_with_text(status_bars_fixture);
    let window = AnyWindowHandle::from(app.window());
    let mut visual = app.visual(&cx);
    let expected = displayed(&mut visual, CHORD_PREFIX);
    let before = right_group_metrics(&mut visual);

    focus_node(&mut visual, "document");
    settle(window, &mut cx);
    press_key(&mut visual, CHORD_PREFIX);
    let waiting_lines = capture_redraw(window, &mut cx, &text);
    assert!(pending_keys(&mut visual).is_some());
    assert_key_first_in_right_group(
        &waiting_lines,
        &expected,
        before,
        right_group_metrics(&mut visual),
    );

    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    let after_lines = capture_full_draw(window, &mut cx, &text);
    assert!(
        pending_keys(&mut visual).is_some(),
        "pending {CHORD_PREFIX} must not time out after 2 seconds"
    );
    assert_key_first_in_right_group(
        &after_lines,
        &expected,
        before,
        right_group_metrics(&mut visual),
    );
}
