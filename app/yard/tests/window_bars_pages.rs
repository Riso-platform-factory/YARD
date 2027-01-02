//! window-bars part C: the stack of pages in the body.
#[path = "window_bars_support/pages.rs"]
mod pages;
mod window_bars_support;

use gpui::{AnyWindowHandle, App, FocusHandle, Global, TestAppContext, VisualTestContext};
use pages::*;
use window_bars_support::*;
use yard_app::Bars;
use yard_shell::{
    Extension, Page as ShellPage, PageBars as ShellPageBars, Tab as ShellTab, Tabs as ShellTabs,
    Zone as ShellZone, open_pages as shell_open_pages,
};
use yard_test::press_key;

/// The handle of a second extension, which owns the page "other".
struct OtherProbe(Extension);
impl Global for OtherProbe {}

fn other_pages(cx: &mut App, ext: &Extension) {
    cx.set_global(OtherProbe(ext.clone()));
    register_page(cx, ext, "other", "Other Page");
}

#[gpui::test]
fn a_window_starts_on_the_root_and_registering_builds_no_page_view(cx: &mut TestAppContext) {
    // Every part C type and query is exported from `yard_shell` and re-exported from `yard_app`.
    let _: fn(ShellPage) -> Page = std::convert::identity;
    let _: fn(ShellPageBars) -> PageBars = std::convert::identity;
    let _: fn(ShellZone) -> Zone = std::convert::identity;
    let _: fn(ShellTabs) -> Tabs = std::convert::identity;
    let _: fn(ShellTab) -> Tab = std::convert::identity;

    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    assert_eq!(shown(&mut visual), None);
    assert!(open_ids(window, cx).is_empty());
    assert!(
        visual
            .update(|window, cx| open_pages(window, cx))
            .is_empty()
    );
    assert!(
        visual
            .update(|window, cx| shell_open_pages(window, cx))
            .is_empty()
    );
    for (id, _) in PAGES {
        assert_eq!(constructions(cx, id), 0, "{id}");
    }
}

#[gpui::test]
fn open_preserves_tab_order_and_close_returns_to_previous_selection(cx: &mut TestAppContext) {
    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    for (id, stack) in [
        ("one", vec!["one"]),
        ("two", vec!["one", "two"]),
        ("three", vec!["one", "two", "three"]),
    ] {
        open(window, cx, id);
        assert_eq!(open_ids(window, cx), stack);
        assert_eq!(shown(&mut visual), Some(id));
    }

    open(window, cx, "one");
    assert_eq!(open_ids(window, cx), ["one", "two", "three"]);
    assert_eq!(shown(&mut visual), Some("one"));
    for id in ["one", "two", "three"] {
        assert_eq!(constructions(cx, id), 1, "moving a page builds no new view");
    }

    close(window, cx, "one");
    assert_eq!(open_ids(window, cx), ["two", "three"]);
    assert_eq!(shown(&mut visual), Some("three"));

    // Closing a page below the top leaves the top showing.
    open(window, cx, "one");
    close(window, cx, "two");
    assert_eq!(open_ids(window, cx), ["three", "one"]);
    assert_eq!(shown(&mut visual), Some("one"));

    close(window, cx, "one");
    close(window, cx, "three");
    assert!(open_ids(window, cx).is_empty());
    assert_eq!(shown(&mut visual), None, "the root is the first page");

    // The root cannot be closed.
    close(window, cx, "document");
    assert!(open_ids(window, cx).is_empty());
    assert_eq!(shown(&mut visual), None);
}

#[gpui::test]
fn closing_a_page_that_is_not_open_or_unknown_changes_nothing(cx: &mut TestAppContext) {
    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    close(window, cx, "one");
    close(window, cx, "document");
    assert!(open_ids(window, cx).is_empty());
    assert_eq!(shown(&mut visual), None);

    open(window, cx, "two");
    close(window, cx, "one");
    close(window, cx, "document");
    close(window, cx, "no-such-page");
    assert_eq!(open_ids(window, cx), ["two"]);
    assert_eq!(shown(&mut visual), Some("two"));
}

#[gpui::test]
fn an_unknown_page_does_not_open(cx: &mut TestAppContext) {
    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    open(window, cx, "no-such-page");
    assert!(open_ids(window, cx).is_empty());
    assert_eq!(shown(&mut visual), None);
}

#[gpui::test]
fn a_page_belongs_to_the_extension_that_registered_it(cx: &mut TestAppContext) {
    let app = builder(Bars::default(), pages)
        .extension("other", other_pages)
        .boot(cx);
    let window: AnyWindowHandle = app.window().into();
    resize(window, cx, 1200., 900.);
    let mut visual = app.visual(cx);

    // The probe extension may not open, close, or claim the other one's page.
    open(window, cx, "other");
    assert!(open_ids(window, cx).is_empty());
    assert_eq!(shown(&mut visual), None);
    assert_eq!(constructions(cx, "other"), 0);

    window
        .update(cx, |_, window, cx| {
            let ext = cx.global::<OtherProbe>().0.clone();
            ext.open_page(window, cx, "other");
        })
        .unwrap();
    draw(window, cx);
    assert_eq!(open_ids(window, cx), ["other"]);
    bounds(&mut visual, "page-other");

    close(window, cx, "other");
    assert_eq!(
        open_ids(window, cx),
        ["other"],
        "another extension cannot close it"
    );
    set_bars(
        window,
        cx,
        "other",
        PageBars::new().status_bar([status_item("stolen", "Stolen")]),
    );
    no_zones(&mut visual);
}

