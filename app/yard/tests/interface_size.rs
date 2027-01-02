use gpui::{
    App, AppContext, Bounds, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    Global, InteractiveElement, IntoElement, ParentElement, Pixels, Render, Styled, TestAppContext,
    VisualTestContext, Window, WindowOptions, div, px,
};
use serde_json::json;
use std::{fs, time::Duration};
use yard_shell::{Extension, ToggleZoom};
use yard_test::TestApp;
use yard_ui::{
    A11yPreferences, InterfaceScale, ListItem, ListItemSpacing, MenuButton, ModalView, Space,
    TextInput, change_interface_scale, interface_scale, set_system_a11y_preferences_for_test,
    ui_font_size,
};

#[cfg(target_os = "macos")]
const KEY_INCREASE_EQ: &str = "cmd-=";
#[cfg(not(target_os = "macos"))]
const KEY_INCREASE_EQ: &str = "ctrl-=";
#[cfg(target_os = "macos")]
const KEY_INCREASE_PLUS: &str = "cmd-+";
#[cfg(not(target_os = "macos"))]
const KEY_INCREASE_PLUS: &str = "ctrl-+";
#[cfg(target_os = "macos")]
const KEY_DECREASE: &str = "cmd--";
#[cfg(not(target_os = "macos"))]
const KEY_DECREASE: &str = "ctrl--";
#[cfg(target_os = "macos")]
const KEY_RESET: &str = "cmd-0";
#[cfg(not(target_os = "macos"))]
const KEY_RESET: &str = "ctrl-0";

struct ProbeState {
    input: Entity<TextInput>,
    ext: Extension,
}

impl Global for ProbeState {}

struct ProbeView {
    input: Entity<TextInput>,
}

impl Render for ProbeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let gap = Space::S16.px(window, cx);
        div()
            .debug_selector(|| "SIZE-PROBE".into())
            .flex()
            .flex_col()
            .size_full()
            .child(div().debug_selector(|| "SIZE-SPACE".into()).w(gap).h(gap))
            .child(
                div().debug_selector(|| "SIZE-ROW".into()).child(
                    ListItem::new("size-row")
                        .spacing(ListItemSpacing::Sparse)
                        .child("Sample row"),
                ),
            )
            .child(
                div()
                    .debug_selector(|| "SIZE-INPUT".into())
                    .w(px(280.))
                    .child(self.input.clone()),
            )
            .child(div().debug_selector(|| "SIZE-MENU-BUTTON".into()).child(
                MenuButton::new("size-menu-button", "Actions").menu(|_, _| {
                    yard_ui::Menu::new("size-menu")
                        .entry("First action", |_, _| {})
                        .entry("Second action", |_, _| {})
                }),
            ))
    }
}

struct SimpleModal {
    focus: FocusHandle,
}

impl EventEmitter<DismissEvent> for SimpleModal {}

impl Focusable for SimpleModal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ModalView for SimpleModal {}

impl Render for SimpleModal {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .debug_selector(|| "SIZE-MODAL".into())
            .track_focus(&self.focus)
            .child("Modal open")
    }
}

fn register_probe(cx: &mut App, ext: &Extension) {
    yard_shell::set_window_title(cx, "Interface Size");
    let ext_for_modal = ext.clone();
    ext.register(cx, "size_probe.view", &[], move |_, _, window, cx| {
        let input = cx.new(|cx| TextInput::new(window, cx).placeholder("Type here"));
        cx.set_global(ProbeState {
            input: input.clone(),
            ext: ext_for_modal.clone(),
        });
        cx.new(|_| ProbeView { input }).into()
    });
}

fn probe_extension(cx: &mut App, ext: &Extension) {
    register_probe(cx, ext);
    ext.place_root(cx, "root", "size_probe.view");
}

fn draw(visual: &mut VisualTestContext) {
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

fn bounds(visual: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} has no layout bounds"))
}

fn detect_text_scale(cx: &mut App, text_scale: Option<f32>) {
    set_system_a11y_preferences_for_test(
        cx,
        A11yPreferences {
            high_contrast: None,
            reduce_motion: None,
            text_scale,
        },
    );
}

