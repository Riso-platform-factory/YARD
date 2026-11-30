mod workbench_support;

use gpui::{
    App, AppContext, Context, DismissEvent, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, MouseButton, ParentElement, Render, Role,
    StatefulInteractiveElement, Styled, TestAppContext, VisualTestContext, Window, div, point, px,
};
use serde_json::json;
use workbench_support::*;
use yard_app::{Arrangement, BarSpan, Span};
use yard_shell::{Extension, has_modal, is_hidden, node_bounds, node_focus_handle, selected_tab};
use yard_test::{TestApp, capture_trace, press_key};
use yard_ui::{Button, Modal, ModalView, Toolbar};

const FOCUS_ACTIONS: [(&str, &str, Option<&str>); 7] = [
    ("yard::FocusActivityBar", "activitybar", None),
    ("yard::FocusPrimarySideBar", "primarysidebar", None),
    ("yard::FocusEditorArea", "editorarea", None),
    ("yard::FocusPanel", "panel", None),
    ("yard::FocusSecondarySideBar", "secondarysidebar", None),
    ("yard::FocusNextPart", "nextpart", Some("f6")),
    ("yard::FocusPreviousPart", "previouspart", Some("shift-f6")),
];

fn focus(visual: &mut VisualTestContext, node: &str) {
    visual.update(|window, cx| {
        node_focus_handle(cx, node)
            .unwrap_or_else(|| panic!("{node} has no focus handle"))
            .focus(window, cx);
    });
}

fn assert_focus(visual: &mut VisualTestContext, node: &str) {
    visual.update(|window, cx| {
        assert!(
            node_focus_handle(cx, node).is_some_and(|handle| handle.is_focused(window)),
            "expected keyboard focus on {node}, focused node is {:?}",
            yard_shell::focused_node(window, cx)
        );
    });
}

#[gpui::test]
fn focus_actions_show_parts_and_restore_each_parts_last_focused_node(cx: &mut TestAppContext) {
    let app = large_app(cx, populated);
    let mut visual = app.visual(cx);
    for (action, part, child, toggle) in [
        (
            "yard::FocusPanel",
            PANEL,
            "output",
            Some("yard::TogglePanel"),
        ),
        (
            "yard::FocusSecondarySideBar",
            SECONDARY,
            "outline",
            Some("yard::ToggleSecondarySideBar"),
        ),
        (
            "yard::FocusPrimarySideBar",
            PRIMARY,
            "files",
            Some("yard::TogglePrimarySideBar"),
        ),
        ("yard::FocusEditorArea", EDITOR, "other-document", None),
    ] {
        if let Some(toggle) = toggle
            && !visual.update(|_, cx| is_hidden(cx, part))
        {
            dispatch(&mut visual, toggle);
            app.draw(cx);
        }
        dispatch(&mut visual, action);
        app.draw(cx);
        visual.update(|_, cx| assert!(!is_hidden(cx, part), "{part}"));
        assert_focus(&mut visual, part);

        focus(&mut visual, child);
        app.draw(cx);
        assert_focus(&mut visual, child);
        if let Some(toggle) = toggle {
            dispatch(&mut visual, toggle);
        } else {
            dispatch(&mut visual, "yard::FocusPanel");
        }
        app.draw(cx);
        dispatch(&mut visual, action);
        app.draw(cx);
        assert_focus(&mut visual, child);
    }
}

#[gpui::test]
fn empty_parts_refuse_focus_without_changing_visibility_or_focus(cx: &mut TestAppContext) {
    let app = large_app(cx, root);
    let mut visual = app.visual(cx);
    focus(&mut visual, "document");
    app.draw(cx);
    for (action, part) in [
        ("yard::FocusActivityBar", ACTIVITY),
        ("yard::FocusPrimarySideBar", PRIMARY),
        ("yard::FocusPanel", PANEL),
        ("yard::FocusSecondarySideBar", SECONDARY),
    ] {
        let hidden = visual.update(|_, cx| is_hidden(cx, part));
        dispatch(&mut visual, action);
        app.draw(cx);
        assert_focus(&mut visual, "document");
        visual.update(|_, cx| {
            assert_eq!(is_hidden(cx, part), hidden, "{part}");
            assert!(node_focus_handle(cx, part).is_none(), "{part}");
        });
    }
}

