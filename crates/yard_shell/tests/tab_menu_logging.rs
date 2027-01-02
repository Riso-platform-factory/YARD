//! Lifecycle logging tests for closing tabs through the tab context menu.

use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, Context, InteractiveElement, IntoElement,
    MouseButton, Pixels, Render, Role, SharedString, Styled, TestAppContext, VisualTestContext,
    Window, WindowHandle, WindowOptions, div, px, size,
};
use std::{cell::RefCell, rc::Rc};
use tracing::Level;
use yard_shell::{CloseDecision, Extension, Shell, bind_default_keys, inspect, new_shell};
use yard_test::capture_trace;
use yard_ui::Menu;

yard_test::install_before_main!();

struct Card {
    node: String,
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let node = self.node.clone();
        div()
            .id(SharedString::from(format!("card-{node}")))
            .size_full()
    }
}

fn selector(name: String) -> &'static str {
    Box::leak(name.into_boxed_str())
}

fn draw(window: WindowHandle<Shell>, cx: &mut TestAppContext) {
    cx.run_until_parked();
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
    cx.run_until_parked();
}

fn open_window(cx: &mut TestAppContext) -> WindowHandle<Shell> {
    let open = cx.update(|cx| cx.open_window(WindowOptions::default(), new_shell));
    let slot = Rc::new(RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(open.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let window = slot
        .borrow_mut()
        .take()
        .expect("window open task completed")
        .unwrap();
    cx.simulate_window_resize(window.into(), size(px(1200.), px(700.)));
    draw(window, cx);
    window
}

fn bounds(visual: &mut VisualTestContext, sel: &'static str) -> Bounds<Pixels> {
    visual
        .debug_bounds(sel)
        .unwrap_or_else(|| panic!("missing debug bounds for {sel}"))
}

fn close_others_on(
    window: WindowHandle<Shell>,
    cx: &mut TestAppContext,
    visual: &mut VisualTestContext,
    node: &str,
) {
    let tab = bounds(visual, selector(format!("TAB-{node}"))).center();
    visual.simulate_mouse_move(tab, None, Default::default());
    visual.simulate_mouse_down(tab, MouseButton::Right, Default::default());
    visual.simulate_mouse_up(tab, MouseButton::Right, Default::default());
    draw(window, cx);
    let (_, _, rows) = visual
        .update(|window, cx| Menu::a11y_nodes(window, cx))
        .expect("tab context menu must be open");
    let index = rows
        .iter()
        .position(|(_, item)| item.role() == Role::MenuItem && item.label() == Some("Close Others"))
        .expect("Close Others entry must exist");
    let row = bounds(visual, selector(format!("menu-row-{index}")));
    visual.simulate_click(row.center(), Default::default());
    draw(window, cx);
}

#[gpui::test]
fn close_others_logs_one_tab_close_group_per_tab_by_menu_and_refusal_at_info(
    cx: &mut TestAppContext,
) {
    capture_trace(|trace| {
        // 1. Close Others on three unguarded tabs opens one `tab-close` group per closed tab
        //    with `by = "menu"`.
        let mut app = cx.new_app();
        app.update(|cx| {
            yard_ui::init(cx);
            bind_default_keys(cx);
            let ext = Extension::new(cx, "tour").unwrap();
            ext.register(cx, "tour.card", &[], |node, _, _, cx| {
                cx.new(|_| Card {
                    node: node.to_string(),
                })
                .into()
            });
            ext.place_root(cx, "tabs", "yard.tabs");
            for name in ["alpha", "beta", "gamma"] {
                ext.place(cx, name, "tour.card", "tabs", "children");
            }
        });
        let window = open_window(&mut app);
        let mut visual = VisualTestContext::from_window(window.into(), &app);

        let g_mark = trace.groups().len();
        close_others_on(window, &mut app, &mut visual, "beta");

        let closed_groups: Vec<_> = trace.groups()[g_mark..]
            .iter()
            .filter(|group| group.name == "tab-close")
            .cloned()
            .collect();
        assert_eq!(
            closed_groups.len(),
            2,
            "expected one tab-close group per closed tab: {closed_groups:?}"
        );
        for (group, expected_node) in closed_groups.iter().zip(["alpha", "gamma"]) {
            assert_eq!(
                group.fields.get("node").map(String::as_str),
                Some(expected_node)
            );
            assert_eq!(group.fields.get("by").map(String::as_str), Some("menu"));
            assert!(
                trace.groups()[g_mark..]
                    .iter()
                    .any(|inner| inner.name == "layout-op" && inner.parent == Some(group.id)),
                "layout-op must nest inside tab-close for {expected_node}"
            );
        }

        // 2. A refused guard logs at INFO, and nothing logs at WARN or ERROR.
        let mut guarded_app = cx.new_app();
        guarded_app.update(|cx| {
            yard_ui::init(cx);
            bind_default_keys(cx);
            let ext = Extension::new(cx, "tour").unwrap();
            for component in ["tour.card", "tour.guarded"] {
                ext.register(cx, component, &[], |node, _, _, cx| {
                    cx.new(|_| Card {
                        node: node.to_string(),
                    })
                    .into()
                });
            }
            ext.on_tab_close(
                cx,
                "tour.guarded",
                |_: &str, _: &mut Window, _: &mut App| CloseDecision::Cancel,
            );
            ext.place_root(cx, "tabs", "yard.tabs");
            ext.place(cx, "first", "tour.card", "tabs", "children");
            ext.place(cx, "middle", "tour.card", "tabs", "children");
            ext.place(cx, "last", "tour.guarded", "tabs", "children");
        });
        let guarded_window = open_window(&mut guarded_app);
        let mut guarded_visual =
            VisualTestContext::from_window(guarded_window.into(), &guarded_app);

        let g_mark = trace.groups().len();
        close_others_on(
            guarded_window,
            &mut guarded_app,
            &mut guarded_visual,
            "middle",
        );
        assert!(guarded_visual.update(|window, cx| {
            let ids: Vec<_> = inspect(window, cx)
                .into_iter()
                .map(|n| n.id.to_string())
                .collect();
            !ids.iter().any(|id| id == "first")
                && ids.iter().any(|id| id == "middle")
                && ids.iter().any(|id| id == "last")
        }));

        let groups = trace.groups();
        let refused_group = groups[g_mark..]
            .iter()
            .find(|group| {
                group.name == "tab-close"
                    && group.fields.get("node").map(String::as_str) == Some("last")
                    && group.fields.get("by").map(String::as_str) == Some("menu")
            })
            .expect("expected tab-close group for refused tab");
        assert!(
            trace
                .lines_in(refused_group)
                .iter()
                .any(|line| line.level == Level::INFO),
            "refused guard must log at INFO"
        );
        assert!(trace.warnings().is_empty(), "{:?}", trace.warnings());
        trace.assert_no_errors();
    });
}
