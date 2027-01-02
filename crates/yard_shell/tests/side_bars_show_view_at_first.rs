//! S47 regression tests for `Extension::show_view_at_first`: fresh-window scoping and ownership.

use gpui::{
    AnyWindowHandle, AppContext, Context, InteractiveElement, IntoElement, Render, Styled,
    TestAppContext, VisualTestContext, Window, div, px, size,
};
use tracing::Level;
use yard_shell::{Bars, Extension, SideBar, View, side_bar_state};
use yard_test::capture_logs;

yard_test::install_before_main!();

struct Marker(&'static str);

impl Render for Marker {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let selector = self.0;
        div()
            .id(selector)
            .debug_selector(move || selector.into())
            .size_full()
    }
}

fn draw(window: AnyWindowHandle, cx: &mut TestAppContext) {
    cx.run_until_parked();
    window
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    cx.run_until_parked();
}

fn open_window(cx: &mut TestAppContext) -> (AnyWindowHandle, VisualTestContext) {
    let task =
        cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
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
    cx.simulate_window_resize(window, size(px(1200.), px(800.)));
    draw(window, cx);
    let visual = VisualTestContext::from_window(window, cx);
    (window, visual)
}

#[gpui::test]
fn show_view_at_first_applies_only_to_fresh_windows_and_refuses_unowned_views(
    cx: &mut TestAppContext,
) {
    capture_logs(|trace| {
        cx.update(|cx| {
            yard_ui::init(cx);
            yard_shell::bind_default_keys(cx);
            yard_shell::configure_bars(cx, Bars::default());
            yard_shell::set_window_title(cx, "Workspace");
        });
        let (owner, other) = cx.update(|cx| {
            let owner = Extension::new(cx, "owner").unwrap();
            let other = Extension::new(cx, "other").unwrap();
            owner.register(cx, "owner.root", &[], |_, _, _, cx| {
                cx.new(|_| Marker("root")).into()
            });
            owner.place_root(cx, "root", "owner.root");
            (owner, other)
        });

        // 1. Open a window before any left view exists.
        let (existing, mut existing_visual) = open_window(cx);
        existing_visual.update(|window, _| window.activate_window());
        assert!(
            existing_visual
                .update(|window, cx| side_bar_state(window, cx, SideBar::Left))
                .is_none(),
            "existing window starts with no left side bar view"
        );
        assert!(existing_visual.debug_bounds("yard-left-side-bar").is_none());
        assert!(existing_visual.debug_bounds("yard-activity-bar").is_none());

        // 2. Register a first left view and ask to show it at first.
        cx.update(|cx| {
            owner.register_view(
                cx,
                View::new("explorer").at(SideBar::Left).title("Explorer"),
                |_, cx| cx.new(|_| Marker("explorer-body")).into(),
            );
            owner.show_view_at_first(cx, "explorer");
        });
        draw(existing, cx);

        // 3. The existing window's left side bar stays closed.
        existing_visual.update(|window, _| window.activate_window());
        let existing_state = existing_visual
            .update(|window, cx| side_bar_state(window, cx, SideBar::Left))
            .expect("left side bar exists once a left view is registered");
        assert!(
            !existing_state.open,
            "existing window's left side bar must stay closed after show_view_at_first"
        );
        assert!(
            existing_visual.debug_bounds("yard-left-side-bar").is_none(),
            "existing window must not draw the left side bar"
        );
        assert!(
            existing_visual.debug_bounds("explorer-body").is_none(),
            "existing window must not draw the new view body"
        );
        assert!(
            existing_visual
                .debug_bounds("yard-view-icon-explorer")
                .is_some(),
            "existing window should still show the Activity Bar icon"
        );

        // 4. A window opened afterwards shows the left side bar open on that view.
        let (fresh, mut fresh_visual) = open_window(cx);
        fresh_visual.update(|window, _| window.activate_window());
        let fresh_state = fresh_visual
            .update(|window, cx| side_bar_state(window, cx, SideBar::Left))
            .expect("fresh window left side bar state");
        assert!(
            fresh_state.open,
            "fresh window opened after show_view_at_first must open the left side bar"
        );
        assert_eq!(fresh_state.view.as_deref(), Some("explorer"));
        assert!(fresh_visual.debug_bounds("yard-left-side-bar").is_some());
        assert!(fresh_visual.debug_bounds("explorer-body").is_some());
        assert!(
            fresh_visual
                .debug_bounds("yard-view-icon-explorer")
                .is_some()
        );

        // Confirm the existing window is still closed after the fresh window opened.
        draw(existing, cx);
        existing_visual.update(|window, _| window.activate_window());
        assert!(
            !existing_visual
                .update(|window, cx| side_bar_state(window, cx, SideBar::Left))
                .expect("existing left side bar state")
                .open
        );
        assert!(existing_visual.debug_bounds("yard-left-side-bar").is_none());

        // 5. Calling show_view_at_first for a view another extension owns is refused with INFO.
        // Register `"alpha"` (which sorts before `"explorer"`) so the follow-up fresh window also
        // proves `initial_views` stays pinned to `"explorer"` instead of falling back or changing.
        cx.update(|cx| {
            owner.register_view(
                cx,
                View::new("alpha").at(SideBar::Left).title("Alpha"),
                |_, cx| cx.new(|_| Marker("alpha-body")).into(),
            );
        });
        let group_mark = trace.groups().len();
        let line_mark = trace.lines().len();
        cx.update(|cx| other.show_view_at_first(cx, "alpha"));
        draw(fresh, cx);

        let groups = trace.groups();
        let refusal_group = groups[group_mark..]
            .iter()
            .find(|group| {
                group.name == "view-show-at-first"
                    && group.level == Level::INFO
                    && group.fields.get("extension").map(String::as_str) == Some("other")
                    && group.fields.get("view").map(String::as_str) == Some("alpha")
            })
            .unwrap_or_else(|| {
                panic!(
                    "missing view-show-at-first group for unowned view: {:?}",
                    &groups[group_mark..]
                )
            });
        let refusal_lines = trace.lines_in(refusal_group);
        assert!(
            refusal_lines
                .iter()
                .any(|line| line.level == Level::INFO && line.message == "refused"),
            "unowned show_view_at_first must log an INFO refusal: {refusal_lines:?}"
        );
        let new_lines = trace.lines();
        assert!(
            new_lines[line_mark..]
                .iter()
                .all(|line| line.level != Level::WARN && line.level != Level::ERROR),
            "refusing an unowned view must not warn or error: {:?}",
            &new_lines[line_mark..]
        );

        // The refused call must not replace the fresh-window default view.
        let (_, mut after_refusal_visual) = open_window(cx);
        after_refusal_visual.update(|window, _| window.activate_window());
        let after_refusal = after_refusal_visual
            .update(|window, cx| side_bar_state(window, cx, SideBar::Left))
            .expect("fresh window left side bar state after refusal");
        assert!(after_refusal.open);
        assert_eq!(after_refusal.view.as_deref(), Some("explorer"));
        assert!(after_refusal_visual.debug_bounds("explorer-body").is_some());
        assert!(after_refusal_visual.debug_bounds("alpha-body").is_none());

        assert!(trace.warnings().is_empty(), "{:?}", trace.warnings());
        trace.assert_no_errors();
    });
}