#[gpui::test]
fn toggling_a_focused_part_off_returns_focus_to_editor(cx: &mut TestAppContext) {
    let app = large_app(cx, populated);
    let mut visual = app.visual(cx);

    focus(&mut visual, "files");
    app.draw(cx);
    assert_focus(&mut visual, "files");
    dispatch(&mut visual, "yard::TogglePrimarySideBar");
    app.draw(cx);
    visual.update(|_, cx| assert!(is_hidden(cx, PRIMARY)));
    assert_focus(&mut visual, EDITOR);
}

#[gpui::test]
fn hide_action_on_a_focused_part_returns_focus_to_editor(cx: &mut TestAppContext) {
    let app = large_app(cx, populated);
    let mut visual = app.visual(cx);
    dispatch(&mut visual, "yard::TogglePanel");
    app.draw(cx);
    focus(&mut visual, PANEL);
    app.draw(cx);
    assert_focus(&mut visual, PANEL);
    dispatch(&mut visual, "yard::Hide");
    app.draw(cx);
    visual.update(|_, cx| assert!(is_hidden(cx, PANEL)));
    assert_focus(&mut visual, EDITOR);
}

#[gpui::test]
fn snapping_a_focused_part_closed_returns_focus_to_editor(cx: &mut TestAppContext) {
    let app = large_app(cx, populated);
    let mut visual = app.visual(cx);
    dispatch(&mut visual, "yard::ToggleSecondarySideBar");
    app.draw(cx);
    focus(&mut visual, "outline");
    app.draw(cx);
    assert_focus(&mut visual, "outline");
    let editor_width = bounds(&mut visual, EDITOR).size.width;
    let right = bounds(&mut visual, SECONDARY).right();
    let from = sash(&mut visual, SECONDARY);
    let to = point(right - px(8.), from.y);
    visual.simulate_mouse_move(from, None, Default::default());
    visual.simulate_mouse_down(from, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(to, MouseButton::Left, Default::default());
    app.draw(cx);
    let preview_editor_width = bounds(&mut visual, EDITOR).size.width;
    visual.update(|_, cx| {
        assert!(
            preview_editor_width > editor_width,
            "snap preview expands the editor from {editor_width:?}, got {preview_editor_width:?}"
        );
        assert!(!is_hidden(cx, SECONDARY), "preview has yet to commit");
    });
    visual.simulate_mouse_up(to, MouseButton::Left, Default::default());
    app.draw(cx);
    visual.update(|_, cx| assert!(is_hidden(cx, SECONDARY)));
    assert_eq!(
        bounds(&mut visual, EDITOR).size.width,
        preview_editor_width,
        "the held preview uses the committed snap geometry"
    );
    assert_focus(&mut visual, EDITOR);
}

#[gpui::test]
fn hiding_the_focused_part_with_an_empty_editor_returns_focus_to_the_shell(
    cx: &mut TestAppContext,
) {
    let app = large_app(cx, |cx, ext| {
        ext.register(cx, "probe.stop", &[], |node, _, _, cx| {
            cx.new(|_| TabStop(node.to_string())).into()
        });
        ext.place(cx, "files", "probe.stop", PRIMARY, "children");
    });
    let mut visual = app.visual(cx);
    let shell = visual.update(|window, cx| {
        assert!(node_bounds(cx, "app-root").is_none());
        assert!(yard_shell::focused_node(window, cx).is_none());
        window.focused(cx).expect("the shell initially owns focus")
    });
    focus(&mut visual, "files");
    app.draw(cx);
    assert_focus(&mut visual, "files");
    dispatch(&mut visual, "yard::TogglePrimarySideBar");
    app.draw(cx);
    visual.update(|window, cx| {
        assert!(is_hidden(cx, PRIMARY));
        assert_eq!(window.focused(cx), Some(shell));
    });
}

#[gpui::test]
fn switching_to_a_named_layout_that_hides_the_focused_part_focuses_the_editor(
    cx: &mut TestAppContext,
) {
    let app = large_app(cx, |cx, ext| {
        populated(cx, ext);
        ext.named_layout(cx, "probe.editor-only", |layout| {
            layout.set_hidden(PRIMARY, true)
        });
    });
    let mut visual = app.visual(cx);
    focus(&mut visual, "files");
    app.draw(cx);
    assert_focus(&mut visual, "files");
    visual.update(|window, cx| {
        cx.global::<Probe>()
            .0
            .clone()
            .show_layout(window, cx, "probe.editor-only");
        assert_eq!(yard_shell::shown_layout(cx, window), "probe.editor-only");
    });
    app.draw(cx);
    visual.update(|_, cx| assert!(is_hidden(cx, PRIMARY)));
    assert_focus(&mut visual, EDITOR);
}

fn panel_with_two_tabs(cx: &mut App, ext: &Extension) {
    populated(cx, ext);
    ext.place(cx, "problems", "probe.card", PANEL, "children");
}

fn assert_panel_selection(visual: &mut VisualTestContext, tab: &str) {
    visual.update(|_, cx| {
        assert_eq!(
            selected_tab(cx, PANEL).as_ref().map(|id| id.as_str()),
            Some(tab)
        );
    });
}

fn select_panel_tab_with_mouse(visual: &mut VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"));
    visual.simulate_click(bounds.center(), Default::default());
}

#[gpui::test]
fn focus_panel_reselects_the_remembered_tab_after_a_mouse_selection(cx: &mut TestAppContext) {
    let app = large_app(cx, panel_with_two_tabs);
    let mut visual = app.visual(cx);
    dispatch(&mut visual, "yard::TogglePanel");
    app.draw(cx);
    select_panel_tab_with_mouse(&mut visual, "TAB-output");
    app.draw(cx);
    focus(&mut visual, "output");
    app.draw(cx);
    assert_focus(&mut visual, "output");
    select_panel_tab_with_mouse(&mut visual, "TAB-problems");
    app.draw(cx);
    assert_panel_selection(&mut visual, "problems");

    dispatch(&mut visual, "yard::FocusPanel");
    app.draw(cx);
    assert_panel_selection(&mut visual, "output");
    assert_focus(&mut visual, "output");
}

#[gpui::test]
fn removing_a_remembered_panel_node_forgets_it_even_if_its_id_is_reused(cx: &mut TestAppContext) {
    let app = large_app(cx, panel_with_two_tabs);
    let mut visual = app.visual(cx);
    dispatch(&mut visual, "yard::TogglePanel");
    app.draw(cx);
    select_panel_tab_with_mouse(&mut visual, "TAB-output");
    app.draw(cx);
    focus(&mut visual, "output");
    app.draw(cx);
    assert_focus(&mut visual, "output");
    focus(&mut visual, "document");
    app.draw(cx);
    visual.update(|_, cx| cx.global::<Probe>().0.clone().remove(cx, "output"));
    app.draw(cx);
    assert_panel_selection(&mut visual, "problems");
    visual.update(|window, cx| {
        cx.global::<Probe>()
            .0
            .clone()
            .add(window, cx, "output", "probe.card", PANEL, "children");
    });
    app.draw(cx);
    assert_panel_selection(&mut visual, "problems");
    assert_focus(&mut visual, "document");

    dispatch(&mut visual, "yard::FocusPanel");
    app.draw(cx);
    assert_panel_selection(&mut visual, "problems");
    visual.update(|window, cx| {
        assert!(
            [PANEL, "problems"]
                .iter()
                .any(|node| node_focus_handle(cx, node)
                    .is_some_and(|handle| handle.is_focused(window))),
            "focus should go to the panel or its selected tab, got {:?}",
            yard_shell::focused_node(window, cx)
        );
    });
    // Make the replacement visible without giving its content keyboard focus.
    // This also catches stale memory in implementations that only restore visible tabs.
    focus(&mut visual, "document");
    app.draw(cx);
    select_panel_tab_with_mouse(&mut visual, "TAB-output");
    app.draw(cx);
    assert_panel_selection(&mut visual, "output");
    visual.update(|window, cx| {
        assert!(!node_focus_handle(cx, "output").unwrap().is_focused(window));
    });
    focus(&mut visual, "document");
    app.draw(cx);
    dispatch(&mut visual, "yard::FocusPanel");
    app.draw(cx);
    assert_focus(&mut visual, PANEL);
}

#[gpui::test]
fn f6_cycles_in_both_directions_and_skips_hidden_and_empty_parts(cx: &mut TestAppContext) {
    let app = large_app(cx, populated);
    let mut visual = app.visual(cx);
    dispatch(&mut visual, "yard::TogglePanel");
    dispatch(&mut visual, "yard::ToggleSecondarySideBar");
    app.draw(cx);
    focus(&mut visual, "files");
    app.draw(cx);

    for (key, sequence) in [
        ("f6", [EDITOR, PANEL, SECONDARY, PRIMARY]),
        ("shift-f6", [SECONDARY, PANEL, EDITOR, PRIMARY]),
    ] {
        for part in sequence {
            press_key(&mut visual, key);
            app.draw(cx);
            assert_focus(&mut visual, if part == PRIMARY { "files" } else { part });
        }
    }

    dispatch(&mut visual, "yard::TogglePanel");
    visual.update(|_, cx| cx.global::<Probe>().0.clone().remove(cx, "outline"));
    app.draw(cx);
    visual.update(|_, cx| {
        assert!(
            is_hidden(cx, PANEL),
            "panel still has content but is hidden"
        );
        assert!(!is_hidden(cx, SECONDARY), "secondary is shown but empty");
        assert!(!is_hidden(cx, ACTIVITY), "activity is shown but empty");
    });
    for key in ["f6", "shift-f6"] {
        for node in [EDITOR, "files"] {
            press_key(&mut visual, key);
            app.draw(cx);
            assert_focus(&mut visual, node);
        }
    }
}

struct BarTabStop(String);

impl Render for BarTabStop {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let handle = yard_shell::focus_handle(cx, &self.0)
            .expect("bar item focus handle")
            .tab_index(0)
            .tab_stop(true);
        div()
            .id("workbench-bar-tab-stop")
            .role(Role::Button)
            .track_focus(&handle)
            .w(px(60.))
            .h(px(20.))
            .child(self.0.clone())
    }
}