#[gpui::test]
fn level_starts_at_100_steps_by_10_and_clamps_between_50_and_300(cx: &mut TestAppContext) {
    let _app = TestApp::builder().boot(cx);
    assert_eq!(cx.read(interface_scale), 100);

    for expected in (110..=300).step_by(10) {
        cx.update(|cx| change_interface_scale(cx, InterfaceScale::Increase));
        assert_eq!(cx.read(interface_scale), expected);
    }
    cx.update(|cx| change_interface_scale(cx, InterfaceScale::Increase));
    assert_eq!(cx.read(interface_scale), 300);

    for expected in (50..300).step_by(10).rev() {
        cx.update(|cx| change_interface_scale(cx, InterfaceScale::Decrease));
        assert_eq!(cx.read(interface_scale), expected);
    }
    cx.update(|cx| change_interface_scale(cx, InterfaceScale::Decrease));
    assert_eq!(cx.read(interface_scale), 50);

    cx.update(|cx| change_interface_scale(cx, InterfaceScale::Reset));
    assert_eq!(cx.read(interface_scale), 100);
}

fn assert_px_near(actual: Pixels, expected: Pixels, label: &str) {
    assert!(
        (actual - expected).abs() <= px(0.01),
        "{label}: expected {expected:?}, got {actual:?}"
    );
}

#[gpui::test]
fn effective_ui_size_multiplies_clamped_base_text_scale_and_level_once(cx: &mut TestAppContext) {
    cx.update(|cx| detect_text_scale(cx, Some(1.5)));
    let _app = TestApp::builder()
        .settings(json!({"theme": {"ui_font_size": 13.5}}))
        .boot(cx);
    assert_eq!(cx.read(interface_scale), 100);
    assert_px_near(
        cx.read(ui_font_size),
        px(13.5 * 1.5 * 1.0),
        "startup size at 100%",
    );

    for _ in 0..3 {
        cx.update(|cx| change_interface_scale(cx, InterfaceScale::Increase));
    }
    assert_eq!(cx.read(interface_scale), 130);
    assert_px_near(
        cx.read(ui_font_size),
        px(13.5 * 1.5 * 1.3),
        "size at 130% and 1.5x text scale",
    );

    cx.update(|cx| detect_text_scale(cx, Some(2.25)));
    assert_px_near(
        cx.read(ui_font_size),
        px(13.5 * 2.25 * 1.3),
        "size at 130% and 2.25x text scale",
    );

    // Below minimum configured clamp (3 -> 6) applies before text_scale and level.
    let mut low_app = cx.new_app();
    low_app.update(|cx| detect_text_scale(cx, Some(1.5)));
    let _low = TestApp::builder()
        .settings(json!({"theme": {"ui_font_size": 3.0}}))
        .boot(&mut low_app);
    low_app.update(|cx| change_interface_scale(cx, InterfaceScale::Decrease));
    assert_eq!(low_app.read(interface_scale), 90);
    assert_px_near(
        low_app.read(ui_font_size),
        px(6.0 * 1.5 * 0.9),
        "min-clamped base size",
    );

    // Above maximum configured clamp (130 -> 100) applies before text_scale and level.
    let mut high_app = cx.new_app();
    high_app.update(|cx| detect_text_scale(cx, Some(1.5)));
    let _high = TestApp::builder()
        .settings(json!({"theme": {"ui_font_size": 130.0}}))
        .boot(&mut high_app);
    high_app.update(|cx| change_interface_scale(cx, InterfaceScale::Increase));
    assert_eq!(high_app.read(interface_scale), 110);
    assert_px_near(
        high_app.read(ui_font_size),
        px(100.0 * 1.5 * 1.1),
        "max-clamped base size",
    );
}