#[gpui::test]
fn the_page_view_is_built_once_per_window_and_kept_while_the_window_lives(cx: &mut TestAppContext) {
    let (app, window) = app(cx, pages);
    let mut visual = app.visual(cx);
    open(window, cx, "one");
    assert_eq!(constructions(cx, "one"), 1);
    assert_eq!(window_lifetime(cx, window, "one"), (1, 0));
    let first_focus = focus_of(window, cx, "one");

    open(window, cx, "two");
    close(window, cx, "one");
    open(window, cx, "one");
    close(window, cx, "one");
    open(window, cx, "one");
    assert_eq!(
        window_lifetime(cx, window, "one"),
        (1, 0),
        "state survives closing and opening"
    );
    assert_eq!(window_lifetime(cx, window, "two"), (1, 0));
    assert_eq!(
        focus_of(window, cx, "one"),
        first_focus,
        "the same view came back"
    );
    bounds(&mut visual, "page-one");
}

#[gpui::test]
fn every_window_has_its_own_page_views_and_stack(cx: &mut TestAppContext) {
    let (app, first) = app(cx, pages);
    let mut one = app.visual(cx);
    let second = second_window(first, &mut one, cx);
    let mut two = VisualTestContext::from_window(second, cx);

    open(first, cx, "one");
    open(second, cx, "two");
    open(second, cx, "three");
    assert_eq!(open_ids(first, cx), ["one"]);
    assert_eq!(open_ids(second, cx), ["two", "three"]);

    // `open_pages` is scoped to the given window, like `side_bar_state`.
    one.update(|window, _| window.activate_window());
    cx.run_until_parked();
    assert_eq!(one.update(|window, cx| open_pages(window, cx)), ["one"]);
    two.update(|window, _| window.activate_window());
    cx.run_until_parked();
    assert_eq!(
        two.update(|window, cx| open_pages(window, cx)),
        ["two", "three"]
    );

    assert_eq!(shown(&mut one), Some("one"));
    assert_eq!(shown(&mut two), Some("three"));
    absent(&mut one, &["page-two", "page-three"]);
    absent(&mut two, &["page-one"]);

    open(second, cx, "one");
    assert_eq!(constructions(cx, "one"), 2, "one view for each window");
    assert_eq!(window_lifetime(cx, first, "one"), (1, 0));
    assert_eq!(window_lifetime(cx, second, "one"), (1, 0));
    assert_ne!(focus_of(first, cx, "one"), focus_of(second, cx, "one"));
    assert_eq!(constructions(cx, "two"), 1);

    close(first, cx, "one");
    assert!(open_ids(first, cx).is_empty());
    assert_eq!(shown(&mut one), None);
    assert_eq!(
        open_ids(second, cx),
        ["two", "three", "one"],
        "the other window keeps its stack"
    );
    assert_eq!(shown(&mut two), Some("one"));

    // Opening again in the first window reuses its existing view.
    open(first, cx, "one");
    assert_eq!(constructions(cx, "one"), 2);
    assert_eq!(window_lifetime(cx, first, "one"), (1, 0));

    // Closing the first window drops its page view and keeps the second window's.
    one.update(|window, _| window.activate_window());
    cx.run_until_parked();
    dispatch(&mut one, "yard::CloseWindow");
    cx.run_until_parked();
    assert_eq!(cx.windows(), [second]);
    assert_eq!(window_lifetime(cx, first, "one"), (1, 1));
    assert_eq!(window_lifetime(cx, second, "one"), (1, 0));
    assert_eq!(shown(&mut two), Some("one"));
}

#[gpui::test]
fn the_root_and_its_views_stay_alive_under_a_page_and_f6_visits_the_open_page(
    cx: &mut TestAppContext,
) {
    let (app, window) = app(cx, split_pages);
    let mut visual = app.visual(cx);
    let (created, alive) = roots(cx);
    assert_eq!((created, alive.len()), (2, 2));
    let left_pane: FocusHandle = visual
        .update(|window, cx| yard_shell::node_focus_handle(window, cx, "left-pane"))
        .unwrap();

    open(window, cx, "one");
    open(window, cx, "two");
    for pane in &alive {
        assert!(pane.upgrade().is_some(), "the root's views stay alive");
    }

    // `f6` from the title bar lands in the open page, not on the hidden root.
    control_focus(&mut visual, "yard-item-probe-title-left");
    draw(window, cx);
    press_key(&mut visual, "f6");
    draw(window, cx);
    assert_eq!(
        visual.update(|window, cx| window.focused(cx)),
        Some(focus_of(window, cx, "two"))
    );

    close(window, cx, "two");
    close(window, cx, "one");
    assert_eq!(shown(&mut visual), None);
    assert_eq!(roots(cx).0, 2, "the root's views were not rebuilt");
    for pane in &alive {
        assert!(pane.upgrade().is_some());
    }

    control_focus(&mut visual, "yard-item-probe-title-left");
    draw(window, cx);
    press_key(&mut visual, "f6");
    draw(window, cx);
    assert_eq!(
        visual.update(|window, cx| window.focused(cx)),
        Some(left_pane)
    );
}

