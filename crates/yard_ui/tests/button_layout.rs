//! YARD#165 item 5a & 5b: button truncation, full width, loading, and key hint tests.
//!
//! Note: `Button::key_hint` does not exist on HEAD yet, so this integration test binary
//! intentionally fails to compile until item 5b is implemented. The click-event modifier
//! and callback-precedence tests live in `crates/yard_ui/src/button/tests.rs` so they can
//! exercise the in-crate `a11y_click_for_test` path.

#[allow(dead_code)]
#[path = "support/a11y.rs"]
mod a11y;

#[allow(dead_code)]
#[path = "support/rich_text.rs"]
mod support;

use gpui::{
    AnyElement, App, Context, FocusHandle, InteractiveElement, IntoElement, KeyBinding, KeyUpEvent,
    Keystroke, Modifiers, ParentElement, Render, Styled, TestAppContext, VisualTestContext, Window,
    accesskit::{Action, Invalid, Node, Role, TreeUpdate},
    div, px, size,
};
use std::{
    cell::Cell,
    rc::Rc,
    sync::{Arc, Mutex},
};
use support::CodeAwareTextSystem;
use yard_ui::{Button, IconButton, IconName, KeyHint, KeyHintStyle, v_flex};

type Counter = Rc<Cell<u32>>;
type ShapedLines = Arc<Mutex<Vec<String>>>;
type HostBuilder = Box<dyn Fn(&mut Window, &mut App) -> AnyElement>;

const LONG_LABEL: &str = "Export diagnostics archive for this workspace";
const TRUNCATE_CONTAINER_WIDTH: f32 = 100.;
const FULL_WIDTH_COLUMN: f32 = 240.;

gpui::actions!(button_layout_tests, [NextStop, SaveAction, UnboundAction]);

#[cfg(target_os = "macos")]
const HINT_KEY: &str = "cmd-s";
#[cfg(not(target_os = "macos"))]
const HINT_KEY: &str = "ctrl-s";

struct Host {
    build: HostBuilder,
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child((self.build)(window, cx))
    }
}

fn settle_frames(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    for _ in 0..4 {
        visual.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx).clear(cx);
        });
        visual.run_until_parked();
    }
}

fn open_host_with_text_system(
    cx: &mut TestAppContext,
    width: f32,
    height: f32,
    build: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
) -> (VisualTestContext, ShapedLines) {
    let text_system = CodeAwareTextSystem::default();
    let shaped_lines = text_system.shaped_lines.clone();
    let mut app =
        TestAppContext::build_with_text_system(cx.dispatcher.clone(), None, Arc::new(text_system));
    app.update(yard_ui::init);
    let build: HostBuilder = Box::new(build);
    let window = app.open_window(size(px(width), px(height)), move |_, _| Host { build });
    let mut visual = VisualTestContext::from_window(window.into(), &app);
    visual.simulate_accessibility_activation();
    visual.update(|window, _| window.activate_window());
    settle_frames(&mut visual);
    (visual, shaped_lines)
}

fn open_host_with_keys_and_text_system(
    cx: &mut TestAppContext,
    width: f32,
    height: f32,
    build: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
) -> (VisualTestContext, ShapedLines) {
    let text_system = CodeAwareTextSystem::default();
    let shaped_lines = text_system.shaped_lines.clone();
    let mut app =
        TestAppContext::build_with_text_system(cx.dispatcher.clone(), None, Arc::new(text_system));
    app.update(|cx| {
        yard_ui::init(cx);
        cx.bind_keys([KeyBinding::new(HINT_KEY, SaveAction, None)]);
    });
    let build: HostBuilder = Box::new(build);
    let window = app.open_window(size(px(width), px(height)), move |_, _| Host { build });
    let mut visual = VisualTestContext::from_window(window.into(), &app);
    visual.simulate_accessibility_activation();
    visual.update(|window, _| window.activate_window());
    settle_frames(&mut visual);
    (visual, shaped_lines)
}