fn bars_with_tab_stops(cx: &mut App, ext: &Extension) {
    with_bars(cx, ext);
    ext.register(cx, "probe.bar-tab-stop", &[], |node, _, _, cx| {
        cx.new(|_| BarTabStop(node.to_string())).into()
    });
    ext.place(cx, "title-stop", "probe.bar-tab-stop", TITLE, "left");
    ext.place(cx, "status-stop", "probe.bar-tab-stop", STATUS, "right");
}

fn assert_f6_ring(
    cx: &mut TestAppContext,
    app: &TestApp,
    visual: &mut VisualTestContext,
    order: &[&str],
) {
    focus(visual, order[0]);
    app.draw(cx);
    for (key, step) in [("f6", 1), ("shift-f6", order.len() - 1)] {
        let mut index = 0;
        for _ in order {
            index = (index + step) % order.len();
            let expected = order[index];
            press_key(visual, key);
            app.draw(cx);
            assert_focus(visual, expected);
        }
    }
}

fn assert_f6_order_with_keyboard_reachable_bars(cx: &mut TestAppContext, arrangement: Arrangement) {
    let app = builder(bars_with_tab_stops)
        .application(yard::startup::application().workbench_with(arrangement))
        .boot(cx);
    resize(app.window().into(), cx, 1200., 900.);
    let mut visual = app.visual(cx);
    show_panel_and_secondary(&mut visual);
    app.draw(cx);
    // #45 owns Activity Bar content. #44 reserves the stop and skips it while empty.
    visual.update(|_, cx| assert!(node_bounds(cx, ACTIVITY).is_none()));
    assert_f6_ring(
        cx,
        &app,
        &mut visual,
        &[
            EDITOR,
            PANEL,
            SECONDARY,
            "status-stop",
            "title-stop",
            PRIMARY,
        ],
    );
}