#[gpui::test]
fn zoom_and_directional_focus_work_on_the_root_and_are_refused_under_a_page(
    cx: &mut TestAppContext,
) {
    let (app, window) = app(cx, split_pages);
    let mut visual = app.visual(cx);
    let left = visual
        .update(|window, cx| yard_shell::node_focus_handle(window, cx, "left-pane"))
        .unwrap();
    let right = visual
        .update(|window, cx| yard_shell::node_focus_handle(window, cx, "right-pane"))
        .unwrap();

    // While the root shows, directional focus and zoom both work.
    visual.update(|window, cx| left.focus(window, cx));
    dispatch(&mut visual, "yard::FocusRight");
    draw(window, cx);
    assert!(visual.update(|window, _| right.is_focused(window)));
    dispatch(&mut visual, "yard::FocusLeft");
    draw(window, cx);
    assert!(visual.update(|window, _| left.is_focused(window)));

    dispatch(&mut visual, "yard::ToggleZoom");
    draw(window, cx);
    assert_eq!(
        visual
            .update(|window, cx| yard_shell::zoomed(window, cx))
            .as_deref(),
        Some("left-pane"),
        "a pane in the root zooms when the root shows"
    );
    absent(&mut visual, &["right-pane"]);
    dispatch(&mut visual, "yard::ToggleZoom");
    draw(window, cx);
    assert_eq!(
        visual.update(|window, cx| yard_shell::zoomed(window, cx)),
        None
    );
    bounds(&mut visual, "right-pane");

    // Under a page, zoom and directional focus moves are refused from both the
    // page and the bars.
    open(window, cx, "one");
    let page = focus_of(window, cx, "one");
    visual.update(|window, cx| page.focus(window, cx));
    for action in [
        "yard::ToggleZoom",
        "yard::FocusLeft",
        "yard::FocusRight",
        "yard::FocusUp",
        "yard::FocusDown",
    ] {
        dispatch(&mut visual, action);
        draw(window, cx);
        assert_eq!(
            visual.update(|window, cx| yard_shell::zoomed(window, cx)),
            None,
            "{action}"
        );
        assert_eq!(shown(&mut visual), Some("one"), "{action}");
        assert!(
            visual.update(|window, _| page.is_focused(window)),
            "{action} moved the focus out of the page"
        );
    }

    let title_item = control_focus(&mut visual, "yard-item-probe-title-left");
    draw(window, cx);
    for action in ["yard::FocusDown", "yard::ToggleZoom"] {
        dispatch(&mut visual, action);
        draw(window, cx);
        assert_eq!(
            visual.update(|window, cx| yard_shell::zoomed(window, cx)),
            None,
            "{action}"
        );
        assert!(
            visual.update(|window, _| title_item.is_focused(window)),
            "{action} moved focus into the root under the page"
        );
    }

    // A zoom already active on the root survives under a page and cannot be
    // toggled off while the page shows.
    close(window, cx, "one");
    visual.update(|window, cx| left.focus(window, cx));
    dispatch(&mut visual, "yard::ToggleZoom");
    draw(window, cx);
    assert_eq!(
        visual
            .update(|window, cx| yard_shell::zoomed(window, cx))
            .as_deref(),
        Some("left-pane")
    );

    open(window, cx, "one");
    visual.update(|window, cx| page.focus(window, cx));
    dispatch(&mut visual, "yard::ToggleZoom");
    draw(window, cx);
    assert_eq!(shown(&mut visual), Some("one"));

    close(window, cx, "one");
    assert_eq!(shown(&mut visual), None);
    assert_eq!(
        visual
            .update(|window, cx| yard_shell::zoomed(window, cx))
            .as_deref(),
        Some("left-pane")
    );
    bounds(&mut visual, "left-pane");
    absent(&mut visual, &["right-pane"]);
}

fn optional_page(cx: &mut App, ext: &Extension) {
    cx.set_global(OtherProbe(ext.clone()));
    register_page(cx, ext, "optional", "Optional Page");
}

#[gpui::test]
fn a_page_of_an_extension_turned_off_at_startup_is_not_registered(cx: &mut TestAppContext) {
    for enabled in [true, false] {
        let mut context = cx.new_app();
        let app = builder(Bars::default(), pages)
            .extension("optional", optional_page)
            .settings(serde_json::json!({"extensions":{"optional":enabled}}))
            .boot(&mut context);
        let window: AnyWindowHandle = app.window().into();
        resize(window, &mut context, 1200., 900.);
        let mut visual = app.visual(&context);
        assert_eq!(
            context.read(|cx| cx.try_global::<OtherProbe>().is_some()),
            enabled
        );
        if enabled {
            window
                .update(&mut context, |_, window, cx| {
                    let ext = cx.global::<OtherProbe>().0.clone();
                    ext.open_page(window, cx, "optional");
                })
                .unwrap();
            draw(window, &mut context);
        }
        // Whoever asks, a page that is not registered does not open.
        open(window, &mut context, "optional");
        assert_eq!(
            open_ids(window, &mut context).len(),
            usize::from(enabled),
            "enabled: {enabled}"
        );
        assert_eq!(visual.debug_bounds("page-optional").is_some(), enabled);
    }
}

#[gpui::test]
fn opening_two_pages_in_one_update_builds_both_views_immediately(cx: &mut TestAppContext) {
    let (app, _) = app(cx, pages);
    let mut visual = app.visual(cx);
    let created_after_each_open = visual.update(|window, cx| {
        let ext = ext(cx);
        ext.open_page(window, cx, "one");
        let first = cx
            .try_global::<PageViews>()
            .and_then(|views| views.constructions.get("one"))
            .copied();
        ext.open_page(window, cx, "two");
        let second = cx
            .try_global::<PageViews>()
            .and_then(|views| views.constructions.get("two"))
            .copied();
        (first, second)
    });
    app.draw(cx);
    assert_eq!(shown(&mut visual), Some("two"));
    assert_eq!(created_after_each_open, (Some(1), Some(1)));
    assert_eq!(constructions(cx, "one"), 1);
    assert_eq!(constructions(cx, "two"), 1);
}