#[gpui::test]
fn text_spacing_rows_and_open_raised_menu_follow_interface_size(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .extension("size_probe", probe_extension)
        .boot(cx);
    let mut visual = app.visual(cx);
    draw(&mut visual);

    // Open the raised menu before resizing so it stays open across the change.
    let menu_button = bounds(&mut visual, "SIZE-MENU-BUTTON");
    visual.simulate_click(menu_button.center(), gpui::Modifiers::default());
    draw(&mut visual);

    let title_100 = bounds(&mut visual, "window-title").size.height;
    let space_100 = bounds(&mut visual, "SIZE-SPACE").size.height;
    let row_100 = bounds(&mut visual, "SIZE-ROW").size.height;
    let menu_100 = bounds(&mut visual, "menu-surface").size.height;
    let menu_row_100 = bounds(&mut visual, "menu-row-0").size.height;

    for _ in 0..5 {
        cx.update(|cx| change_interface_scale(cx, InterfaceScale::Increase));
    }
    assert_eq!(cx.read(interface_scale), 150);
    // Let the change itself schedule the redraw; do not call window.refresh().
    cx.run_until_parked();

    let title_150 = bounds(&mut visual, "window-title").size.height;
    let space_150 = bounds(&mut visual, "SIZE-SPACE").size.height;
    let row_150 = bounds(&mut visual, "SIZE-ROW").size.height;
    let menu_150 = bounds(&mut visual, "menu-surface").size.height;
    let menu_row_150 = bounds(&mut visual, "menu-row-0").size.height;

    assert!(
        title_150 > title_100,
        "title: {title_100:?} -> {title_150:?}"
    );
    assert!(
        space_150 > space_100,
        "space: {space_100:?} -> {space_150:?}"
    );
    assert!(row_150 > row_100, "row: {row_100:?} -> {row_150:?}");
    assert!(
        menu_150 > menu_100,
        "open menu surface: {menu_100:?} -> {menu_150:?}"
    );
    assert!(
        menu_row_150 > menu_row_100,
        "open menu row: {menu_row_100:?} -> {menu_row_150:?}"
    );
}

fn open_shell_window(cx: &mut TestAppContext) -> gpui::WindowHandle<yard_shell::Shell> {
    let task = cx.update(|cx| cx.open_window(WindowOptions::default(), yard_shell::new_shell));
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    slot.borrow_mut()
        .take()
        .expect("window open task completed")
        .expect("window opened")
}

#[gpui::test]
fn interface_size_applies_to_all_open_windows_and_later_windows(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .extension("size_probe", probe_extension)
        .boot(cx);
    let mut first = app.visual(cx);
    let second_handle = open_shell_window(cx);
    let mut second = VisualTestContext::from_window(second_handle.into(), cx);
    draw(&mut first);
    draw(&mut second);
    assert_eq!(first.update(|window, _| window.rem_size()), px(16.));
    assert_eq!(second.update(|window, _| window.rem_size()), px(16.));

    cx.update(|cx| change_interface_scale(cx, InterfaceScale::Increase));
    cx.update(|cx| change_interface_scale(cx, InterfaceScale::Increase));
    assert_eq!(cx.read(interface_scale), 120);
    // Let the change itself schedule redraws; do not call window.refresh().
    cx.run_until_parked();
    let expected = px(16. * 1.2);
    assert_px_near(
        first.update(|window, _| window.rem_size()),
        expected,
        "first window rem size",
    );
    assert_px_near(
        second.update(|window, _| window.rem_size()),
        expected,
        "second window rem size",
    );

    let third_handle = open_shell_window(cx);
    let mut third = VisualTestContext::from_window(third_handle.into(), cx);
    draw(&mut third);
    assert_px_near(
        third.update(|window, _| window.rem_size()),
        expected,
        "later window rem size",
    );
}

#[gpui::test]
fn interface_size_is_never_persisted_and_tracks_live_ui_font_size_changes(cx: &mut TestAppContext) {
    let settings = json!({"theme": {"ui_font_size": 16}});
    let app = TestApp::builder().settings(settings).boot(cx);
    let settings_path = app.paths().settings_file();
    let session_path = app.paths().session_file();
    let state_path = app.paths().state_file();
    if let Some(parent) = session_path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    if let Some(parent) = state_path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(&session_path, b"{\"kept\":true}\n").unwrap();
    fs::write(&state_path, b"{\"kept\":true}\n").unwrap();

    let settings_before = fs::read(&settings_path).unwrap();
    let session_before = fs::read(&session_path).unwrap();
    let state_before = fs::read(&state_path).unwrap();

    for _ in 0..3 {
        cx.update(|cx| change_interface_scale(cx, InterfaceScale::Increase));
    }
    cx.run_until_parked();
    assert_eq!(cx.read(interface_scale), 130);
    assert_eq!(fs::read(&settings_path).unwrap(), settings_before);
    assert_eq!(fs::read(&session_path).unwrap(), session_before);
    assert_eq!(fs::read(&state_path).unwrap(), state_before);

    // Changing ui_font_size keeps the current level.
    app.write_settings(cx, json!({"theme": {"ui_font_size": 20}}));
    assert_eq!(cx.read(interface_scale), 130);
    assert_px_near(
        cx.read(ui_font_size),
        px(20. * 1.3),
        "live ui_font_size with level kept",
    );

    // Reset returns to the currently configured ui_font_size (20), not the startup size (16).
    cx.update(|cx| change_interface_scale(cx, InterfaceScale::Reset));
    assert_eq!(cx.read(interface_scale), 100);
    assert_eq!(cx.read(ui_font_size), px(20.));

    // A fresh app starts back at 100.
    let mut next_app = cx.new_app();
    let _next = TestApp::builder()
        .settings(json!({"theme": {"ui_font_size": 20}}))
        .boot(&mut next_app);
    assert_eq!(next_app.read(interface_scale), 100);
    assert_eq!(next_app.read(ui_font_size), px(20.));
}