#[gpui::test]
fn f6_includes_keyboard_reachable_bars_in_the_default_arrangement(cx: &mut TestAppContext) {
    assert_f6_order_with_keyboard_reachable_bars(cx, Arrangement::default());
}

#[gpui::test]
fn f6_keeps_the_same_order_with_an_inset_title(cx: &mut TestAppContext) {
    assert_f6_order_with_keyboard_reachable_bars(
        cx,
        Arrangement::default().title_bar(BarSpan::both(Span::Inset)),
    );
}

#[gpui::test]
fn blank_chrome_leaves_keyboard_focus_in_the_editor(cx: &mut TestAppContext) {
    let mut focus_changes = Vec::new();
    for arrangement in [
        Arrangement::default(),
        Arrangement::default().title_bar(BarSpan::both(Span::Inset)),
    ] {
        let mut cx = cx.new_app();
        let app = builder(bars_with_tab_stops)
            .application(yard::startup::application().workbench_with(arrangement))
            .boot(&mut cx);
        resize(app.window().into(), &mut cx, 1200., 900.);
        let mut visual = app.visual(&cx);
        show_panel_and_secondary(&mut visual);
        app.draw(&mut cx);
        for (bar, offset, items) in [
            (TITLE, px(-100.), &["title-item", "title-stop"][..]),
            (
                STATUS,
                px(0.),
                &["status-left", "status-right", "status-stop"][..],
            ),
        ] {
            focus(&mut visual, EDITOR);
            app.draw(&mut cx);
            assert_focus(&mut visual, EDITOR);
            let band = bounds(&mut visual, bar);
            let blank = point(band.center().x + offset, band.center().y);
            assert!(band.contains(&blank));
            for item in items {
                assert!(!bounds(&mut visual, item).contains(&blank), "{item}");
            }
            visual.simulate_click(blank, Default::default());
            app.draw(&mut cx);
            visual.update(|window, cx| {
                if !node_focus_handle(cx, EDITOR).unwrap().is_focused(window) {
                    focus_changes.push((arrangement, bar, yard_shell::focused_node(window, cx)));
                }
            });
        }
    }
    assert!(
        focus_changes.is_empty(),
        "blank chrome moved editor focus: {focus_changes:?}"
    );
}