fn unique_in_order(lines: &[String]) -> Vec<String> {
    let mut seen = Vec::new();
    for line in lines {
        if !seen.contains(line) {
            seen.push(line.clone());
        }
    }
    seen
}

fn open_host(
    cx: &mut TestAppContext,
    width: f32,
    height: f32,
    build: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
) -> VisualTestContext {
    cx.update(|cx| {
        yard_ui::init(cx);
        cx.bind_keys([KeyBinding::new("tab", NextStop, Some("ButtonLayoutHost"))]);
    });
    let build: HostBuilder = Box::new(build);
    let window = cx.open_window(size(px(width), px(height)), move |_, _| Host { build });
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_accessibility_activation();
    visual.update(|window, _| window.activate_window());
    settle_frames(&mut visual);
    visual
}

fn snapshot(visual: &mut VisualTestContext) -> TreeUpdate {
    a11y::draw_active_tree(visual)
}

fn find_button<'a>(update: &'a TreeUpdate, label: &str) -> &'a Node {
    update
        .nodes
        .iter()
        .find_map(|(_, node)| {
            (node.role() == Role::Button && node.label() == Some(label)).then_some(node)
        })
        .unwrap_or_else(|| {
            let found: Vec<(Role, Option<&str>)> = update
                .nodes
                .iter()
                .map(|(_, node)| (node.role(), node.label()))
                .collect();
            panic!("missing Role::Button labeled {label:?} in {found:?}")
        })
}

fn logical_width(visual: &mut VisualTestContext, node: &Node) -> f32 {
    let bounds = node.bounds().expect("button node must report bounds");
    let width = (bounds.x1 - bounds.x0) as f32;
    let factor = visual.update(|window, _| window.scale_factor());
    width / factor
}

fn press_key(visual: &mut VisualTestContext, key: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os(key, os)
        .unwrap_or_else(|err| panic!("invalid keystroke {key:?}: {err}"))
        .with_simulated_ime();
    visual.update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
    visual.simulate_event(KeyUpEvent { keystroke });
    settle_frames(visual);
}

#[gpui::test]
fn a_truncated_button_shrinks_to_its_container_and_shows_an_ellipsis(cx: &mut TestAppContext) {
    // Without truncate: keeps content width wider than 100 px and does not shape an ellipsis.
    let (mut untruncated_visual, untruncated_lines) =
        open_host_with_text_system(cx, 640., 200., |_, _| {
            v_flex()
                .w(px(TRUNCATE_CONTAINER_WIDTH))
                .items_start()
                .child(Button::new("untruncated", LONG_LABEL))
                .into_any_element()
        });
    let untruncated_snap = snapshot(&mut untruncated_visual);
    let untruncated_node = find_button(&untruncated_snap, LONG_LABEL);
    let untruncated_width = logical_width(&mut untruncated_visual, untruncated_node);
    assert!(
        untruncated_width > TRUNCATE_CONTAINER_WIDTH,
        "without truncate(true), button width {untruncated_width} must stay wider than {TRUNCATE_CONTAINER_WIDTH}"
    );
    assert!(
        !untruncated_lines
            .lock()
            .unwrap()
            .iter()
            .any(|line| line.ends_with('…')),
        "without truncate(true), label must not be truncated with an ellipsis: {:?}",
        untruncated_lines.lock().unwrap()
    );

    // With truncate(true): shrinks to fit the 100 px container and shows an ellipsis.
    let (mut truncated_visual, truncated_lines) =
        open_host_with_text_system(cx, 640., 200., |_, _| {
            v_flex()
                .w(px(TRUNCATE_CONTAINER_WIDTH))
                .items_start()
                .child(Button::new("truncated", LONG_LABEL).truncate(true))
                .into_any_element()
        });
    let truncated_snap = snapshot(&mut truncated_visual);
    let truncated_node = find_button(&truncated_snap, LONG_LABEL);
    let truncated_width = logical_width(&mut truncated_visual, truncated_node);
    assert!(
        truncated_width > 0. && truncated_width <= TRUNCATE_CONTAINER_WIDTH + 0.5,
        "with truncate(true), button width {truncated_width} must fit within {TRUNCATE_CONTAINER_WIDTH}"
    );
    let shaped = truncated_lines.lock().unwrap().clone();
    assert!(
        shaped
            .iter()
            .any(|line| line.ends_with('…') && line.len() < LONG_LABEL.len()),
        "with truncate(true), shaped label must end with an ellipsis: {shaped:?}"
    );
}

