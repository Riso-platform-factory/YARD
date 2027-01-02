mod window_bars_support;

use gpui::{App, TestAppContext, px};
use window_bars_support::*;
use yard_app::{Bars, SideBar};
use yard_shell::{Extension, inspect, side_bar_state};
use yard_test::press_key;

#[gpui::test]
fn only_title_and_body_draw_without_bar_contributions(cx: &mut TestAppContext) {
    let app = large_app(cx, Bars::default(), root);
    let mut visual = app.visual(cx);
    let title = bounds(&mut visual, TITLE);
    let body = bounds(&mut visual, BODY);
    assert_eq!(title, rect(px(0.), px(0.), px(1200.), title.bottom()));
    assert_eq!(body, rect(px(0.), title.bottom(), px(1200.), px(900.)));
    assert_eq!(bounds(&mut visual, "document"), body);
    absent(
        &mut visual,
        &[ACTIVITY, LEFT, RIGHT, STATUS, TOGGLE_LEFT, TOGGLE_RIGHT],
    );
    visual.update(|window, cx| {
        assert!(side_bar_state(window, cx, SideBar::Left).is_none());
        assert!(side_bar_state(window, cx, SideBar::Right).is_none());
        let tree = inspect(window, cx);
        let document = tree.iter().find(|node| node.id == "document").unwrap();
        assert_eq!(document.depth, 0);
        assert_eq!(document.extension, "probe");
        for id in REMOVED {
            assert!(tree.iter().all(|node| node.id != id), "{id}");
        }
        for action in [
            "yard::ToggleActivityBar",
            "yard::TogglePanel",
            "yard::TogglePrimarySideBar",
            "yard::ToggleSecondarySideBar",
        ] {
            assert!(cx.build_action(action, None).is_err(), "{action}");
        }
    });
}

fn views_and_status(cx: &mut App, ext: &Extension) {
    root(cx, ext);
    text_item(
        cx,
        ext,
        "status-probe",
        yard_app::Bar::Status(yard_app::Side::Center),
        "Status",
    );
}

#[gpui::test]
fn the_first_contribution_adds_its_region_and_removing_the_last_takes_it_away(
    cx: &mut TestAppContext,
) {
    fn left(cx: &mut App, ext: &Extension) {
        register(cx, ext, "explorer", SideBar::Left, "Explorer", 0);
    }
    fn right(cx: &mut App, ext: &Extension) {
        register(cx, ext, "outline", SideBar::Right, "Outline", 0);
    }

    // Extension enablement is evaluated at startup. Boot the same fixture with
    // each contribution in isolation and with neither view extension enabled.
    for (has_left, has_right) in [(true, false), (false, true), (false, false)] {
        let mut cx = cx.new_app();
        let app = builder(both_open(), views_and_status)
            .extension("left_views", left)
            .extension("right_views", right)
            .settings(
                serde_json::json!({"extensions":{"left_views":has_left,"right_views":has_right}}),
            )
            .boot(&mut cx);
        resize(app.window().into(), &mut cx, 1200., 900.);
        let mut visual = app.visual(&cx);
        for (selector, shown) in [
            (ACTIVITY, has_left),
            (LEFT, has_left),
            (TOGGLE_LEFT, has_left),
            (RIGHT, has_right),
            (TOGGLE_RIGHT, has_right),
            (STATUS, true),
        ] {
            assert_eq!(visual.debug_bounds(selector).is_some(), shown, "{selector}");
        }
        visual.update(|_, cx| {
            let ext = cx.global::<Probe>().0.clone();
            ext.set_item_hidden(cx, "status-probe", true);
        });
        app.draw(&mut cx);
        absent(&mut visual, &[STATUS]);
        let body = bounds(&mut visual, BODY);
        assert_eq!(body.bottom(), px(900.));
        visual.update(|_, cx| {
            let ext = cx.global::<Probe>().0.clone();
            text_item(
                cx,
                &ext,
                "new-status-probe",
                yard_app::Bar::Status(yard_app::Side::Center),
                "Status again",
            );
        });
        app.draw(&mut cx);
        let status = bounds(&mut visual, STATUS);
        assert_eq!(bounds(&mut visual, BODY).bottom(), status.top());
    }
}

#[gpui::test]
fn a_toggle_requests_a_frame_that_draws_the_side_bar_and_title_icons(cx: &mut TestAppContext) {
    let app = large_app(cx, Bars::default(), populated);
    let mut visual = app.visual(cx);
    visual.update(|window, cx| {
        window.simulate_next_frame(cx);
    });
    click(&mut visual, TOGGLE_RIGHT);
    assert!(state(&mut visual, SideBar::Right).open);
    visual.update(|window, cx| {
        assert!(
            window.simulate_next_frame(cx) > 0,
            "the toggle queues a frame callback"
        );
    });
    visual.update(|window, cx| window.draw(cx).clear(cx));
    bounds(&mut visual, RIGHT);
    bounds(&mut visual, "yard-view-icon-outline");
}