#[gpui::test]
fn root_nodes_have_no_shown_bounds_or_focus_handles_under_a_page(cx: &mut TestAppContext) {
    let (app, window) = app(cx, split_pages);
    let mut visual = app.visual(cx);
    let query = |visual: &mut VisualTestContext| {
        visual.update(|window, cx| {
            ["document", "left-pane", "right-pane"].map(|id| {
                (
                    yard_shell::node_bounds(window, cx, id).is_some(),
                    yard_shell::node_focus_handle(window, cx, id).is_some(),
                )
            })
        })
    };
    let handle = visual
        .update(|window, cx| yard_shell::node_focus_handle(window, cx, "right-pane").unwrap());
    let before = query(&mut visual);
    assert!(before.into_iter().all(|(bounds, _)| bounds));
    assert_eq!(before[2], (true, true));

    open(window, cx, "one");
    let covered = query(&mut visual);
    let covered_focus = visual.update(|window, cx| {
        handle.focus(window, cx);
        yard_shell::focused_node(window, cx)
    });

    close(window, cx, "one");
    assert_eq!(query(&mut visual), before);
    assert_eq!(covered, [(false, false); 3]);
    assert_eq!(covered_focus, None);
}

#[gpui::test]
fn opening_a_page_focuses_its_view_and_closing_it_restores_the_focused_root_pane(
    cx: &mut TestAppContext,
) {
    let (app, window) = app(cx, split_pages);
    let mut visual = app.visual(cx);
    let right = visual.update(|window, cx| {
        let focus = yard_shell::node_focus_handle(window, cx, "right-pane").unwrap();
        focus.focus(window, cx);
        focus
    });
    app.draw(cx);
    open(window, cx, "one");
    let page = focus_of(window, cx, "one");
    let opened_focus = visual.update(|window, cx| window.focused(cx));
    visual.update(|window, cx| page.focus(window, cx));
    app.draw(cx);
    close(window, cx, "one");
    let restored_focus = visual.update(|window, cx| window.focused(cx));
    assert_eq!((opened_focus, restored_focus), (Some(page), Some(right)));
}

struct UntrackedPage(&'static str);
impl gpui::Render for UntrackedPage {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{InteractiveElement, Styled};
        let selector = self.0;
        gpui::div()
            .size_full()
            .debug_selector(move || selector.into())
    }
}

#[gpui::test]
fn an_untracked_page_leaves_the_body_focus_and_a_hidden_root_pane_is_never_restored(
    cx: &mut TestAppContext,
) {
    use gpui::AppContext;
    fn fixture(cx: &mut App, ext: &Extension) {
        split_pages(cx, ext);
        ext.register_page(cx, Page::new("untracked").title("Untracked"), |_, cx| {
            cx.new(|_| UntrackedPage("untracked-page")).into()
        });
    }

    let (app, window) = app(cx, fixture);
    let mut visual = app.visual(cx);
    let right = visual.update(|window, cx| {
        let focus = yard_shell::node_focus_handle(window, cx, "right-pane").unwrap();
        focus.focus(window, cx);
        focus
    });
    app.draw(cx);
    // Blurring at the root lets the shell's ordinary focus-loss handler
    // establish the fallback handle independently of page transitions.
    visual.update(|window, cx| window.blur(cx));
    app.draw(cx);
    let fallback = visual.update(|window, cx| window.focused(cx));
    assert_ne!(fallback.as_ref(), Some(&right));
    visual.update(|window, cx| right.focus(window, cx));
    app.draw(cx);

    open(window, cx, "untracked");
    bounds(&mut visual, "untracked-page");
    let opened_focus = visual.update(|window, cx| window.focused(cx));
    visual.update(|window, cx| ext(cx).set_hidden(window, cx, "right-pane", true));
    close(window, cx, "untracked");
    absent(&mut visual, &["right-pane"]);
    let closed_focus = visual.update(|window, cx| window.focused(cx));
    assert!(
        opened_focus.is_none() || opened_focus == fallback,
        "an untracked page leaves focus blurred or with the shell: {opened_focus:?}"
    );
    assert_ne!(opened_focus.as_ref(), Some(&right));
    let left = visual
        .update(|window, cx| yard_shell::node_focus_handle(window, cx, "left-pane"))
        .expect("the first remaining root control");
    assert_eq!(
        closed_focus,
        Some(left),
        "a hidden remembered pane falls back to the root's first control"
    );
    assert_ne!(closed_focus.as_ref(), Some(&right));
}

#[gpui::test]
fn reregistering_a_page_redraws_its_new_factory_and_releases_old_views_and_claims_in_both_windows(
    cx: &mut TestAppContext,
) {
    use gpui::{AppContext, KeyUpEvent, Keystroke};

    let (app, first) = app(cx, pages);
    let mut one = app.visual(cx);
    let second = second_window(first, &mut one, cx);
    let mut two = VisualTestContext::from_window(second, cx);
    two.update(|window, _| window.activate_window());
    cx.run_until_parked();
    for (window, visual) in [(first, &mut one), (second, &mut two)] {
        open(window, cx, "one");
        set_bars(
            window,
            cx,
            "one",
            PageBars::new().status_bar([status_item("old-status", "Old status")]),
        );
        bounds(visual, "page-one");
        bounds(visual, STATUS_ZONE);
        assert_eq!(window_lifetime(cx, window, "one"), (1, 0));
        visual.update(|window, cx| {
            window.simulate_next_frame(cx);
        });
        draw(window, cx);
    }
    assert!(!one.update(|window, _| window.is_window_active()));

    cx.update(|cx| {
        ext(cx).register_page(cx, Page::new("one").title("Replacement"), |_, cx| {
            cx.new(|_| UntrackedPage("replacement-page")).into()
        })
    });
    cx.run_until_parked();
    for (window, visual) in [(first, &mut one), (second, &mut two)] {
        // Deliver the queued frame without forcing a refresh.
        visual.update(|window, cx| {
            window.simulate_next_frame(cx);
        });
        visual.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse("f12").unwrap(),
        });
        bounds(visual, "replacement-page");
        absent(visual, &["page-one", STATUS_ZONE]);
        assert_eq!(window_lifetime(cx, window, "one"), (1, 1));
    }
}