#[gpui::test]
fn a_full_width_button_fills_a_bounded_column(cx: &mut TestAppContext) {
    let mut visual = open_host(cx, 640., 240., |_, _| {
        v_flex()
            .w(px(FULL_WIDTH_COLUMN))
            .items_start()
            .gap_2()
            .child(Button::new("content", "Content"))
            .child(Button::new("full", "Full").full_width(true))
            .into_any_element()
    });
    let snap = snapshot(&mut visual);
    let content_width = logical_width(&mut visual, find_button(&snap, "Content"));
    let full_width = logical_width(&mut visual, find_button(&snap, "Full"));
    assert!(
        content_width < FULL_WIDTH_COLUMN - 1.,
        "button without full_width(true) should keep content width, got {content_width} in {FULL_WIDTH_COLUMN}px column"
    );
    assert!(
        (full_width - FULL_WIDTH_COLUMN).abs() <= 0.5,
        "button with full_width(true) must fill {FULL_WIDTH_COLUMN}px column, got {full_width}"
    );
}

struct LoadingView {
    root: FocusHandle,
    before: FocusHandle,
    button_focus: FocusHandle,
    after: FocusHandle,
    loading: bool,
    clicks: Counter,
}

impl Render for LoadingView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let clicks = self.clicks.clone();
        v_flex()
            .size_full()
            .p_4()
            .gap_3()
            .items_start()
            .key_context("ButtonLayoutHost")
            .track_focus(&self.root)
            .on_action(|_: &NextStop, window, cx| window.focus_next(cx))
            .child(div().id("before").track_focus(&self.before).h(px(12.)))
            .child(
                div().debug_selector(|| "LOADING-BTN".into()).child(
                    Button::new("loading-btn", "Saving…")
                        .start_icon(IconName::Check)
                        .loading(self.loading)
                        .with_focus_handle(self.button_focus.clone())
                        .on_click(move |_, _| {
                            clicks.set(clicks.get() + 1);
                        }),
                ),
            )
            .child(div().id("after").track_focus(&self.after).h(px(12.)))
    }
}

struct LoadingFixture {
    view: gpui::Entity<LoadingView>,
    visual: VisualTestContext,
    before: FocusHandle,
    button_focus: FocusHandle,
    after: FocusHandle,
    clicks: Counter,
}

fn open_loading_view(cx: &mut TestAppContext, initial_loading: bool) -> LoadingFixture {
    cx.update(|cx| {
        yard_ui::init(cx);
        cx.bind_keys([KeyBinding::new("tab", NextStop, Some("ButtonLayoutHost"))]);
    });
    let clicks: Counter = Rc::new(Cell::new(0));
    let counted = clicks.clone();
    let window = cx.open_window(size(px(480.), px(240.)), move |_, cx| LoadingView {
        root: cx.focus_handle(),
        before: cx.focus_handle().tab_stop(true),
        button_focus: cx.focus_handle().tab_stop(true),
        after: cx.focus_handle().tab_stop(true),
        loading: initial_loading,
        clicks: counted,
    });
    let view = window.root(cx).expect("loading view");
    let (before, button_focus, after) = view.read_with(cx, |this, _| {
        (
            this.before.clone(),
            this.button_focus.clone(),
            this.after.clone(),
        )
    });
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_accessibility_activation();
    visual.update(|window, _| window.activate_window());
    settle_frames(&mut visual);
    LoadingFixture {
        view,
        visual,
        before,
        button_focus,
        after,
        clicks,
    }
}