fn assert_blank_press_focuses_shell_without_workbench(cx: &mut TestAppContext, bar: &str) {
    let app = TestApp::builder()
        .extension("probe", |cx, ext| {
            root(cx, ext);
            ext.register(cx, "probe.bar-tab-stop", &[], |node, _, _, cx| {
                cx.new(|_| BarTabStop(node.to_string())).into()
            });
            ext.place(cx, "title-item", "probe.bar-tab-stop", TITLE, "center");
            ext.place(cx, "status-item", "probe.bar-tab-stop", STATUS, "right");
        })
        .boot(cx);
    resize(app.window().into(), cx, 1200., 900.);
    let mut visual = app.visual(cx);
    let shell = visual.update(|window, cx| {
        assert!(node_bounds(cx, FRAME).is_none());
        assert!(yard_shell::focused_node(window, cx).is_none());
        window.focused(cx).expect("the shell initially owns focus")
    });
    focus(&mut visual, "document");
    app.draw(cx);
    assert_focus(&mut visual, "document");

    let band = bounds(&mut visual, bar);
    let (offset, item) = if bar == TITLE {
        (px(-100.), "title-item")
    } else {
        (px(0.), "status-item")
    };
    let blank = point(band.center().x + offset, band.center().y);
    assert!(band.contains(&blank) && !bounds(&mut visual, item).contains(&blank));
    visual.simulate_mouse_down(blank, MouseButton::Left, Default::default());
    visual.update(|window, cx| {
        assert_eq!(
            window.focused(cx),
            Some(shell),
            "blank {bar} press should focus the shell, focused node is {:?}",
            yard_shell::focused_node(window, cx)
        );
    });
}

#[gpui::test]
fn blank_title_press_focuses_the_shell_without_workbench(cx: &mut TestAppContext) {
    assert_blank_press_focuses_shell_without_workbench(cx, TITLE);
}

#[gpui::test]
fn blank_status_press_focuses_the_shell_without_workbench(cx: &mut TestAppContext) {
    assert_blank_press_focuses_shell_without_workbench(cx, STATUS);
}