#[gpui::test]
fn opening_a_focusable_page_from_nowhere_focuses_its_first_control(cx: &mut TestAppContext) {
    let (_app, _) = app(cx, pages);
    // Open before the new window's first paint, so no prior rendered focus
    // path can generate a focus-loss event and drive the transition.
    let task = cx.update(|cx| {
        cx.open_window(gpui::WindowOptions::default(), |window, cx| {
            let shell = yard_shell::new_shell(window, cx);
            window.blur(cx);
            assert!(window.focused(cx).is_none());
            ext(cx).open_page(window, cx, "one");
            shell
        })
    });
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let window: AnyWindowHandle = slot
        .borrow_mut()
        .take()
        .expect("window open task completed")
        .unwrap()
        .into();
    resize(window, cx, 1200., 900.);
    let mut visual = VisualTestContext::from_window(window, cx);
    assert_eq!(shown(&mut visual), Some("one"));
    assert_eq!(
        visual.update(|window, cx| window.focused(cx)),
        Some(focus_of(window, cx, "one"))
    );
}

#[gpui::test]
fn opening_a_page_does_not_take_focus_from_a_bar_or_side_bar(cx: &mut TestAppContext) {
    fn fixture(cx: &mut App, ext: &Extension) {
        pages(cx, ext);
        register(cx, ext, "explorer", yard_app::SideBar::Left, "Explorer", 0);
    }

    let app = large_app(
        cx,
        Bars::default().open_at_first(yard_app::SideBar::Left),
        fixture,
    );
    let window = app.window().into();
    let mut visual = app.visual(cx);
    let title = control_focus(&mut visual, "yard-item-probe-title-left");
    open(window, cx, "one");
    let focus_from_title = visual.update(|window, cx| window.focused(cx));
    close(window, cx, "one");

    let side = cx.read(|cx| cx.global::<Views>().focus["explorer"].clone());
    visual.update(|window, cx| side.focus(window, cx));
    app.draw(cx);
    open(window, cx, "two");
    let focus_from_side = visual.update(|window, cx| window.focused(cx));
    assert_eq!(
        (focus_from_title, focus_from_side),
        (Some(title), Some(side))
    );
    visual.update(|window, cx| window.blur(cx));
    app.draw(cx);
    assert_ne!(
        visual.update(|window, cx| window.focused(cx)),
        Some(focus_of(window, cx, "two")),
        "an unrelated focus loss must not consume an old page-open request"
    );
}

struct RootInput {
    node: FocusHandle,
    input: gpui::Entity<yard_ui::TextInput>,
}

impl gpui::Render for RootInput {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{InteractiveElement, ParentElement, Styled};
        gpui::div()
            .id("root-input-node")
            .debug_selector(|| "document".into())
            .size_full()
            .track_focus(&self.node)
            .child(gpui::div().w(gpui::px(300.)).child(self.input.clone()))
    }
}

struct RootField(gpui::Entity<yard_ui::TextInput>);
impl Global for RootField {}

fn root_input_pages(cx: &mut App, ext: &Extension) {
    use gpui::AppContext;

    cx.set_global(Probe(ext.clone()));
    ext.register(cx, "probe.input", &[], |id, _, window, cx| {
        let node = yard_shell::focus_handle(window, cx, id.as_str())
            .unwrap()
            .tab_stop(true);
        let input = cx.new(|cx| yard_ui::TextInput::new(window, cx).label("Root field"));
        cx.set_global(RootField(input.clone()));
        cx.new(|_| RootInput { node, input }).into()
    });
    ext.place_root(cx, "document", "probe.input");
    register_page(cx, ext, "one", "Page One");
    register_page(cx, ext, "two", "Page Two");
    ext.register_item(
        cx,
        yard_app::Item::new("close-page")
            .at(yard_app::Bar::Status(yard_app::Side::Right))
            .text("Close page")
            .on_click(yard_app::Click::action(PageAction)),
    );
    ext.on_action(cx, |_: &PageAction, window, cx| {
        cx.global::<Probe>().0.clone().close_page(window, cx, "one");
    });
}

fn root_field_focus(visual: &mut VisualTestContext) -> FocusHandle {
    use gpui::Focusable;
    visual.update(|window, cx| {
        let node = yard_shell::node_focus_handle(window, cx, "document").unwrap();
        let field = cx.global::<RootField>().0.focus_handle(cx);
        assert_ne!(field, node);
        assert!(node.contains(&field, window));
        field.focus(window, cx);
        field
    })
}

#[gpui::test]
fn closing_the_last_page_restores_the_exact_nested_root_text_field(cx: &mut TestAppContext) {
    let (app, window) = app(cx, root_input_pages);
    let mut visual = app.visual(cx);
    let field = root_field_focus(&mut visual);
    app.draw(cx);
    open(window, cx, "one");
    assert_eq!(
        visual.update(|window, cx| window.focused(cx)),
        Some(focus_of(window, cx, "one"))
    );
    close(window, cx, "one");
    assert_eq!(shown(&mut visual), None);
    assert_eq!(visual.update(|window, cx| window.focused(cx)), Some(field));
}

#[gpui::test]
fn closing_the_last_page_from_nowhere_restores_the_exact_root_text_field(cx: &mut TestAppContext) {
    let (app, window) = app(cx, root_input_pages);
    let mut visual = app.visual(cx);
    let field = root_field_focus(&mut visual);
    app.draw(cx);
    open(window, cx, "one");
    visual.update(|window, cx| {
        window.blur(cx);
        assert!(window.focused(cx).is_none());
        ext(cx).close_page(window, cx, "one");
    });
    app.draw(cx);
    assert_eq!(shown(&mut visual), None);
    assert_eq!(visual.update(|window, cx| window.focused(cx)), Some(field));
}