#[gpui::test]
fn a_loading_button_keeps_its_width_and_takes_no_clicks(cx: &mut TestAppContext) {
    let mut fixture = open_loading_view(cx, false);

    // Measure non-loading width and verify pointer click works before loading.
    let idle_snap = snapshot(&mut fixture.visual);
    let idle_width = logical_width(&mut fixture.visual, find_button(&idle_snap, "Saving…"));
    let center = fixture
        .visual
        .debug_bounds("LOADING-BTN")
        .expect("loading button bounds")
        .center();
    fixture.visual.simulate_click(center, Modifiers::default());
    settle_frames(&mut fixture.visual);
    assert_eq!(
        fixture.clicks.get(),
        1,
        "sanity check: idle button handles click"
    );

    // Switch to loading: width stays equal, node is not marked disabled, and clicks are ignored.
    fixture.view.update(&mut fixture.visual, |this, cx| {
        this.loading = true;
        cx.notify();
    });
    settle_frames(&mut fixture.visual);

    let loading_snap = snapshot(&mut fixture.visual);
    let loading_node = find_button(&loading_snap, "Saving…");
    let loading_width = logical_width(&mut fixture.visual, loading_node);
    assert!(
        (loading_width - idle_width).abs() <= 0.5,
        "loading button must keep its non-loading width: idle={idle_width}, loading={loading_width}"
    );
    assert!(
        !loading_node.is_disabled(),
        "busy is not a disabled accessibility state for a loading button"
    );

    // Pointer click does nothing.
    let center = fixture
        .visual
        .debug_bounds("LOADING-BTN")
        .expect("loading button bounds")
        .center();
    fixture.visual.simulate_click(center, Modifiers::default());
    settle_frames(&mut fixture.visual);
    assert_eq!(
        fixture.clicks.get(),
        1,
        "pointer click on a loading button must do nothing"
    );

    // Keyboard enter and space do nothing while focused.
    let button_focus = fixture.button_focus.clone();
    fixture
        .visual
        .update(|window, cx| button_focus.focus(window, cx));
    settle_frames(&mut fixture.visual);
    press_key(&mut fixture.visual, "enter");
    press_key(&mut fixture.visual, "space");
    assert_eq!(
        fixture.clicks.get(),
        1,
        "enter and space on a loading button must do nothing"
    );
}

#[gpui::test]
fn a_loading_button_keeps_its_focus_and_tab_stop(cx: &mut TestAppContext) {
    let mut fixture = open_loading_view(cx, true);

    // Tab navigation visits the loading button instead of skipping it.
    let before = fixture.before.clone();
    fixture.visual.update(|window, cx| before.focus(window, cx));
    settle_frames(&mut fixture.visual);
    press_key(&mut fixture.visual, "tab");
    assert_eq!(
        fixture.visual.update(|window, cx| window.focused(cx)),
        Some(fixture.button_focus.clone()),
        "loading button must keep its tab stop"
    );
    press_key(&mut fixture.visual, "tab");
    assert_eq!(
        fixture.visual.update(|window, cx| window.focused(cx)),
        Some(fixture.after.clone()),
        "next tab after loading button must move to the following control"
    );

    // Switching from non-loading to loading while focused keeps focus on the button.
    fixture.view.update(&mut fixture.visual, |this, cx| {
        this.loading = false;
        cx.notify();
    });
    settle_frames(&mut fixture.visual);
    let button_focus = fixture.button_focus.clone();
    fixture
        .visual
        .update(|window, cx| button_focus.focus(window, cx));
    settle_frames(&mut fixture.visual);
    fixture.view.update(&mut fixture.visual, |this, cx| {
        this.loading = true;
        cx.notify();
    });
    settle_frames(&mut fixture.visual);
    assert!(
        fixture
            .visual
            .update(|window, _| button_focus.is_focused(window)),
        "entering loading state must not drop focus from the button"
    );
    assert_eq!(
        fixture.visual.update(|window, cx| window.focused(cx)),
        Some(button_focus),
        "window.focused must stay on the loading button"
    );
}