#[gpui::test]
fn f6_skips_bars_with_only_display_content_and_bars_without_contributions(cx: &mut TestAppContext) {
    let app = builder(with_bars)
        .application(
            yard::startup::application()
                .workbench_with(Arrangement::default().title_bar(BarSpan::both(Span::Inset))),
        )
        .boot(cx);
    resize(app.window().into(), cx, 1200., 900.);
    let mut visual = app.visual(cx);
    show_panel_and_secondary(&mut visual);
    app.draw(cx);
    let parts = [EDITOR, PANEL, SECONDARY, PRIMARY];
    assert!(bounds(&mut visual, TITLE).size.height > px(0.));
    assert!(bounds(&mut visual, STATUS).size.height > px(0.));
    assert_f6_ring(cx, &app, &mut visual, &parts);

    visual.update(|_, cx| {
        let probe = cx.global::<Probe>().0.clone();
        for id in ["title-item", "status-left", "status-right"] {
            probe.remove(cx, id);
        }
    });
    app.draw(cx);
    assert!(bounds(&mut visual, TITLE).size.height > px(0.));
    visual.update(|_, cx| {
        assert!(node_bounds(cx, STATUS).is_none_or(|bar| bar.size.height == px(0.)));
    });
    assert_f6_ring(cx, &app, &mut visual, &parts);
}

struct Trap(FocusHandle);

impl EventEmitter<DismissEvent> for Trap {}
impl ModalView for Trap {}

impl Focusable for Trap {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.0.clone()
    }
}

impl Render for Trap {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Modal::new("workbench-focus-trap").track_focus(&self.0)
    }
}

fn assert_overlay_keeps_focus(
    app: &TestApp,
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
) {
    let trapped = visual.update(|window, cx| {
        assert!(has_modal(window, cx));
        assert!(yard_shell::focused_node(window, cx).is_none());
        window.focused(cx).expect("overlay has focus")
    });
    for key in ["f6", "shift-f6"] {
        press_key(visual, key);
        app.draw(cx);
        visual.update(|window, cx| {
            assert!(has_modal(window, cx), "{key} keeps the overlay open");
            assert_eq!(window.focused(cx), Some(trapped.clone()), "{key}");
        });
    }
    press_key(visual, "escape");
    app.draw(cx);
    visual.update(|window, cx| assert!(!has_modal(window, cx)));
    assert_focus(visual, "files");
}

#[gpui::test]
fn f6_does_nothing_while_a_modal_or_the_palette_owns_focus(cx: &mut TestAppContext) {
    let app = builder(populated)
        .extension("command_palette", command_palette::init)
        .boot(cx);
    let mut visual = app.visual(cx);
    resize(app.window().into(), cx, 1200., 900.);
    focus(&mut visual, "files");
    app.draw(cx);
    visual.update(|window, cx| {
        let probe = cx.global::<Probe>().0.clone();
        probe.toggle_modal(window, cx, |_, cx| Trap(cx.focus_handle()));
    });
    app.draw(cx);
    assert_overlay_keeps_focus(&app, cx, &mut visual);

    focus(&mut visual, "files");
    app.draw(cx);
    dispatch(&mut visual, "command_palette::Toggle");
    app.draw(cx);
    assert_overlay_keeps_focus(&app, cx, &mut visual);

    // Verify the same keys can move focus once the overlays release it.
    for (key, part) in [("f6", EDITOR), ("shift-f6", "files")] {
        press_key(&mut visual, key);
        app.draw(cx);
        assert_focus(&mut visual, part);
    }
}

struct Controls;

impl Render for Controls {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(
            Toolbar::new("part-controls")
                .child(Button::new("first", "First").on_click(|_, _| {}))
                .child(Button::new("second", "Second").on_click(|_, _| {})),
        )
    }
}

