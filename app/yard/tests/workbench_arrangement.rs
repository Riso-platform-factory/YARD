mod workbench_support;

use gpui::{
    App, AppContext, Background, Bounds, Global, InteractiveElement, IntoElement, ParentElement,
    Pixels, Render, Role, StatefulInteractiveElement, Styled, TestAppContext, VisualTestContext,
    canvas, div, point, px, rgb,
};
use std::{cell::Cell, rc::Rc};
use workbench_support::*;
use yard_app::{
    Application, Arrangement, BarSpan,
    Span::{Full, Inset},
};
use yard_shell::{Extension, inspect, is_hidden, node_bounds, node_focus_handle};
use yard_test::{TestApp, press_key};

fn with_two_tabs_per_flank(cx: &mut App, ext: &Extension) {
    root(cx, ext);
    title_and_status_items(cx, ext);
    // Keep both tabs visible even when a flank reserves caption controls.
    for (id, parent) in [
        ("a", PRIMARY),
        ("b", PRIMARY),
        ("c", SECONDARY),
        ("d", SECONDARY),
        ("output", PANEL),
    ] {
        ext.place(cx, id, "probe.card", parent, "children");
    }
}

fn boot(cx: &mut TestAppContext, arrangement: Arrangement) -> TestApp {
    let app = TestApp::builder()
        .application(yard::startup::application().workbench_with(arrangement))
        .extension("probe", with_bars)
        .boot(cx);
    resize(app.window().into(), cx, 1200., 900.);
    app
}

fn show_all(app: &TestApp, cx: &mut TestAppContext) -> VisualTestContext {
    let mut visual = app.visual(cx);
    show_panel_and_secondary(&mut visual);
    app.draw(cx);
    visual
}

#[gpui::test]
fn each_title_span_meets_the_flanks_and_their_tab_bars(cx: &mut TestAppContext) {
    check_title_span(cx, Inset, Inset);
}

#[gpui::test]
fn a_one_sided_inset_keeps_the_full_sides_tab_bar_below_the_title(cx: &mut TestAppContext) {
    for (left, right) in [(Inset, Full), (Full, Inset)] {
        check_title_span(&mut cx.new_app(), left, right);
    }
}

fn check_title_span(context: &mut TestAppContext, left: yard_app::Span, right: yard_app::Span) {
    // Position: each inset tab bar fills its flank beside the title.
    // The default and the Full side of a mixed arrangement keep their original bounds.
    let app = builder(with_two_tabs_per_flank)
        .application(
            yard::startup::application()
                .workbench_with(Arrangement::default().title_bar(BarSpan::new(left, right))),
        )
        .boot(context);
    resize(app.window().into(), context, 1200., 900.);
    let mut visual = show_all(&app, context);
    let font = context.read(yard_ui::ui_font_size);
    let (x0, y0, x1, y1) = (px(0.), px(0.), px(1200.), px(900.));
    let title_bottom = px(if cfg!(windows) { 32. } else { 34. });
    let status_top = y1 - px(28.);
    let panel_top = status_top - font * 12.;
    let primary_end = font * 16.;
    let secondary_start = x1 - font * 16.;
    let (title_left, primary_top) = match left {
        Full => (x0, title_bottom),
        Inset => (primary_end, y0),
    };
    let (title_right, secondary_top) = match right {
        Full => (x1, title_bottom),
        Inset => (secondary_start, y0),
    };
    for (id, expected) in [
        (TITLE, frame_rect(title_left, y0, title_right, title_bottom)),
        (
            PRIMARY,
            frame_rect(x0, primary_top, primary_end, status_top),
        ),
        (
            SECONDARY,
            frame_rect(secondary_start, secondary_top, x1, status_top),
        ),
        (
            CENTER,
            frame_rect(primary_end, title_bottom, secondary_start, status_top),
        ),
        (
            EDITOR,
            frame_rect(primary_end, title_bottom, secondary_start, panel_top),
        ),
        (
            PANEL,
            frame_rect(primary_end, panel_top, secondary_start, status_top),
        ),
        (STATUS, frame_rect(x0, status_top, x1, y1)),
    ] {
        assert_eq!(
            bounds(&mut visual, id),
            expected,
            "{id} with {left:?}/{right:?}"
        );
    }
    let title = bounds(&mut visual, TITLE);
    let natural_height = context.read(yard_ui::tab_bar_height);
    let mut flanks = [
        (
            left,
            PRIMARY,
            "TABBAR-yard-primary-side-bar",
            "TAB-a",
            "TAB-b",
            "a",
        ),
        (
            right,
            SECONDARY,
            "TABBAR-yard-secondary-side-bar",
            "TAB-c",
            "TAB-d",
            "c",
        ),
    ];
    flanks.sort_by_key(|(span, ..)| *span == Inset);
    for (span, flank, blank, first, second, content) in flanks {
        let primary = flank == PRIMARY;
        let flank = bounds(&mut visual, flank);
        let inner_left = flank.left() + if primary { px(0.) } else { px(1.) };
        let inner_right = flank.right() - if primary { px(1.) } else { px(0.) };
        let blank = visual.debug_bounds(blank).expect(blank);
        let first = visual.debug_bounds(first).expect(first);
        let second = visual.debug_bounds(second).expect(second);
        let content = bounds(&mut visual, content);
        let near = |actual: Pixels, expected: Pixels, edge: &str| {
            assert!(
                (actual - expected).abs() <= px(0.5),
                "{edge} with {left:?}/{right:?} on {span:?} flank: {actual:?}, expected {expected:?}"
            );
        };
        near(
            content.top(),
            blank.bottom(),
            "content starts after the bar",
        );
        if span == Inset {
            near(blank.top(), y0, "tab bar starts at the window top");
            near(
                blank.bottom(),
                title.bottom(),
                "tab bar bottom aligns with title",
            );
            assert!(blank.size.height + px(0.5) >= title.size.height);
            let [left_controls, right_controls] =
                visual.update(|window, cx| yard_ui::caption_footprint(window, cx));
            near(
                first.left(),
                inner_left + if primary { left_controls } else { px(0.) },
                "bar starts at flank edge with caption clearance",
            );
            near(
                blank.right(),
                inner_right - if primary { px(0.) } else { right_controls },
                "bar ends at flank edge with caption clearance",
            );
            near(first.right(), second.left(), "tabs meet");
            near(
                second.right(),
                blank.left(),
                "blank space follows the last tab",
            );
            assert!(flank.contains(&first.center()) && flank.contains(&second.center()));
        } else {
            near(
                blank.top(),
                title.bottom(),
                "Full tab bar starts below the title",
            );
            near(
                blank.size.height,
                natural_height,
                "Full tab bar keeps its height",
            );
            near(
                first.left(),
                inner_left,
                "Full tab bar starts at the flank edge",
            );
            near(
                blank.right(),
                inner_right,
                "Full tab bar ends at the flank edge",
            );
        }
    }
}