#[gpui::test]
fn a_key_hint_shows_the_bound_keys_after_the_label(cx: &mut TestAppContext) {
    // Capture the runs that a standalone plain-text KeyHint draws on this OS.
    let (_standalone_visual, standalone_lines) =
        open_host_with_keys_and_text_system(cx, 480., 160., |_, cx| {
            v_flex()
                .items_start()
                .child(KeyHint::for_action(&SaveAction, cx).style(KeyHintStyle::Label))
                .into_any_element()
        });
    let expected_hint_runs = unique_in_order(&standalone_lines.lock().unwrap());
    assert!(
        !expected_hint_runs.is_empty(),
        "standalone KeyHintStyle::Label for a bound action must draw text runs"
    );

    let (mut plain_visual, _) = open_host_with_keys_and_text_system(cx, 480., 160., |_, _| {
        v_flex()
            .items_start()
            .child(Button::new("plain", "Save"))
            .into_any_element()
    });
    let plain_snap = snapshot(&mut plain_visual);
    let plain_width = logical_width(&mut plain_visual, find_button(&plain_snap, "Save"));

    let (mut hinted_visual, hinted_lines) =
        open_host_with_keys_and_text_system(cx, 480., 160., |_, _| {
            v_flex()
                .items_start()
                .child(Button::new("hinted", "Save").key_hint(&SaveAction))
                .into_any_element()
        });
    let hinted_snap = snapshot(&mut hinted_visual);
    let hinted_width = logical_width(&mut hinted_visual, find_button(&hinted_snap, "Save"));
    assert!(
        hinted_width > plain_width,
        "button with a bound key hint must be wider than without: hinted={hinted_width}, plain={plain_width}"
    );

    let hinted_runs = unique_in_order(&hinted_lines.lock().unwrap());
    let label_pos = hinted_runs
        .iter()
        .position(|line| line == "Save")
        .expect("button must shape its label");
    assert_eq!(
        &hinted_runs[label_pos + 1..],
        expected_hint_runs.as_slice(),
        "button must draw the KeyHintStyle::Label runs after its label: hinted={hinted_runs:?}, expected={expected_hint_runs:?}"
    );
}

#[gpui::test]
fn a_key_hint_without_a_binding_takes_no_space(cx: &mut TestAppContext) {
    let (mut plain_visual, plain_lines) =
        open_host_with_keys_and_text_system(cx, 480., 160., |_, _| {
            v_flex()
                .items_start()
                .child(Button::new("plain", "Export"))
                .into_any_element()
        });
    let plain_snap = snapshot(&mut plain_visual);
    let plain_width = logical_width(&mut plain_visual, find_button(&plain_snap, "Export"));

    let (mut unbound_visual, unbound_lines) =
        open_host_with_keys_and_text_system(cx, 480., 160., |_, _| {
            v_flex()
                .items_start()
                .child(Button::new("unbound", "Export").key_hint(&UnboundAction))
                .into_any_element()
        });
    let unbound_snap = snapshot(&mut unbound_visual);
    let unbound_width = logical_width(&mut unbound_visual, find_button(&unbound_snap, "Export"));
    assert!(
        (unbound_width - plain_width).abs() <= 0.5,
        "button with an unbound key hint must keep the plain width: unbound={unbound_width}, plain={plain_width}"
    );
    assert_eq!(
        unique_in_order(&unbound_lines.lock().unwrap()),
        unique_in_order(&plain_lines.lock().unwrap()),
        "unbound key hint must not draw any extra text"
    );
}