#[gpui::test]
fn removed_anchors_are_rejected_the_same_way_as_an_unknown_parent(cx: &mut TestAppContext) {
    fn try_parents(cx: &mut App, ext: &Extension) {
        ext.place_root(cx, "document", "yard.row");
        for (index, parent) in REMOVED.into_iter().chain(["unknown-parent"]).enumerate() {
            ext.place(
                cx,
                &format!("refused-{index}"),
                "yard.row",
                parent,
                "children",
            );
        }
        ext.place(cx, "refused-direct-body", "yard.row", "body", "children");
        ext.place(cx, "allowed-body-child", "yard.row", "document", "children");
    }

    let app = large_app(cx, Bars::default(), try_parents);
    let mut visual = app.visual(cx);
    bounds(&mut visual, BODY);
    absent(&mut visual, &["refused-direct-body"]);
    visual.update(|window, cx| {
        let tree = inspect(window, cx);
        assert!(tree.iter().all(|node| !node.id.starts_with("refused-")));
        let allowed = tree
            .iter()
            .find(|node| node.id == "allowed-body-child")
            .expect("a child can be placed in the document");
        assert_eq!(allowed.depth, 1);
        assert_eq!(allowed.slot.as_deref(), Some("children"));
    });
}

#[gpui::test]
fn activity_and_title_icons_and_toggles_follow_the_selected_view(cx: &mut TestAppContext) {
    let app = large_app(cx, Bars::default(), populated);
    let mut visual = app.visual(cx);

    assert_state(&mut visual, SideBar::Left, false, "explorer");
    assert_state(&mut visual, SideBar::Right, false, "outline");
    assert_eq!(state(&mut visual, SideBar::Left).width_rems, 16.);
    assert_eq!(state(&mut visual, SideBar::Right).width_rems, 16.);
    assert_eq!(bounds(&mut visual, ACTIVITY).size.width, px(48.));
    let icons = [
        "yard-view-icon-explorer",
        "yard-view-icon-favorites",
        "yard-view-icon-search",
    ];
    let positions = icons.map(|id| bounds(&mut visual, id));
    for pair in positions.windows(2) {
        assert!(
            pair[0].bottom() <= pair[1].top(),
            "left icons are sorted by order then id"
        );
    }
    absent(
        &mut visual,
        &["yard-view-icon-outline", "yard-view-icon-history"],
    );
    cx.read(|cx| assert!(cx.try_global::<Views>().is_none()));

    for (control, open, selected) in [
        ("yard-view-icon-search", true, "search"),
        ("yard-view-icon-explorer", true, "explorer"),
        ("yard-view-icon-explorer", false, "explorer"),
        (TOGGLE_LEFT, true, "explorer"),
        (TOGGLE_LEFT, false, "explorer"),
        ("yard-view-icon-search", true, "search"),
    ] {
        click(&mut visual, control);
        app.draw(cx);
        assert_state(&mut visual, SideBar::Left, open, selected);
        for icon in icons {
            bounds(&mut visual, icon);
        }
        for (id, selector) in [
            ("explorer", "probe-view-explorer"),
            ("search", "probe-view-search"),
            ("favorites", "probe-view-favorites"),
        ] {
            assert_eq!(
                visual.debug_bounds(selector).is_some(),
                open && selected == id
            );
        }
    }
    cx.read(|cx| {
        assert_eq!(
            cx.global::<Views>().constructions,
            [("explorer", 1), ("search", 1)].into_iter().collect()
        )
    });

    for (control, open, selected) in [
        (TOGGLE_RIGHT, true, "outline"),
        ("yard-view-icon-history", true, "history"),
        ("yard-view-icon-history", true, "history"),
        (TOGGLE_RIGHT, false, "history"),
        (TOGGLE_RIGHT, true, "history"),
    ] {
        click(&mut visual, control);
        app.draw(cx);
        assert_state(&mut visual, SideBar::Right, open, selected);
        for icon in ["yard-view-icon-outline", "yard-view-icon-history"] {
            assert_eq!(visual.debug_bounds(icon).is_some(), open, "{icon}");
        }
        assert_eq!(
            visual.debug_bounds("probe-view-history").is_some(),
            open && selected == "history"
        );
        assert_eq!(
            visual.debug_bounds("probe-view-outline").is_some(),
            open && selected == "outline"
        );
    }
    cx.read(|cx| {
        assert_eq!(
            cx.global::<Views>().constructions,
            [
                ("explorer", 1),
                ("history", 1),
                ("outline", 1),
                ("search", 1)
            ]
            .into_iter()
            .collect()
        );
    });
}