#[gpui::test]
fn an_inset_title_reaches_each_hidden_or_empty_flank_edge(cx: &mut TestAppContext) {
    // Hidden or empty flanks: the inset title reclaims their space.
    for (flank, toggle, contribution) in [
        (PRIMARY, "yard::TogglePrimarySideBar", "files"),
        (SECONDARY, "yard::ToggleSecondarySideBar", "outline"),
    ] {
        let mut cx = cx.new_app();
        let app = boot(
            &mut cx,
            Arrangement::default().title_bar(BarSpan::both(Inset)),
        );
        let mut visual = show_all(&app, &mut cx);
        let primary = bounds(&mut visual, PRIMARY);
        let secondary = bounds(&mut visual, SECONDARY);
        let title = bounds(&mut visual, TITLE);
        assert_eq!(
            (title.left(), title.right()),
            (primary.right(), secondary.left())
        );
        let (left, right) = if flank == PRIMARY {
            (primary.left(), secondary.left())
        } else {
            (primary.right(), secondary.right())
        };

        dispatch(&mut visual, toggle);
        app.draw(&mut cx);
        visual.update(|_, cx| assert!(is_hidden(cx, flank)));
        let hidden = bounds(&mut visual, TITLE);
        assert_eq!(
            (hidden.left(), hidden.right()),
            (left, right),
            "hidden {flank}"
        );

        dispatch(&mut visual, toggle);
        visual.update(|_, cx| cx.global::<Probe>().0.clone().remove(cx, contribution));
        app.draw(&mut cx);
        visual.update(|_, cx| {
            assert!(!is_hidden(cx, flank));
            assert!(node_bounds(cx, flank).is_none());
        });
        let empty = bounds(&mut visual, TITLE);
        assert_eq!(
            (empty.left(), empty.right()),
            (left, right),
            "empty {flank}"
        );
    }
}

#[gpui::test]
fn clicking_the_blank_tab_bar_does_not_click_the_flank_content(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .application(
            yard::startup::application()
                .workbench_with(Arrangement::default().title_bar(BarSpan::new(Full, Inset))),
        )
        .extension("probe", status_overflow)
        .boot(cx);
    resize(app.window().into(), cx, 1200., 900.);
    let mut visual = app.visual(cx);
    dispatch(&mut visual, "yard::ToggleSecondarySideBar");
    app.draw(cx);
    // Blank space is title area and does not deliver clicks to the view below.
    let title = bounds(&mut visual, TITLE);
    let content = bounds(&mut visual, "flank-content");
    let blank = visual
        .debug_bounds("TABBAR-yard-secondary-side-bar")
        .unwrap();
    let cursor = point(blank.left() + px(4.), title.center().y);
    assert!(blank.contains(&cursor), "blank tab bar beside the title");
    let clicks = |visual: &mut VisualTestContext| {
        visual.update(|_, cx| cx.global::<StatusOverflowProbe>().flank_clicks.get())
    };
    visual.simulate_click(cursor, Default::default());
    assert_eq!(clicks(&mut visual), 0);
    visual.simulate_click(content.center(), Default::default());
    assert_eq!(clicks(&mut visual), 1);
}

#[gpui::test]
fn the_inset_tab_row_and_the_sash_below_it_receive_pointer_input(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .application(
            yard::startup::application()
                .workbench_with(Arrangement::default().title_bar(BarSpan::new(Inset, Full))),
        )
        .extension("probe", |cx, ext| {
            with_bars(cx, ext);
            ext.place(cx, "x", "probe.card", PRIMARY, "children");
        })
        .boot(cx);
    resize(app.window().into(), cx, 1200., 900.);
    let mut visual = app.visual(cx);
    // A tab beside the title is still selectable, and the sash below still resizes.
    let title = bounds(&mut visual, TITLE);
    let primary = bounds(&mut visual, PRIMARY);
    let tab = visual.debug_bounds("TAB-x").expect("second primary tab");
    let near_top = point(tab.center().x, title.center().y);
    assert!(
        tab.contains(&near_top),
        "tab {tab:?} beside title {title:?}"
    );
    assert_ne!(
        visual
            .update(|_, cx| yard_shell::selected_tab(cx, PRIMARY))
            .unwrap()
            .as_str(),
        "x"
    );
    visual.simulate_click(near_top, Default::default());
    app.draw(cx);
    assert_eq!(
        visual
            .update(|_, cx| yard_shell::selected_tab(cx, PRIMARY))
            .unwrap()
            .as_str(),
        "x"
    );

    let from = point(primary.right(), title.bottom() + px(1.));
    drag(&mut visual, from, point(from.x + px(40.), from.y));
    app.draw(cx);
    assert_eq!(
        bounds(&mut visual, PRIMARY).right(),
        primary.right() + px(40.)
    );
}