#[gpui::test]
fn the_key_hint_is_the_buttons_keyboard_shortcut(cx: &mut TestAppContext) {
    let mut visual = open_host(cx, 480., 200., |_, _| {
        v_flex()
            .items_start()
            .gap_2()
            .child(Button::new("save", "Save").key_hint(&SaveAction))
            .child(Button::new("unbound", "Export").key_hint(&UnboundAction))
            .child(Button::new("plain", "Cancel"))
            .into_any_element()
    });
    visual.update(|_, cx| cx.bind_keys([KeyBinding::new(HINT_KEY, SaveAction, None)]));
    settle_frames(&mut visual);

    let os = visual.read(|cx| cx.platform_info().os);
    let expected = Keystroke::parse_with_os(HINT_KEY, os)
        .unwrap()
        .display(os)
        .to_string();
    let snap = snapshot(&mut visual);
    assert_eq!(
        find_button(&snap, "Save").keyboard_shortcut(),
        Some(expected.as_str()),
        "bound key hint must publish the menu shortcut format on keyboard_shortcut"
    );
    assert_eq!(
        find_button(&snap, "Export").keyboard_shortcut(),
        None,
        "unbound key hint must not publish a keyboard_shortcut"
    );
    assert_eq!(
        find_button(&snap, "Cancel").keyboard_shortcut(),
        None,
        "button without a key hint must not publish a keyboard_shortcut"
    );
}

#[gpui::test]
fn disabled_button_keeps_name_description_invalid_and_shortcut(cx: &mut TestAppContext) {
    let mut visual = open_host(cx, 480., 240., |_, _| {
        v_flex()
            .items_start()
            .gap_2()
            .child(
                Button::new("save-enabled", "Save enabled")
                    .field_accessibility(Some("Required".into()), true)
                    .key_hint(&SaveAction)
                    .on_click(|_, _| {}),
            )
            .child(
                Button::new("save-disabled", "Save disabled")
                    .field_accessibility(Some("Required".into()), true)
                    .key_hint(&SaveAction)
                    .disabled(true)
                    .on_click(|_, _| {}),
            )
            .child(
                IconButton::new("copy-enabled", IconName::Copy)
                    .aria_label("Copy enabled")
                    .field_accessibility(Some("Required".into()), true)
                    .on_click(|_, _| {}),
            )
            .child(
                IconButton::new("copy-disabled", IconName::Copy)
                    .aria_label("Copy disabled")
                    .field_accessibility(Some("Required".into()), true)
                    .disabled(true)
                    .on_click(|_, _| {}),
            )
            .into_any_element()
    });
    visual.update(|_, cx| cx.bind_keys([KeyBinding::new(HINT_KEY, SaveAction, None)]));
    settle_frames(&mut visual);

    let os = visual.read(|cx| cx.platform_info().os);
    let expected_shortcut = Keystroke::parse_with_os(HINT_KEY, os)
        .unwrap()
        .display(os)
        .to_string();
    let snap = snapshot(&mut visual);

    let enabled_btn = find_button(&snap, "Save enabled");
    assert!(!enabled_btn.is_disabled());
    assert!(enabled_btn.supports_action(Action::Click));
    assert_eq!(enabled_btn.description(), Some("Required"));
    assert_eq!(enabled_btn.invalid(), Some(Invalid::True));
    assert_eq!(
        enabled_btn.keyboard_shortcut(),
        Some(expected_shortcut.as_str())
    );

    let disabled_btn = find_button(&snap, "Save disabled");
    assert!(disabled_btn.is_disabled());
    assert!(!disabled_btn.supports_action(Action::Click));
    assert_eq!(disabled_btn.label(), Some("Save disabled"));
    assert_eq!(disabled_btn.description(), Some("Required"));
    assert_eq!(disabled_btn.invalid(), Some(Invalid::True));
    assert_eq!(
        disabled_btn.keyboard_shortcut(),
        Some(expected_shortcut.as_str())
    );

    let enabled_icon = find_button(&snap, "Copy enabled");
    assert!(!enabled_icon.is_disabled());
    assert!(enabled_icon.supports_action(Action::Click));
    assert_eq!(enabled_icon.description(), Some("Required"));
    assert_eq!(enabled_icon.invalid(), Some(Invalid::True));

    let disabled_icon = find_button(&snap, "Copy disabled");
    assert!(disabled_icon.is_disabled());
    assert!(!disabled_icon.supports_action(Action::Click));
    assert_eq!(disabled_icon.label(), Some("Copy disabled"));
    assert_eq!(disabled_icon.description(), Some("Required"));
    assert_eq!(disabled_icon.invalid(), Some(Invalid::True));
}