#[gpui::test]
fn the_platform_key_bindings_toggle_each_side_independently(cx: &mut TestAppContext) {
    let app = large_app(cx, Bars::default().open_at_first(SideBar::Right), populated);
    let mut visual = app.visual(cx);
    assert_state(&mut visual, SideBar::Left, false, "explorer");
    assert_state(&mut visual, SideBar::Right, true, "outline");
    let [left, right] = if cfg!(target_os = "macos") {
        ["cmd-b", "cmd-alt-b"]
    } else {
        ["ctrl-b", "ctrl-alt-b"]
    };
    for (key, left_open, right_open) in [
        (left, true, true),
        (right, true, false),
        (left, false, false),
        (right, false, true),
    ] {
        press_key(&mut visual, key);
        app.draw(cx);
        assert_state(&mut visual, SideBar::Left, left_open, "explorer");
        assert_state(&mut visual, SideBar::Right, right_open, "outline");
    }
}

#[gpui::test]
fn the_first_extension_owns_a_duplicate_view_id_and_its_badge(cx: &mut TestAppContext) {
    fn first(cx: &mut App, ext: &Extension) {
        root(cx, ext);
        register(cx, ext, "shared", SideBar::Left, "First", 10);
    }
    struct DuplicateBody;
    impl gpui::Render for DuplicateBody {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            use gpui::InteractiveElement;
            gpui::div().debug_selector(|| "duplicate-body".into())
        }
    }
    fn second(cx: &mut App, ext: &Extension) {
        ext.register_view(
            cx,
            yard_app::View::new("shared")
                .at(SideBar::Left)
                .title("Second"),
            |_, cx| {
                use gpui::AppContext;
                cx.new(|_| DuplicateBody).into()
            },
        );
        ext.set_view_badge(cx, "shared", Some(7));
    }

    let app = builder(Bars::default(), first)
        .extension("second", second)
        .boot(cx);
    resize(app.window().into(), cx, 1200., 900.);
    let mut visual = app.visual(cx);
    let activity = bounds(&mut visual, ACTIVITY);
    let icon = bounds(&mut visual, "yard-view-icon-shared");
    assert_eq!(activity.intersect(&icon), icon);
    click(&mut visual, "yard-view-icon-shared");
    app.draw(cx);
    let selected = state(&mut visual, SideBar::Left);
    assert_eq!(selected.view.as_deref(), Some("shared"));
    assert_eq!(
        (
            selected.open,
            visual.debug_bounds("probe-view-shared").is_some(),
            visual.debug_bounds("duplicate-body").is_some(),
            visual.debug_bounds("yard-view-badge-shared").is_some()
        ),
        (true, true, false, false),
        "the shared icon opens the first body and shows no badge from the rejected registration"
    );
}