#[gpui::test]
fn default_keys_work_from_focused_text_field_and_with_open_modal_and_stay_separate_from_node_zoom(
    cx: &mut TestAppContext,
) {
    let app = TestApp::builder()
        .extension("size_probe", |cx, ext| {
            register_probe(cx, ext);
            ext.place_root(cx, "tabs", "yard.tabs");
            ext.place(cx, "child", "size_probe.view", "tabs", "children");
        })
        .boot(cx);
    let mut visual = app.visual(cx);
    draw(&mut visual);

    // Focus the text input and verify shortcuts resize without typing characters.
    visual.update(|window, cx| {
        let focus = cx.global::<ProbeState>().input.focus_handle(cx);
        focus.focus(window, cx);
    });
    draw(&mut visual);

    visual.simulate_keystrokes(KEY_INCREASE_EQ);
    assert_eq!(cx.read(interface_scale), 110);
    visual.simulate_keystrokes(KEY_INCREASE_PLUS);
    assert_eq!(cx.read(interface_scale), 120);
    visual.simulate_keystrokes(KEY_DECREASE);
    assert_eq!(cx.read(interface_scale), 110);
    visual.simulate_keystrokes(KEY_RESET);
    assert_eq!(cx.read(interface_scale), 100);

    let typed = cx.read(|cx| cx.global::<ProbeState>().input.read(cx).text().to_owned());
    assert_eq!(
        typed, "",
        "interface size shortcuts must not type into input"
    );

    // Node zoom stays separate from interface size.
    visual.dispatch_action(ToggleZoom);
    draw(&mut visual);
    assert_eq!(cx.read(interface_scale), 100);
    visual.simulate_keystrokes(KEY_INCREASE_EQ);
    assert_eq!(cx.read(interface_scale), 110);
    assert_eq!(
        visual
            .update(|window, cx| yard_shell::zoomed(window, cx))
            .as_deref(),
        Some("child")
    );

    // Shortcuts also work while a modal is open.
    visual.update(|window, cx| {
        let ext = cx.global::<ProbeState>().ext.clone();
        ext.toggle_modal(window, cx, |_, cx| SimpleModal {
            focus: cx.focus_handle(),
        });
    });
    draw(&mut visual);
    assert!(visual.update(|window, cx| yard_shell::has_modal(window, cx)));
    visual.simulate_keystrokes(KEY_INCREASE_EQ);
    assert_eq!(cx.read(interface_scale), 120);
    visual.simulate_keystrokes(KEY_DECREASE);
    assert_eq!(cx.read(interface_scale), 110);
    visual.simulate_keystrokes(KEY_RESET);
    assert_eq!(cx.read(interface_scale), 100);
}

#[gpui::test]
fn user_keymap_can_rebind_and_unbind_interface_size_shortcuts(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .extension("size_probe", probe_extension)
        .boot(cx);
    let mut visual = app.visual(cx);
    draw(&mut visual);

    let keymap = json!([
        {
            "context": "Shell",
            "unbind": {
                KEY_INCREASE_EQ: "yard::IncreaseInterfaceSize",
                KEY_RESET: "yard::ResetInterfaceSize"
            },
            "bindings": {
                "alt-f9": "yard::IncreaseInterfaceSize"
            }
        }
    ]);
    fs::write(app.paths().keymap_file(), keymap.to_string()).unwrap();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();

    visual.simulate_keystrokes(KEY_INCREASE_EQ);
    assert_eq!(
        cx.read(interface_scale),
        100,
        "unbound default must do nothing"
    );

    visual.simulate_keystrokes("alt-f9");
    assert_eq!(cx.read(interface_scale), 110, "rebound key must increase");

    visual.simulate_keystrokes(KEY_RESET);
    assert_eq!(
        cx.read(interface_scale),
        110,
        "unbound reset must do nothing"
    );
}