#[gpui::test]
fn button_node_is_right_on_first_frame_after_activation_and_after_disabling(
    cx: &mut TestAppContext,
) {
    struct ToggleDisabledHost {
        disabled: bool,
    }

    impl Render for ToggleDisabledHost {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            v_flex()
                .size_full()
                .items_start()
                .gap_2()
                .child(
                    Button::new("live-btn", "Apply")
                        .field_accessibility(Some("Applies pending edits".into()), true)
                        .key_hint(&SaveAction)
                        .disabled(self.disabled)
                        .on_click(|_, _| {}),
                )
                .child(
                    IconButton::new("live-icon", IconName::Check)
                        .aria_label("Confirm")
                        .field_accessibility(Some("Confirms selection".into()), true)
                        .disabled(self.disabled)
                        .on_click(|_, _| {}),
                )
                .child(
                    Button::new("static-disabled", "Locked")
                        .field_accessibility(Some("Unavailable".into()), true)
                        .key_hint(&SaveAction)
                        .disabled(true)
                        .on_click(|_, _| {}),
                )
        }
    }

    cx.update(|cx| {
        yard_ui::init(cx);
        cx.bind_keys([KeyBinding::new(HINT_KEY, SaveAction, None)]);
    });
    let window = cx.open_window(size(px(480.), px(240.)), |_, _| ToggleDisabledHost {
        disabled: false,
    });
    let view = window.root(cx).expect("host view");
    let mut visual = VisualTestContext::from_window(window.into(), cx);

    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        assert!(!window.is_a11y_active());
        assert!(window.last_a11y_tree_update().is_none());
    });

    let os = visual.read(|cx| cx.platform_info().os);
    let expected_shortcut = Keystroke::parse_with_os(HINT_KEY, os)
        .unwrap()
        .display(os)
        .to_string();

    // Turn accessibility on and assert on the very first frame drawn afterwards.
    let first = a11y::draw_tree(&mut visual);
    let live_btn = find_button(&first, "Apply");
    assert!(!live_btn.is_disabled());
    assert!(live_btn.supports_action(Action::Click));
    assert_eq!(live_btn.description(), Some("Applies pending edits"));
    assert_eq!(live_btn.invalid(), Some(Invalid::True));
    assert_eq!(
        live_btn.keyboard_shortcut(),
        Some(expected_shortcut.as_str())
    );

    let live_icon = find_button(&first, "Confirm");
    assert!(!live_icon.is_disabled());
    assert!(live_icon.supports_action(Action::Click));
    assert_eq!(live_icon.description(), Some("Confirms selection"));
    assert_eq!(live_icon.invalid(), Some(Invalid::True));

    let locked = find_button(&first, "Locked");
    assert!(locked.is_disabled());
    assert!(!locked.supports_action(Action::Click));
    assert_eq!(locked.description(), Some("Unavailable"));
    assert_eq!(locked.invalid(), Some(Invalid::True));
    assert_eq!(locked.keyboard_shortcut(), Some(expected_shortcut.as_str()));

    // Transition the enabled controls to disabled and assert on the very next frame.
    view.update(&mut visual, |host, cx| {
        host.disabled = true;
        cx.notify();
    });
    let after = a11y::draw_active_tree(&mut visual);
    let disabled_btn = find_button(&after, "Apply");
    assert!(disabled_btn.is_disabled());
    assert!(!disabled_btn.supports_action(Action::Click));
    assert_eq!(disabled_btn.description(), Some("Applies pending edits"));
    assert_eq!(disabled_btn.invalid(), Some(Invalid::True));
    assert_eq!(
        disabled_btn.keyboard_shortcut(),
        Some(expected_shortcut.as_str())
    );

    let disabled_icon = find_button(&after, "Confirm");
    assert!(disabled_icon.is_disabled());
    assert!(!disabled_icon.supports_action(Action::Click));
    assert_eq!(disabled_icon.description(), Some("Confirms selection"));
    assert_eq!(disabled_icon.invalid(), Some(Invalid::True));
}