#[gpui::test]
fn closing_a_page_from_a_status_item_keeps_focus_without_a_pending_root_restore(
    cx: &mut TestAppContext,
) {
    let (app, window) = app(cx, root_input_pages);
    let mut visual = app.visual(cx);
    let field = root_field_focus(&mut visual);
    app.draw(cx);
    open(window, cx, "one");
    // Mouse-down focuses the status control; mouse-up runs ClosePage.
    let at = bounds(&mut visual, "yard-item-close-page").center();
    visual.simulate_mouse_down(at, gpui::MouseButton::Left, Default::default());
    let status = visual.update(|window, cx| window.focused(cx).unwrap());
    visual.simulate_mouse_up(at, gpui::MouseButton::Left, Default::default());
    app.draw(cx);
    assert_eq!(shown(&mut visual), None);
    assert_eq!(visual.update(|window, cx| window.focused(cx)), Some(status));

    visual.update(|window, cx| window.blur(cx));
    app.draw(cx);
    visual.update(|window, cx| {
        assert!(!field.is_focused(window));
        assert_eq!(
            yard_shell::focused_node(window, cx),
            None,
            "focus loss must not consume an old root restore"
        );
    });
}

struct TypingModal(gpui::Entity<yard_ui::TextInput>);
impl gpui::Focusable for TypingModal {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        gpui::Focusable::focus_handle(&self.0, cx)
    }
}
impl gpui::EventEmitter<gpui::DismissEvent> for TypingModal {}
impl yard_ui::ModalView for TypingModal {}
impl gpui::Render for TypingModal {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{ParentElement, Styled};
        gpui::div().w(gpui::px(320.)).child(self.0.clone())
    }
}

#[gpui::test]
fn a_background_page_open_does_not_take_focus_from_a_modal_text_input(cx: &mut TestAppContext) {
    use gpui::{AppContext, Focusable};

    let (app, _) = app(cx, pages);
    let mut visual = app.visual(cx);
    let input = visual.update(|window, cx| {
        let input = cx.new(|cx| yard_ui::TextInput::new(window, cx).label("Modal field"));
        let modal_input = input.clone();
        ext(cx).toggle_modal(window, cx, |_, _| TypingModal(modal_input));
        input
    });
    app.draw(cx);
    let focus = cx.read(|cx| input.focus_handle(cx));
    assert!(visual.update(|window, _| focus.is_focused(window)));
    visual.simulate_input("before");
    assert_eq!(cx.read(|cx| input.read(cx).text().to_owned()), "before");

    visual.update(|window, cx| {
        window
            .spawn(cx, async move |cx| {
                cx.update(|window, cx| ext(cx).open_page(window, cx, "one"))
                    .unwrap();
            })
            .detach();
    });
    app.draw(cx);
    assert_eq!(shown(&mut visual), Some("one"));
    assert!(visual.update(|window, cx| yard_shell::has_modal(window, cx)));
    assert!(visual.update(|window, _| focus.is_focused(window)));
    visual.simulate_input(" after");
    assert_eq!(
        cx.read(|cx| input.read(cx).text().to_owned()),
        "before after"
    );
}

#[gpui::test]
fn opening_two_pages_before_a_draw_focuses_the_top_and_remembers_the_root_editor(
    cx: &mut TestAppContext,
) {
    let (app, window) = app(cx, root_input_pages);
    let mut visual = app.visual(cx);
    let root = root_field_focus(&mut visual);
    app.draw(cx);

    visual.update(|window, cx| {
        let ext = ext(cx);
        ext.open_page(window, cx, "one");
        ext.open_page(window, cx, "two");
    });
    app.draw(cx);
    assert_eq!(open_ids(window, cx), ["one", "two"]);
    assert_eq!(shown(&mut visual), Some("two"));
    let top = visual.update(|window, cx| window.focused(cx));
    close(window, cx, "one");
    close(window, cx, "two");
    assert_eq!(shown(&mut visual), None);
    assert_eq!(
        (top, visual.update(|window, cx| window.focused(cx))),
        (Some(focus_of(window, cx, "two")), Some(root))
    );
}

#[gpui::test]
fn closing_the_page_below_a_new_top_keeps_the_pending_focus_transition(cx: &mut TestAppContext) {
    let (app, window) = app(cx, root_input_pages);
    let mut visual = app.visual(cx);
    let root = root_field_focus(&mut visual);
    app.draw(cx);
    open(window, cx, "one");
    let one = focus_of(window, cx, "one");
    assert!(visual.update(|window, _| one.is_focused(window)));

    visual.update(|window, cx| {
        let ext = ext(cx);
        ext.open_page(window, cx, "two");
        ext.close_page(window, cx, "one");
    });
    app.draw(cx);
    assert_eq!(open_ids(window, cx), ["two"]);
    assert_eq!(shown(&mut visual), Some("two"));
    let top = visual.update(|window, cx| window.focused(cx));
    close(window, cx, "two");
    assert_eq!(
        (top, visual.update(|window, cx| window.focused(cx))),
        (Some(focus_of(window, cx, "two")), Some(root))
    );
}

struct PageFields([gpui::Entity<yard_ui::TextInput>; 2]);
impl Global for PageFields {}

impl gpui::Render for PageFields {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{InteractiveElement, ParentElement, Styled};
        gpui::div()
            .size_full()
            .debug_selector(|| "page-one".into())
            .child(
                gpui::div()
                    .flex()
                    .flex_col()
                    .w(gpui::px(300.))
                    .children(self.0.clone()),
            )
    }
}