#[gpui::test]
fn a_narrow_window_puts_an_inset_tab_bar_back_below_the_full_title(cx: &mut TestAppContext) {
    // Narrow fallback: the inset side becomes Full while the window is too narrow.
    let app = builder(with_bars)
        .application(
            yard::startup::application()
                .workbench_with(Arrangement::default().title_bar(BarSpan::new(Inset, Full))),
        )
        .settings(serde_json::json!({"theme": {"ui_font_size": 60}}))
        .boot(cx);
    let mut visual = app.visual(cx);
    resize(app.window().into(), cx, 1800., 900.);
    assert!(bounds(&mut visual, TITLE).left() > px(0.));

    resize(app.window().into(), cx, 500., 900.);
    let title = bounds(&mut visual, TITLE);
    let flank = bounds(&mut visual, PRIMARY);
    let tabs = visual.debug_bounds("TABBAR-yard-primary-side-bar").unwrap();
    assert_eq!((title.left(), title.right()), (px(0.), px(500.)));
    assert_eq!(flank.top(), title.bottom());
    assert_eq!(tabs.top(), title.bottom());

    resize(app.window().into(), cx, 1800., 900.);
    assert!(bounds(&mut visual, TITLE).left() > px(0.));
}

#[gpui::test]
fn explicit_default_keeps_the_original_anchor_bounds(cx: &mut TestAppContext) {
    // Default arrangement: both the title and the tab bars keep their original bounds.
    check_title_span(&mut cx.new_app(), Full, Full);
    let application = yard::startup::application().workbench_with(Arrangement::default());
    let _: &Option<Arrangement> = &application.workbench;
    assert!(application.workbench.is_some());
    let disabled = Application {
        workbench: None,
        ..application
    };
    assert!(disabled.workbench.is_none());
    let app = boot(cx, Arrangement::default());
    assert_default_geometry(&mut show_all(&app, cx), cx.read(yard_ui::ui_font_size));
}

#[gpui::test]
fn status_bar_cuts_each_flank_at_the_configured_edge(cx: &mut TestAppContext) {
    for (left, right) in [(Full, Full), (Inset, Inset), (Full, Inset), (Inset, Full)] {
        let mut context = cx.new_app();
        let app = boot(
            &mut context,
            Arrangement::default().status_bar(BarSpan::new(left, right)),
        );
        let mut visual = show_all(&app, &mut context);
        let font = context.read(yard_ui::ui_font_size);
        let top = bounds(&mut visual, TITLE).bottom();
        let (x0, x1, y1) = (px(0.), px(1200.), px(900.));
        let status_top = y1 - px(28.);
        let panel_top = status_top - font * 12.;
        let primary_right = x0 + font * 16.;
        let secondary_left = x1 - font * 16.;
        let (bar_left, primary_bottom) = match left {
            Full => (x0, status_top),
            Inset => (primary_right, y1),
        };
        let (bar_right, secondary_bottom) = match right {
            Full => (x1, status_top),
            Inset => (secondary_left, y1),
        };
        for (id, expected) in [
            (PRIMARY, frame_rect(x0, top, primary_right, primary_bottom)),
            (
                SECONDARY,
                frame_rect(secondary_left, top, x1, secondary_bottom),
            ),
            (
                CENTER,
                frame_rect(primary_right, top, secondary_left, status_top),
            ),
            (
                EDITOR,
                frame_rect(primary_right, top, secondary_left, panel_top),
            ),
            (
                PANEL,
                frame_rect(primary_right, panel_top, secondary_left, status_top),
            ),
            (STATUS, frame_rect(bar_left, status_top, bar_right, y1)),
        ] {
            assert_eq!(
                bounds(&mut visual, id),
                expected,
                "{id} with {left:?}/{right:?} status"
            );
        }
        let status = bounds(&mut visual, STATUS);
        for item in ["status-left", "status-right"] {
            assert!(
                status.contains(&bounds(&mut visual, item).center()),
                "{item}"
            );
        }
    }
}

#[gpui::test]
fn panel_cuts_each_flank_at_the_configured_edge(cx: &mut TestAppContext) {
    for (left, right) in [(Full, Full), (Inset, Inset), (Full, Inset), (Inset, Full)] {
        let mut context = cx.new_app();
        let app = boot(
            &mut context,
            Arrangement::default()
                .status_bar(BarSpan::both(Full))
                .panel(BarSpan::new(left, right)),
        );
        let mut visual = show_all(&app, &mut context);
        let font = context.read(yard_ui::ui_font_size);
        let top = bounds(&mut visual, TITLE).bottom();
        let (x0, x1, y1) = (px(0.), px(1200.), px(900.));
        let status_top = y1 - px(28.);
        let panel_top = status_top - font * 12.;
        let primary_right = x0 + font * 16.;
        let secondary_left = x1 - font * 16.;
        let (panel_left, primary_bottom) = match left {
            Full => (x0, panel_top),
            Inset => (primary_right, status_top),
        };
        let (panel_right, secondary_bottom) = match right {
            Full => (x1, panel_top),
            Inset => (secondary_left, status_top),
        };
        for (id, expected) in [
            (PRIMARY, frame_rect(x0, top, primary_right, primary_bottom)),
            (
                SECONDARY,
                frame_rect(secondary_left, top, x1, secondary_bottom),
            ),
            (
                EDITOR,
                frame_rect(primary_right, top, secondary_left, panel_top),
            ),
            (
                PANEL,
                frame_rect(panel_left, panel_top, panel_right, status_top),
            ),
            (STATUS, frame_rect(x0, status_top, x1, y1)),
        ] {
            assert_eq!(
                bounds(&mut visual, id),
                expected,
                "{id} with {left:?}/{right:?} panel"
            );
        }
    }
}