#[gpui::test]
fn tab_and_toolbar_arrows_stay_inside_the_part(cx: &mut TestAppContext) {
    let app = large_app(cx, |cx, ext| {
        root(cx, ext);
        ext.register(cx, "probe.controls", &[], |_, _, _, cx| {
            cx.new(|_| Controls).into()
        });
        ext.place(cx, "controls", "probe.controls", PRIMARY, "children");
    });
    let mut visual = app.visual(cx);
    focus(&mut visual, "controls");
    app.draw(cx);

    let focus_in_controls = |visual: &mut VisualTestContext| {
        visual.update(|window, cx| {
            let handle = window.focused(cx).expect("keyboard focus");
            assert!(
                node_focus_handle(cx, "controls")
                    .unwrap()
                    .contains_focused(window, cx)
            );
            handle
        })
    };
    let start = focus_in_controls(&mut visual);
    press_key(&mut visual, "tab");
    app.draw(cx);
    let first = focus_in_controls(&mut visual);
    assert_ne!(start, first);

    press_key(&mut visual, "right");
    app.draw(cx);
    let second = focus_in_controls(&mut visual);
    assert_ne!(first, second);

    press_key(&mut visual, "left");
    app.draw(cx);
    assert_eq!(focus_in_controls(&mut visual), first);
    press_key(&mut visual, "tab");
    app.draw(cx);
    assert_eq!(focus_in_controls(&mut visual), second);
}

struct TabStop(String);

impl Render for TabStop {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let handle = yard_shell::focus_handle(cx, &self.0)
            .expect("node focus handle")
            .tab_index(0)
            .tab_stop(true);
        div()
            .id("review-tab-stop")
            .role(Role::Button)
            .track_focus(&handle)
            .size_full()
    }
}

fn traversal_regions(cx: &mut App, ext: &Extension) {
    cx.set_global(Probe(ext.clone()));
    ext.register(cx, "probe.stop", &[], |node, _, _, cx| {
        cx.new(|_| TabStop(node.to_string())).into()
    });
    ext.place_root(cx, "app-root", "yard.row");
    for (id, parent, slot) in [
        ("editor-first", "app-root", "children"),
        ("editor-last", "app-root", "children"),
        ("side-stop", PRIMARY, "children"),
        ("title-stop", "title_bar", "left"),
        ("status-stop", "status_bar", "left"),
    ] {
        ext.place(cx, id, "probe.stop", parent, slot);
    }
}

#[gpui::test]
fn tab_and_shift_tab_wrap_at_both_edges_of_the_editor_part(cx: &mut TestAppContext) {
    let app = large_app(cx, traversal_regions);
    let mut visual = app.visual(cx);
    focus(&mut visual, "side-stop");
    app.draw(cx);
    assert_focus(&mut visual, "side-stop");
    let mut failures = Vec::new();
    for (start, key, expected) in [
        ("editor-first", "tab", "editor-last"),
        ("editor-last", "tab", "editor-first"),
        ("editor-last", "shift-tab", "editor-first"),
        ("editor-first", "shift-tab", "editor-last"),
    ] {
        focus(&mut visual, start);
        app.draw(cx);
        assert_focus(&mut visual, start);
        press_key(&mut visual, key);
        app.draw(cx);
        let actual = visual
            .update(|window, cx| yard_shell::focused_node(window, cx).map(|node| node.to_string()));
        if actual.as_deref() != Some(expected) {
            failures.push((start, key, expected, actual));
        }
    }
    assert!(failures.is_empty(), "incorrect Tab traversal: {failures:?}");
}

#[gpui::test]
fn shell_direction_actions_move_between_editor_nodes_and_stop_at_the_part_edge(
    cx: &mut TestAppContext,
) {
    let app = large_app(cx, traversal_regions);
    let mut visual = app.visual(cx);
    focus(&mut visual, "editor-first");
    app.draw(cx);
    for (action, expected) in [
        ("yard::FocusLeft", "editor-first"),
        ("yard::FocusRight", "editor-last"),
        ("yard::FocusRight", "editor-last"),
        ("yard::FocusLeft", "editor-first"),
    ] {
        dispatch(&mut visual, action);
        app.draw(cx);
        assert_focus(&mut visual, expected);
    }
}

#[gpui::test]
fn tab_traversal_from_title_and_status_starts_in_shell_drawing_order(cx: &mut TestAppContext) {
    let app = large_app(cx, traversal_regions);
    let mut visual = app.visual(cx);
    // This layout leaves the editor as the only populated part in the body.
    dispatch(&mut visual, "yard::TogglePrimarySideBar");
    app.draw(cx);
    for (start, key, expected) in [
        ("title-stop", "tab", "editor-first"),
        ("status-stop", "shift-tab", "editor-last"),
    ] {
        focus(&mut visual, start);
        app.draw(cx);
        assert_focus(&mut visual, start);
        press_key(&mut visual, key);
        app.draw(cx);
        assert_focus(&mut visual, expected);
    }
}