fn page_input_fixture(cx: &mut App, ext: &Extension) {
    use gpui::AppContext;
    root(cx, ext);
    ext.register_page(cx, Page::new("one").title("Editor"), |window, cx| {
        let fields = ["First field", "Second field"]
            .map(|label| cx.new(|cx| yard_ui::TextInput::new(window, cx).label(label)));
        cx.set_global(PageFields(fields.clone()));
        cx.new(|_| PageFields(fields)).into()
    });
    register_page(cx, ext, "two", "Page Two");
}

fn focus_second_page_field(visual: &mut VisualTestContext) -> FocusHandle {
    use gpui::Focusable;
    visual.update(|window, cx| {
        let first = cx.global::<PageFields>().0[0].focus_handle(cx);
        assert!(first.is_focused(window));
        let second = cx.global::<PageFields>().0[1].focus_handle(cx);
        second.focus(window, cx);
        second
    })
}

fn focus_root_node(visual: &mut VisualTestContext) {
    visual.update(|window, cx| {
        yard_shell::node_focus_handle(window, cx, "document")
            .unwrap()
            .focus(window, cx);
    });
}

#[gpui::test]
fn opening_and_closing_the_same_page_before_a_draw_keeps_the_current_field(
    cx: &mut TestAppContext,
) {
    let (app, window) = app(cx, page_input_fixture);
    let mut visual = app.visual(cx);
    focus_root_node(&mut visual);
    app.draw(cx);
    open(window, cx, "one");
    let field = focus_second_page_field(&mut visual);
    app.draw(cx);

    visual.update(|window, cx| {
        let ext = ext(cx);
        ext.open_page(window, cx, "two");
        ext.close_page(window, cx, "two");
    });
    app.draw(cx);
    assert_eq!(open_ids(window, cx), ["one"]);
    assert_eq!(shown(&mut visual), Some("one"));
    assert!(visual.update(|window, _| field.is_focused(window)));
}

struct SearchField(gpui::Entity<yard_ui::TextInput>);
impl Global for SearchField {}

#[gpui::test]
fn focusing_a_side_bar_search_field_after_opening_a_page_wins(cx: &mut TestAppContext) {
    use gpui::{AppContext, Focusable};

    fn fixture(cx: &mut App, ext: &Extension) {
        root_input_pages(cx, ext);
        ext.register_view(
            cx,
            yard_app::View::new("search")
                .title("Search")
                .at(yard_app::SideBar::Left)
                .icon(yard_ui::IconName::Check.into()),
            |window, cx| {
                let search = cx.new(|cx| yard_ui::TextInput::new(window, cx).label("Search"));
                cx.set_global(SearchField(search.clone()));
                search.into()
            },
        );
    }

    let app = large_app(
        cx,
        Bars::default().open_at_first(yard_app::SideBar::Left),
        fixture,
    );
    let mut visual = app.visual(cx);
    root_field_focus(&mut visual);
    app.draw(cx);
    let search = visual.update(|window, cx| {
        let search = cx.global::<SearchField>().0.focus_handle(cx);
        ext(cx).open_page(window, cx, "one");
        search.focus(window, cx);
        assert!(search.is_focused(window));
        search
    });
    app.draw(cx);
    assert_eq!(shown(&mut visual), Some("one"));
    assert!(visual.update(|window, _| search.is_focused(window)));
}

#[gpui::test]
fn focusing_a_status_item_after_closing_a_page_wins(cx: &mut TestAppContext) {
    let (app, window) = app(cx, root_input_pages);
    let mut visual = app.visual(cx);
    let status = control_focus(&mut visual, "yard-item-close-page");
    root_field_focus(&mut visual);
    app.draw(cx);
    open(window, cx, "one");
    let page = focus_of(window, cx, "one");
    visual.update(|window, cx| {
        assert!(page.is_focused(window));
        ext(cx).close_page(window, cx, "one");
        status.focus(window, cx);
        assert!(status.is_focused(window));
    });
    app.draw(cx);
    assert_eq!(shown(&mut visual), None);
    assert!(visual.update(|window, _| status.is_focused(window)));
}

#[gpui::test]
fn pressing_blank_page_space_keeps_the_text_field_focused(cx: &mut TestAppContext) {
    use gpui::{MouseButton, point, px};

    let (app, window) = app(cx, page_input_fixture);
    let mut visual = app.visual(cx);
    focus_root_node(&mut visual);
    app.draw(cx);
    open(window, cx, "one");
    let field = focus_second_page_field(&mut visual);
    app.draw(cx);
    let page = bounds(&mut visual, "page-one");
    assert!(page.size.width > px(600.));
    let blank = point(page.right() - px(20.), page.bottom() - px(20.));
    let mut lost_focus = Vec::new();

    for button in [MouseButton::Left, MouseButton::Right, MouseButton::Middle] {
        visual.update(|window, cx| field.focus(window, cx));
        app.draw(cx);
        visual.simulate_mouse_down(blank, button, Default::default());
        if !visual.update(|window, _| field.is_focused(window)) {
            lost_focus.push(button);
        }
        visual.simulate_mouse_up(blank, button, Default::default());
    }
    assert!(lost_focus.is_empty(), "presses took focus: {lost_focus:?}");
}

gpui::actions!(probe, [PagePing]);