#[gpui::test]
fn status_and_panel_share_the_same_asymmetric_cut_in_both_directions(cx: &mut TestAppContext) {
    for (left, right) in [(Inset, Full), (Full, Inset)] {
        let mut context = cx.new_app();
        let span = BarSpan::new(left, right);
        let app = boot(
            &mut context,
            Arrangement::default().status_bar(span).panel(span),
        );
        let mut visual = show_all(&app, &mut context);
        let font = context.read(yard_ui::ui_font_size);
        let (x0, x1, bottom) = (px(0.), px(1200.), px(900.));
        let title_bottom = px(if cfg!(windows) { 32. } else { 34. });
        let status_top = bottom - px(28.);
        let panel_top = status_top - font * 12.;
        let primary_right = font * 16.;
        let secondary_left = x1 - font * 16.;
        let (band_left, band_right, primary_bottom, secondary_bottom) = if left == Inset {
            (primary_right, x1, bottom, panel_top)
        } else {
            (x0, secondary_left, panel_top, bottom)
        };
        for (id, expected) in [
            (TITLE, frame_rect(x0, px(0.), x1, title_bottom)),
            (FRAME, frame_rect(x0, title_bottom, x1, status_top)),
            (
                PRIMARY,
                frame_rect(x0, title_bottom, primary_right, primary_bottom),
            ),
            (
                CENTER,
                frame_rect(primary_right, title_bottom, secondary_left, status_top),
            ),
            (
                EDITOR,
                frame_rect(primary_right, title_bottom, secondary_left, panel_top),
            ),
            (
                PANEL,
                frame_rect(band_left, panel_top, band_right, status_top),
            ),
            (
                SECONDARY,
                frame_rect(secondary_left, title_bottom, x1, secondary_bottom),
            ),
            (
                STATUS,
                frame_rect(band_left, status_top, band_right, bottom),
            ),
        ] {
            assert_eq!(
                bounds(&mut visual, id),
                expected,
                "{id} with {left:?}/{right:?}"
            );
        }
        visual.update(|_, cx| assert!(node_bounds(cx, ACTIVITY).is_none()));
    }
}

fn assert_fractional_panel_cut(cx: &mut TestAppContext, right: yard_app::Span) {
    let font = 16.125;
    let app = TestApp::builder()
        .application(
            yard::startup::application()
                .workbench_with(Arrangement::default().panel(BarSpan::new(Full, right))),
        )
        .settings(serde_json::json!({"theme":{"ui_font_size":font}}))
        .extension("probe", with_bars)
        .boot(cx);
    resize(app.window().into(), cx, 1200., 900.);
    let mut visual = show_all(&app, cx);
    assert_eq!(cx.read(yard_ui::ui_font_size), px(font));
    let body = bounds(&mut visual, "body");
    let primary = bounds(&mut visual, PRIMARY);
    let secondary = bounds(&mut visual, SECONDARY);
    let editor = bounds(&mut visual, EDITOR);
    let panel = bounds(&mut visual, PANEL);
    let status = bounds(&mut visual, STATUS);
    let mut cuts = vec![
        ("left flank meets the panel", primary.bottom(), panel.top()),
        ("editor meets the panel", editor.bottom(), panel.top()),
        ("panel meets the status bar", panel.bottom(), status.top()),
        (
            "panel ends at the body bottom",
            panel.bottom(),
            body.bottom(),
        ),
        (
            "panel starts at the body left edge",
            panel.left(),
            body.left(),
        ),
    ];
    if right == Full {
        cuts.extend([
            (
                "right flank meets the panel",
                secondary.bottom(),
                panel.top(),
            ),
            (
                "panel ends at the body right edge",
                panel.right(),
                body.right(),
            ),
        ]);
    } else {
        cuts.extend([
            (
                "right flank meets the status bar",
                secondary.bottom(),
                status.top(),
            ),
            (
                "panel meets the right flank",
                panel.right(),
                secondary.left(),
            ),
        ]);
    }

    let sash = point(primary.center().x, panel.top());
    drag(&mut visual, sash, point(sash.x, sash.y - px(20.)));
    app.draw(cx);
    let grown = bounds(&mut visual, PANEL);
    let misses: Vec<_> = cuts.iter().filter(|(_, a, b)| a != b).collect();
    assert!(
        misses.is_empty()
            && panel.top() >= body.top()
            && panel.right() <= body.right()
            && (grown.size.height - panel.size.height - px(20.)).abs() <= px(1.),
        "mismatched cuts (edge, actual, expected) {misses:?}; drag from {sash:?} changed panel height from {:?} to {:?}",
        panel.size.height,
        grown.size.height,
    );
}

#[gpui::test]
fn fractional_panel_justify_cuts_meet(cx: &mut TestAppContext) {
    assert_fractional_panel_cut(cx, Full);
}

#[gpui::test]
fn fractional_panel_left_cuts_meet(cx: &mut TestAppContext) {
    assert_fractional_panel_cut(cx, Inset);
}

#[gpui::test]
fn inset_bars_reach_the_edges_beside_hidden_or_empty_flanks(cx: &mut TestAppContext) {
    let app = boot(cx, Arrangement::default().status_bar(BarSpan::both(Inset)));
    let mut visual = show_all(&app, cx);
    dispatch(&mut visual, "yard::TogglePrimarySideBar");
    app.draw(cx);
    let secondary = bounds(&mut visual, SECONDARY);
    for id in [EDITOR, PANEL, STATUS] {
        let drawn = bounds(&mut visual, id);
        assert_eq!(drawn.left(), px(0.), "{id} reaches the hidden flank's edge");
        assert_eq!(
            drawn.right(),
            secondary.left(),
            "{id} still avoids the right flank"
        );
    }
    visual.update(|_, cx| cx.global::<Probe>().0.clone().remove(cx, "outline"));
    app.draw(cx);
    visual.update(|_, cx| {
        assert!(is_hidden(cx, PRIMARY));
        assert!(
            !is_hidden(cx, SECONDARY),
            "an empty flank stays logically shown"
        );
        for id in [PRIMARY, SECONDARY] {
            assert!(node_bounds(cx, id).is_none(), "{id} takes no room");
        }
    });
    for id in [EDITOR, PANEL, STATUS] {
        let drawn = bounds(&mut visual, id);
        assert_eq!(drawn.left(), px(0.), "{id}");
        assert_eq!(drawn.right(), px(1200.), "{id}");
    }
    assert_eq!(
        bounds(&mut visual, PANEL).bottom(),
        bounds(&mut visual, STATUS).top()
    );
}