#[gpui::test]
fn side_bar_entities_are_retained_per_window_and_drop_when_that_window_closes(
    cx: &mut TestAppContext,
) {
    use gpui::{AppContext, IntoElement, Styled, VisualTestContext, div};
    use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

    type Counts = Rc<RefCell<BTreeMap<(gpui::WindowId, &'static str), (usize, usize)>>>;
    #[derive(Default)]
    struct Lifetime(Counts);
    impl gpui::Global for Lifetime {}

    struct Tracked {
        counts: Counts,
        key: (gpui::WindowId, &'static str),
    }
    impl gpui::Render for Tracked {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            div().size_full()
        }
    }
    impl Drop for Tracked {
        fn drop(&mut self) {
            self.counts.borrow_mut().get_mut(&self.key).unwrap().1 += 1;
        }
    }

    fn tracked_views(cx: &mut App, ext: &Extension) {
        root(cx, ext);
        for (id, order) in [("tracked-first", 0), ("tracked-other", 1)] {
            ext.register_view(
                cx,
                yard_app::View::new(id).at(SideBar::Left).order(order),
                move |window, cx| {
                    let key = (window.window_handle().window_id(), id);
                    let counts = cx.default_global::<Lifetime>().0.clone();
                    counts.borrow_mut().entry(key).or_default().0 += 1;
                    cx.new(|_| Tracked { counts, key }).into()
                },
            );
        }
    }

    let app = large_app(cx, Bars::default(), tracked_views);
    let first = gpui::AnyWindowHandle::from(app.window());
    let mut one = app.visual(cx);
    click(&mut one, "yard-view-icon-tracked-first");
    app.draw(cx);
    let counts = cx.read(|cx| cx.global::<Lifetime>().0.clone());
    for icon in [
        "yard-view-icon-tracked-other",
        "yard-view-icon-tracked-first",
        "yard-view-icon-tracked-first",
    ] {
        click(&mut one, icon);
        app.draw(cx);
    }
    assert_state(&mut one, SideBar::Left, false, "tracked-first");
    assert_eq!(
        counts.borrow()[&(first.window_id(), "tracked-first")],
        (1, 0)
    );
    assert_eq!(
        counts.borrow()[&(first.window_id(), "tracked-other")],
        (1, 0)
    );

    dispatch(&mut one, "yard::NewWindow");
    cx.run_until_parked();
    let second = cx
        .windows()
        .into_iter()
        .find(|window| *window != first)
        .unwrap();
    resize(second, cx, 1200., 900.);
    let mut two = VisualTestContext::from_window(second, cx);
    two.update(|window, _| window.activate_window());
    cx.run_until_parked();
    click(&mut two, "yard-view-icon-tracked-first");
    draw(second, cx);
    click(&mut two, "yard-view-icon-tracked-other");
    draw(second, cx);
    assert_state(&mut two, SideBar::Left, true, "tracked-other");
    assert_eq!(
        counts.borrow().len(),
        4,
        "both views were created in each window"
    );
    assert!(counts.borrow().values().all(|count| *count == (1, 0)));

    one.update(|window, _| window.activate_window());
    cx.run_until_parked();
    assert_state(&mut one, SideBar::Left, false, "tracked-first");
    dispatch(&mut one, "yard::CloseWindow");
    cx.run_until_parked();
    assert_eq!(cx.windows(), [second]);
    for id in ["tracked-first", "tracked-other"] {
        assert_eq!(counts.borrow()[&(first.window_id(), id)], (1, 1));
        assert_eq!(counts.borrow()[&(second.window_id(), id)], (1, 0));
    }
    two.update(|window, _| window.activate_window());
    cx.run_until_parked();
    assert_state(&mut two, SideBar::Left, true, "tracked-other");
}

#[gpui::test]
fn a_click_in_an_inactive_window_queues_and_paints_its_next_frame(cx: &mut TestAppContext) {
    use gpui::{AnyWindowHandle, KeyUpEvent, Keystroke, VisualTestContext};

    let app = large_app(cx, Bars::default(), with_bars);
    let first = AnyWindowHandle::from(app.window());
    let mut visual = app.visual(cx);
    control_focus(&mut visual, "yard-item-probe-title-left");
    app.draw(cx);
    press_key(&mut visual, "f6");
    app.draw(cx);
    let icon_focus = visual.update(|window, cx| window.focused(cx).unwrap());
    dispatch(&mut visual, "yard::NewWindow");
    cx.run_until_parked();
    let second = cx
        .windows()
        .into_iter()
        .find(|window| *window != first)
        .unwrap();
    let mut foreground = VisualTestContext::from_window(second, cx);
    foreground.update(|window, _| window.activate_window());
    cx.run_until_parked();
    draw(second, cx);
    assert!(foreground.update(|window, _| window.is_window_active()));
    assert!(!visual.update(|window, _| window.is_window_active()));

    // Drain startup callbacks and finish the initial paint before the click.
    visual.update(|window, cx| {
        window.simulate_next_frame(cx);
    });
    app.draw(cx);
    absent(&mut visual, &[LEFT]);
    bounds(&mut foreground, TITLE);
    absent(&mut foreground, &[LEFT]);

    // The pinned TestWindow has no public platform-frame pump. An unbound
    // key-up uses GPUI's normal input path, which draws only a dirty window.
    let settle_input = |visual: &mut VisualTestContext| {
        visual.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse("f12").unwrap(),
        });
    };
    visual.update(|window, _| assert!(icon_focus.is_focused(window)));
    // Enter invokes the icon's click handler without changing hover or mouse focus.
    press_key(&mut visual, "enter");
    cx.run_until_parked();
    settle_input(&mut visual);
    absent(&mut visual, &[LEFT]);

    let callbacks = visual.update(|window, cx| window.simulate_next_frame(cx));
    assert!(
        callbacks > 0,
        "the click queued the callback that wakes GPUI's frame source"
    );
    cx.run_until_parked();
    settle_input(&mut visual);
    assert!(!visual.update(|window, _| window.is_window_active()));
    bounds(&mut visual, LEFT);
    bounds(&mut visual, "probe-view-explorer");
    absent(&mut foreground, &[LEFT, "probe-view-explorer"]);
}