struct RemovablePage {
    focus: FocusHandle,
    buttons: Vec<(&'static str, FocusHandle)>,
    pings: std::rc::Rc<std::cell::Cell<usize>>,
}

impl RemovablePage {
    fn new(
        focus: FocusHandle,
        pings: std::rc::Rc<std::cell::Cell<usize>>,
        cx: &mut gpui::Context<Self>,
    ) -> Self {
        let buttons = ["page-btn-0", "page-btn-1"]
            .into_iter()
            .map(|id| (id, cx.focus_handle().tab_index(0).tab_stop(true)))
            .collect();
        Self {
            focus,
            buttons,
            pings,
        }
    }

    fn remove_first(&mut self, cx: &mut gpui::Context<Self>) {
        self.buttons.remove(0);
        cx.notify();
    }
}

impl gpui::Render for RemovablePage {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{InteractiveElement, ParentElement, Styled};
        let pings = self.pings.clone();
        gpui::div()
            .id("removable-page")
            .key_context("RemovablePage")
            .track_focus(&self.focus)
            .debug_selector(|| "removable-page".into())
            .size_full()
            .on_action(move |_: &PagePing, _, _| pings.set(pings.get() + 1))
            .children(self.buttons.iter().map(|(label, handle)| {
                let label = *label;
                let handle = handle.clone();
                gpui::div()
                    .id(label)
                    .track_focus(&handle)
                    .debug_selector(move || label.to_string())
                    .h(gpui::px(28.))
                    .w(gpui::px(120.))
                    .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
                        handle.focus(window, cx);
                        cx.stop_propagation();
                    })
                    .child(label)
            }))
    }
}

#[derive(Default)]
struct RemovablePageState {
    entity: Option<gpui::Entity<RemovablePage>>,
    focus: Option<FocusHandle>,
    pings: std::rc::Rc<std::cell::Cell<usize>>,
}
impl Global for RemovablePageState {}

fn removable_page_fixture(cx: &mut App, ext: &Extension) {
    use gpui::AppContext;
    root(cx, ext);
    ext.bind_keys(cx, &[("f9", Box::new(PagePing), "RemovablePage")]);
    cx.set_global(RemovablePageState::default());
    ext.register_page(cx, Page::new("one").title("Removable"), |_, cx| {
        let focus = cx.focus_handle().tab_index(0).tab_stop(true);
        let pings = cx.global::<RemovablePageState>().pings.clone();
        let entity = cx.new(|cx| RemovablePage::new(focus.clone(), pings, cx));
        let state = cx.global_mut::<RemovablePageState>();
        state.entity = Some(entity.clone());
        state.focus = Some(focus);
        entity.into()
    });
    register_page(cx, ext, "two", "Page Two");
}

#[gpui::test]
fn a_removed_control_in_a_page_keeps_the_focus_in_the_page(cx: &mut TestAppContext) {
    let (app, window) = app(cx, removable_page_fixture);
    let mut visual = app.visual(cx);
    open(window, cx, "one");
    let page_focus = cx.read(|cx| cx.global::<RemovablePageState>().focus.clone().unwrap());
    let btn0 = bounds(&mut visual, "page-btn-0").center();
    visual.simulate_mouse_down(btn0, gpui::MouseButton::Left, Default::default());
    visual.simulate_mouse_up(btn0, gpui::MouseButton::Left, Default::default());
    app.draw(cx);
    assert!(visual.update(|window, cx| {
        window
            .focused(cx)
            .is_some_and(|focused| focused != page_focus && page_focus.contains(&focused, window))
    }));

    let entity = cx.read(|cx| cx.global::<RemovablePageState>().entity.clone().unwrap());
    cx.update(|cx| entity.update(cx, |page, cx| page.remove_first(cx)));
    app.draw(cx);

    let stayed_in_page = visual.update(|window, cx| {
        window
            .focused(cx)
            .is_some_and(|focused| page_focus.contains(&focused, window))
    });
    assert!(
        stayed_in_page,
        "removing a focused control inside a page must keep focus inside the page view (not on the yard-page container or window root)"
    );
    press_key(&mut visual, "f9");
    app.draw(cx);
    assert_eq!(
        cx.read(|cx| cx.global::<RemovablePageState>().pings.get()),
        1,
        "the page's key binding must still run after its focused control is removed"
    );
}

#[gpui::test]
fn switching_pages_after_a_removed_control_restores_the_remembered_one(cx: &mut TestAppContext) {
    let (app, window) = app(cx, removable_page_fixture);
    let mut visual = app.visual(cx);

    // Remember a nested control on page "two".
    open(window, cx, "one");
    open(window, cx, "two");
    let two_focus = focus_of(window, cx, "two");
    visual.update(|window, cx| two_focus.focus(window, cx));
    app.draw(cx);

    // Switch back to "one" and focus its removable button.
    open(window, cx, "one");
    let btn0 = bounds(&mut visual, "page-btn-0").center();
    visual.simulate_mouse_down(btn0, gpui::MouseButton::Left, Default::default());
    visual.simulate_mouse_up(btn0, gpui::MouseButton::Left, Default::default());
    app.draw(cx);

    // Start transitioning to "two", then trigger focus loss before the draw
    // (as happens when a control inside "one" disappears during the transition).
    // The `transition_due` guard must stop `on_focus_lost` from restoring to
    // "one"'s outer handle, so `run_transition` restores "two"'s remembered focus.
    let entity = cx.read(|cx| cx.global::<RemovablePageState>().entity.clone().unwrap());
    visual.update(|window, cx| {
        ext(cx).open_page(window, cx, "two");
        entity.update(cx, |page, cx| page.remove_first(cx));
        window.blur(cx);
    });
    app.draw(cx);
    assert_eq!(shown(&mut visual), Some("two"));
    assert_eq!(
        visual.update(|window, cx| window.focused(cx)),
        Some(two_focus),
        "during a page transition, focus loss must not lose the target page's remembered control"
    );
}