#[gpui::test]
fn an_empty_status_bar_leaves_no_band_in_an_asymmetric_arrangement(cx: &mut TestAppContext) {
    let app = boot(
        cx,
        Arrangement::default().status_bar(BarSpan::new(Full, Inset)),
    );
    let mut visual = show_all(&app, cx);
    assert!(bounds(&mut visual, PRIMARY).bottom() < px(900.));
    visual.update(|_, cx| {
        let probe = cx.global::<Probe>().0.clone();
        probe.remove(cx, "status-left");
        probe.remove(cx, "status-right");
    });
    app.draw(cx);
    visual.update(|_, cx| {
        assert!(node_bounds(cx, STATUS).is_none_or(|bar| bar.size.height == px(0.)));
    });
    for id in [PRIMARY, PANEL, SECONDARY] {
        assert_eq!(bounds(&mut visual, id).bottom(), px(900.), "{id}");
    }
}

const STATUS_CENTER: &str = "status-center";
const STATUS_ITEMS: [(&str, &str, f32, u32); 3] = [
    ("status-left", "left", 280., 0xf87043),
    (STATUS_CENTER, "center", 250., 0x679ef8),
    ("status-right", "right", 140., 0x6cd34f),
];
const WIDE_STATUS_LEFT: (&str, &str, f32, u32) = ("wide-status-left", "left", 760., 0xf87043);