fn assert_focus_action_bindings(app: &TestApp, cx: &TestAppContext, opted_in: bool) {
    app.visual(cx).update(|window, cx| {
        let actions = window.available_actions(cx);
        let keymap = cx.key_bindings();
        let keymap = keymap.borrow();
        for (name, _, key) in FOCUS_ACTIONS {
            // The palette enumerates these same window-scoped handlers.
            assert_eq!(
                actions.iter().any(|action| action.name() == name),
                opted_in,
                "{name}"
            );
            let bindings: Vec<_> = keymap
                .bindings()
                .filter(|binding| binding.action().name() == name)
                .map(|binding| {
                    let os = cx.platform_info().os;
                    binding
                        .keystrokes()
                        .iter()
                        .map(|key| key.unparse(os))
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .collect();
            let expected: Vec<_> = key.into_iter().filter(|_| opted_in).collect();
            assert_eq!(bindings, expected, "{name}");
        }
    });
}

#[gpui::test]
fn focus_actions_have_no_handlers_keys_or_palette_entries_without_opt_in(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .extension("probe", root)
        .extension("command_palette", command_palette::init)
        .boot(cx);
    assert_focus_action_bindings(&app, cx, false);
}

#[gpui::test]
fn the_workbench_registers_focus_actions_and_only_f6_and_shift_f6_as_shortcuts(
    cx: &mut TestAppContext,
) {
    let app = builder(root).boot(cx);
    assert_focus_action_bindings(&app, cx, true);
}

#[gpui::test]
fn the_palette_translates_all_seven_focus_actions(cx: &mut TestAppContext) {
    capture_trace(|trace| {
        let app = builder(root)
            .extension("command_palette", command_palette::init)
            .boot(cx);
        let mut visual = app.visual(cx);
        let mut labels = Vec::new();
        for locale in ["en", "vi"] {
            app.write_settings(cx, json!({"language":{"locale":locale}}));
            app.draw(cx);
            cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_ref(), locale));
            let mark = trace.lines().len();
            dispatch(&mut visual, "command_palette::Toggle");
            app.draw(cx);
            visual.update(|window, cx| assert!(has_modal(window, cx)));
            let keys: Vec<_> = trace
                .lines()
                .into_iter()
                .skip(mark)
                .filter(|line| {
                    line.message == "translated"
                        && line.fields.get("locale").map(String::as_str) == Some(locale)
                })
                .filter_map(|line| line.fields.get("key").cloned())
                .collect();

            if locale == "en" {
                labels = cx.read(|cx| {
                    FOCUS_ACTIONS
                        .map(|(action, part, _)| {
                            keys.iter()
                                .find_map(|key| {
                                    let label = yard_i18n::t(cx, key);
                                    let normalized: String = label
                                        .chars()
                                        .filter(char::is_ascii_alphanumeric)
                                        .flat_map(char::to_lowercase)
                                        .collect();
                                    (normalized.contains("focus") && normalized.contains(part))
                                        .then(|| (key.clone(), label))
                                })
                                .unwrap_or_else(|| {
                                    panic!("no English palette translation for {action}")
                                })
                        })
                        .into_iter()
                        .collect()
                });
                assert_eq!(
                    labels
                        .iter()
                        .map(|(key, _)| key)
                        .collect::<std::collections::BTreeSet<_>>()
                        .len(),
                    FOCUS_ACTIONS.len()
                );
            } else {
                cx.read(|cx| {
                    for (key, english) in &labels {
                        assert!(
                            keys.contains(key),
                            "Vietnamese palette did not look up {key}"
                        );
                        let translated = yard_i18n::t(cx, key);
                        assert_ne!(&translated, english, "{key} falls back to English");
                        assert_ne!(translated.as_ref(), key.as_str(), "{key} is untranslated");
                    }
                });
            }

            press_key(&mut visual, "escape");
            app.draw(cx);
            visual.update(|window, cx| assert!(!has_modal(window, cx)));
        }
    });
}