struct StatusSlotItem(&'static str, f32, u32);

impl Render for StatusSlotItem {
    fn render(&mut self, _: &mut gpui::Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let handle = yard_shell::focus_handle(cx, self.0)
            .expect("status item focus handle")
            .tab_index(0)
            .tab_stop(true);
        div()
            .id(self.0)
            .role(Role::Button)
            .aria_label(if self.0 == STATUS_CENTER {
                "Status center"
            } else {
                self.0
            })
            .track_focus(&handle)
            .w(px(self.1))
            .h(px(20.))
            .flex_shrink_0()
            .bg(rgb(self.2))
    }
}

fn register_status_items(cx: &mut App, ext: &Extension) {
    ext.register(cx, "probe.status-slot-item", &[], |node, _, _, cx| {
        let (id, _, width, color) = STATUS_ITEMS
            .into_iter()
            .chain([WIDE_STATUS_LEFT])
            .find(|(id, _, _, _)| node.as_str() == *id)
            .expect("registered status fixture item");
        cx.new(|_| StatusSlotItem(id, width, color)).into()
    });
}

fn all_status_items(cx: &mut App, ext: &Extension) {
    populated(cx, ext);
    register_status_items(cx, ext);
    for (id, slot, _, _) in STATUS_ITEMS {
        ext.place(cx, id, "probe.status-slot-item", STATUS, slot);
    }
}

fn status_items_with_wide_left(cx: &mut App, ext: &Extension) {
    populated(cx, ext);
    register_status_items(cx, ext);
    for (id, slot, _, _) in [WIDE_STATUS_LEFT, STATUS_ITEMS[1], STATUS_ITEMS[2]] {
        ext.place(cx, id, "probe.status-slot-item", STATUS, slot);
    }
}

fn center_status_item(cx: &mut App, ext: &Extension) {
    populated(cx, ext);
    register_status_items(cx, ext);
    ext.place(
        cx,
        STATUS_CENTER,
        "probe.status-slot-item",
        STATUS,
        "center",
    );
}

fn boot_status_items(
    cx: &mut TestAppContext,
    arrangement: Arrangement,
    init: yard_app::Init,
) -> TestApp {
    let app = builder(init)
        .application(yard::startup::application().workbench_with(arrangement))
        .boot(cx);
    resize(app.window().into(), cx, 1400., 900.);
    app
}

fn assert_status_item_centered(item: Bounds<Pixels>, band: Bounds<Pixels>) {
    assert_eq!(
        band.intersect(&item),
        item,
        "item {item:?}, status bar {band:?}"
    );
    assert!(
        (item.center().x - band.center().x).abs() <= px(1.),
        "item {item:?} should be centered in status bar {band:?}"
    );
}

#[gpui::test]
fn status_center_item_is_centered_in_the_bar_with_unequal_side_items(cx: &mut TestAppContext) {
    let app = boot_status_items(cx, Arrangement::default(), all_status_items);
    let mut visual = app.visual(cx);
    let bar = bounds(&mut visual, STATUS);
    let left = bounds(&mut visual, "status-left");
    let center = bounds(&mut visual, STATUS_CENTER);
    let right = bounds(&mut visual, "status-right");
    assert!(left.right() <= center.left() && center.right() <= right.left());
    assert_status_item_centered(center, bar);
}

#[gpui::test]
fn a_center_only_status_bar_takes_space_until_the_center_item_is_removed(cx: &mut TestAppContext) {
    let app = boot_status_items(cx, Arrangement::default(), center_status_item);
    let mut visual = app.visual(cx);
    let center = bounds(&mut visual, STATUS_CENTER);
    let bar = bounds(&mut visual, STATUS);
    assert!(bar.size.height > px(0.));
    assert_eq!(bar.intersect(&center), center);
    assert_eq!(bounds(&mut visual, EDITOR).bottom(), bar.top());

    visual.update(|_, cx| cx.global::<Probe>().0.clone().remove(cx, STATUS_CENTER));
    app.draw(cx);
    visual.update(|_, cx| {
        assert!(node_bounds(cx, STATUS).is_none_or(|bounds| bounds.size.height == px(0.)));
    });
    assert_eq!(bounds(&mut visual, EDITOR).bottom(), bar.bottom());
}

#[gpui::test]
fn status_center_item_is_centered_in_the_inset_band(cx: &mut TestAppContext) {
    let app = boot_status_items(
        cx,
        Arrangement::default().status_bar(BarSpan::both(Inset)),
        all_status_items,
    );
    let mut visual = app.visual(cx);
    dispatch(&mut visual, "yard::ToggleSecondarySideBar");
    app.draw(cx);
    let primary = bounds(&mut visual, PRIMARY);
    let sash = point(primary.right(), primary.center().y);
    drag(&mut visual, sash, point(sash.x + px(48.), sash.y));
    app.draw(cx);

    let center = bounds(&mut visual, STATUS_CENTER);
    let bar = bounds(&mut visual, STATUS);
    assert_eq!(bar.left(), bounds(&mut visual, PRIMARY).right());
    assert_eq!(bar.right(), bounds(&mut visual, SECONDARY).left());
    assert!((bar.center().x - bounds(&mut visual, TITLE).center().x).abs() > px(1.));
    assert_status_item_centered(center, bar);
}

#[gpui::test]
fn a_left_status_item_wider_than_half_the_bar_pushes_the_center_aside(cx: &mut TestAppContext) {
    let app = boot_status_items(cx, Arrangement::default(), status_items_with_wide_left);
    let mut visual = app.visual(cx);
    let bar = bounds(&mut visual, STATUS);
    let left = bounds(&mut visual, WIDE_STATUS_LEFT.0);
    let center = bounds(&mut visual, STATUS_CENTER);
    let right = bounds(&mut visual, "status-right");
    assert!(left.size.width > bar.size.width / 2.);
    let gap = center.left() - left.right();
    assert!(
        gap >= px(0.) && gap <= px(9.),
        "center follows the wide left item within the default slot gap, got {gap:?}"
    );
    assert!(center.right() <= right.left());
    assert_eq!(
        status_item_painted_widths(&mut visual, bar),
        [760., 250., 140.],
        "all items fit after the center moves aside"
    );
}

#[gpui::test]
fn empty_status_center_preserves_the_existing_side_item_bounds(cx: &mut TestAppContext) {
    let app = boot_status_items(cx, Arrangement::default(), all_status_items);
    let mut visual = app.visual(cx);
    visual.update(|_, cx| cx.global::<Probe>().0.clone().remove(cx, STATUS_CENTER));
    app.draw(cx);
    visual.update(|_, cx| assert!(node_bounds(cx, STATUS_CENTER).is_none()));

    // The original two-slot bar places both items against its 4 px padding.
    let bar = bounds(&mut visual, STATUS);
    assert_eq!(bar, frame_rect(px(0.), px(872.), px(1400.), px(900.)));
    let left = bar.left() + px(4.);
    let right = bar.right() - px(4.);
    let top = bar.top() + px(4.);
    let bottom = top + px(20.);
    assert_eq!(
        bounds(&mut visual, "status-left"),
        frame_rect(left, top, left + px(280.), bottom)
    );
    assert_eq!(
        bounds(&mut visual, "status-right"),
        frame_rect(right - px(140.), top, right, bottom)
    );
}

fn status_item_painted_widths(visual: &mut VisualTestContext, band: Bounds<Pixels>) -> [f32; 3] {
    visual.update(|window, _| {
        let quads = window.painted_quads();
        let band = band.scale(window.scale_factor());
        STATUS_ITEMS.map(|(id, _, _, color)| {
            let mut width = 0.;
            for quad in quads
                .iter()
                .filter(|quad| quad.background == Background::from(rgb(color)))
            {
                let painted = quad.bounds.intersect(&quad.content_mask.bounds);
                if painted.size.width.as_f32() > 0. && painted.size.height.as_f32() > 0. {
                    assert_eq!(
                        band.intersect(&painted),
                        painted,
                        "{id} paints outside {band:?}: {painted:?}"
                    );
                    width += painted.size.width.as_f32() / window.scale_factor();
                }
            }
            width
        })
    })
}

#[gpui::test]
fn a_narrow_inset_status_bar_clips_left_and_center_and_keeps_right_item_width(
    cx: &mut TestAppContext,
) {
    let app = boot_status_items(
        cx,
        Arrangement::default().status_bar(BarSpan::both(Inset)),
        all_status_items,
    );
    let mut visual = app.visual(cx);
    dispatch(&mut visual, "yard::ToggleSecondarySideBar");
    app.draw(cx);
    let band = bounds(&mut visual, STATUS);
    let wide = status_item_painted_widths(&mut visual, band);
    assert_eq!(
        wide,
        STATUS_ITEMS.map(|(_, _, width, _)| width),
        "unclipped items"
    );
    resize(app.window().into(), cx, 900., 900.);
    let band = bounds(&mut visual, STATUS);
    let narrow = status_item_painted_widths(&mut visual, band);
    assert_eq!(narrow[2], wide[2], "right item retains its full width");
    for index in [0, 1] {
        assert!(
            narrow[index] < wide[index],
            "{} clips from {wide:?} to {narrow:?}",
            STATUS_ITEMS[index].0
        );
    }
}

#[gpui::test]
fn f6_reaches_a_focusable_status_center_item(cx: &mut TestAppContext) {
    let app = boot_status_items(cx, Arrangement::default(), center_status_item);
    let mut visual = app.visual(cx);
    visual.update(|window, cx| {
        node_focus_handle(cx, EDITOR)
            .expect("editor focus handle")
            .focus(window, cx);
    });
    app.draw(cx);
    press_key(&mut visual, "f6");
    app.draw(cx);
    visual.update(|window, cx| {
        assert!(
            node_focus_handle(cx, STATUS_CENTER).is_some_and(|handle| handle.is_focused(window)),
            "expected focus on {STATUS_CENTER}, got {:?}",
            yard_shell::focused_node(window, cx)
        );
    });
}

#[derive(Clone, Copy)]
struct StatusPaint {
    item: Bounds<Pixels>,
    mask: Bounds<Pixels>,
}

#[derive(Default)]
struct StatusOverflowProbe {
    paint: Rc<Cell<Option<StatusPaint>>>,
    status_clicks: Rc<Cell<usize>>,
    flank_clicks: Rc<Cell<usize>>,
}

impl Global for StatusOverflowProbe {}

struct WideStatusItem {
    paint: Rc<Cell<Option<StatusPaint>>>,
    clicks: Rc<Cell<usize>>,
}

impl Render for WideStatusItem {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let paint = self.paint.clone();
        let clicks = self.clicks.clone();
        div()
            .id("wide-status-item")
            .w(px(1600.))
            .h(px(20.))
            .flex_shrink_0()
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, (), window, _| {
                        paint.set(Some(StatusPaint {
                            item: bounds,
                            mask: window.content_mask().bounds,
                        }));
                        window.paint_quad(gpui::fill(bounds, gpui::rgb(0xff00ff)));
                    },
                )
                .size_full(),
            )
            .on_click(move |_, _, _| clicks.set(clicks.get() + 1))
    }
}

struct ClickableFlank(Rc<Cell<usize>>);

impl Render for ClickableFlank {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let clicks = self.0.clone();
        div()
            .id("clickable-flank")
            .size_full()
            .on_click(move |_, _, _| clicks.set(clicks.get() + 1))
    }
}

fn status_overflow(cx: &mut App, ext: &Extension) {
    root(cx, ext);
    cx.set_global(StatusOverflowProbe::default());
    ext.register(cx, "probe.wide-status", &[], |_, _, _, cx| {
        let probe = cx.global::<StatusOverflowProbe>();
        let paint = probe.paint.clone();
        let clicks = probe.status_clicks.clone();
        cx.new(|_| WideStatusItem { paint, clicks }).into()
    });
    ext.register(cx, "probe.clickable-flank", &[], |_, _, _, cx| {
        let clicks = cx.global::<StatusOverflowProbe>().flank_clicks.clone();
        cx.new(|_| ClickableFlank(clicks)).into()
    });
    ext.place(cx, "wide-status", "probe.wide-status", STATUS, "right");
    ext.place(
        cx,
        "flank-content",
        "probe.clickable-flank",
        SECONDARY,
        "children",
    );
}

#[gpui::test]
fn a_wide_right_status_item_is_clipped_and_leaves_flank_clickable(cx: &mut TestAppContext) {
    let app = TestApp::builder()
        .application(
            yard::startup::application()
                .workbench_with(Arrangement::default().status_bar(BarSpan::new(Full, Inset))),
        )
        .extension("probe", status_overflow)
        .boot(cx);
    resize(app.window().into(), cx, 1200., 900.);
    let mut visual = app.visual(cx);
    dispatch(&mut visual, "yard::ToggleSecondarySideBar");
    app.draw(cx);

    let band = bounds(&mut visual, STATUS);
    let flank = bounds(&mut visual, "flank-content");
    let StatusPaint { item, mask } = visual.update(|_, cx| {
        cx.global::<StatusOverflowProbe>()
            .paint
            .get()
            .expect("the status contribution painted")
    });
    let painted = item.intersect(&mask);
    let inside = painted.intersect(&band);
    assert!(
        item.size.width > band.size.width,
        "item {item:?}, band {band:?}"
    );
    assert!(inside.size.width > px(0.) && inside.size.height > px(0.));
    let beside = point(flank.center().x, inside.center().y);
    assert!(beside.x > band.right() && flank.contains(&beside));

    visual.simulate_click(inside.center(), Default::default());
    let clicks = |visual: &mut VisualTestContext| {
        visual.update(|_, cx| {
            let probe = cx.global::<StatusOverflowProbe>();
            (probe.status_clicks.get(), probe.flank_clicks.get())
        })
    };
    let inside_clicks = clicks(&mut visual);
    visual.simulate_click(beside, Default::default());
    assert_eq!(
        (painted == inside, inside_clicks, clicks(&mut visual),),
        (true, (1, 0), (1, 1)),
        "painted {painted:?}, inset band {band:?}, flank click at {beside:?}; click counts are (status, flank)"
    );
}

#[gpui::test]
fn zoom_fills_between_the_bars_with_inset_status(cx: &mut TestAppContext) {
    let app = boot(cx, Arrangement::default().status_bar(BarSpan::both(Inset)));
    let mut visual = show_all(&app, cx);
    let title = bounds(&mut visual, TITLE);
    let status = bounds(&mut visual, STATUS);
    assert!(status.left() > title.left() && status.right() < title.right());
    visual.update(|_, cx| cx.global::<Probe>().0.clone().set_zoomed(cx, PRIMARY));
    app.draw(cx);
    let zoom_status = bounds(&mut visual, STATUS);
    assert_eq!(bounds(&mut visual, TITLE), title);
    assert_eq!(
        zoom_status,
        frame_rect(title.left(), status.top(), title.right(), status.bottom())
    );
    assert_eq!(
        bounds(&mut visual, PRIMARY),
        frame_rect(
            title.left(),
            title.bottom(),
            title.right(),
            zoom_status.top()
        )
    );
    assert!(title.contains(&bounds(&mut visual, "title-item").center()));
    for item in ["status-left", "status-right"] {
        assert!(zoom_status.contains(&bounds(&mut visual, item).center()));
    }
    visual.update(|_, cx| {
        assert_eq!(yard_shell::zoomed(cx).as_deref(), Some(PRIMARY));
        for id in [EDITOR, PANEL, SECONDARY] {
            assert!(node_bounds(cx, id).is_none(), "{id} is covered");
        }
    });
    visual.update(|_, cx| cx.global::<Probe>().0.clone().zoom_out(cx));
    app.draw(cx);
    assert_eq!(bounds(&mut visual, STATUS), status);
}

#[gpui::test]
fn zoom_fills_between_both_bars_with_an_inset_title(cx: &mut TestAppContext) {
    let app = boot(
        cx,
        Arrangement::default()
            .title_bar(BarSpan::both(Inset))
            .status_bar(BarSpan::both(Inset)),
    );
    let mut visual = show_all(&app, cx);
    let (title, status) = (bounds(&mut visual, TITLE), bounds(&mut visual, STATUS));
    visual.update(|_, cx| cx.global::<Probe>().0.clone().set_zoomed(cx, PRIMARY));
    app.draw(cx);
    let zoom_title = bounds(&mut visual, TITLE);
    let zoom_status = bounds(&mut visual, STATUS);
    assert_eq!(
        zoom_title,
        frame_rect(px(0.), title.top(), px(1200.), title.bottom())
    );
    assert_eq!(
        zoom_status,
        frame_rect(px(0.), status.top(), px(1200.), status.bottom())
    );
    assert_eq!(
        bounds(&mut visual, PRIMARY),
        frame_rect(px(0.), zoom_title.bottom(), px(1200.), zoom_status.top())
    );
    assert!(zoom_title.contains(&bounds(&mut visual, "title-item").center()));
    for item in ["status-left", "status-right"] {
        assert!(
            zoom_status.contains(&bounds(&mut visual, item).center()),
            "{item}"
        );
    }
    visual.update(|_, cx| {
        assert_eq!(yard_shell::zoomed(cx).as_deref(), Some(PRIMARY));
        for id in [EDITOR, PANEL, SECONDARY] {
            assert!(node_bounds(cx, id).is_none(), "{id} is covered");
        }
        cx.global::<Probe>().0.clone().zoom_out(cx);
    });
    app.draw(cx);
    assert_eq!(bounds(&mut visual, TITLE), title);
    assert_eq!(bounds(&mut visual, STATUS), status);
    assert!(title.left() > px(0.) && title.right() < px(1200.));
}

#[gpui::test]
fn sashes_resize_reset_and_snap_under_an_arranged_panel(cx: &mut TestAppContext) {
    let app = boot(cx, Arrangement::default().panel(BarSpan::both(Full)));
    let mut visual = show_all(&app, cx);
    let font = cx.read(yard_ui::ui_font_size);
    let dimensions = |visual: &mut VisualTestContext| {
        [
            bounds(visual, PRIMARY).size.width,
            bounds(visual, SECONDARY).size.width,
            bounds(visual, PANEL).size.height,
        ]
    };
    assert_eq!(bounds(&mut visual, PANEL).size.width, px(1200.));
    let initial = dimensions(&mut visual);
    let from = sash(&mut visual, PRIMARY);
    drag(&mut visual, from, point(from.x + px(48.), from.y));
    app.draw(cx);

    // Exercise the panel sash where it extends under the left flank.
    let panel = bounds(&mut visual, PANEL);
    let from = point(panel.left() + px(50.), panel.top());
    drag(&mut visual, from, point(from.x, from.y - px(48.)));
    app.draw(cx);
    let grown = dimensions(&mut visual);
    assert_eq!(
        grown,
        [initial[0] + px(48.), initial[1], initial[2] + px(48.)]
    );
    let file = app.paths().layout_file();
    let saved = std::fs::read(&file).unwrap();
    let tree = visual.update(|_, cx| inspect(cx));

    resize(
        app.window().into(),
        cx,
        f32::from(font) * 34.,
        f32::from(font) * 19.,
    );
    let narrow = dimensions(&mut visual);
    for (index, minimum) in [10., 10., 6.].into_iter().enumerate() {
        assert!(narrow[index] < grown[index]);
        assert!(narrow[index] >= font * minimum - px(2.));
    }
    let editor = bounds(&mut visual, EDITOR);
    assert!(editor.size.width >= font * 5. - px(2.));
    assert!(editor.size.height >= font * 6.25 - px(2.));
    assert_eq!(visual.update(|_, cx| inspect(cx)), tree);
    assert_eq!(std::fs::read(&file).unwrap(), saved);
    resize(app.window().into(), cx, 1200., 900.);
    assert_eq!(dimensions(&mut visual), grown);

    let panel = bounds(&mut visual, PANEL);
    double_click(&mut visual, point(panel.left() + px(50.), panel.top()));
    app.draw(cx);
    assert_eq!(dimensions(&mut visual), [grown[0], grown[1], initial[2]]);

    let panel = bounds(&mut visual, PANEL);
    let x = panel.left() + px(50.);
    drag(
        &mut visual,
        point(x, panel.top()),
        point(x, panel.bottom() - px(8.)),
    );
    app.draw(cx);
    visual.update(|_, cx| {
        assert!(is_hidden(cx, PANEL));
        assert!(node_bounds(cx, PANEL).is_none());
    });
    assert_eq!(
        bounds(&mut visual, PRIMARY).bottom(),
        bounds(&mut visual, STATUS).top()
    );
    dispatch(&mut visual, "yard::TogglePanel");
    app.draw(cx);
    assert_eq!(dimensions(&mut visual), [grown[0], grown[1], initial[2]]);
}
