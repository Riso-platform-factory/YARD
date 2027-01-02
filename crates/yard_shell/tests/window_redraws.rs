use futures::channel::oneshot;
use gpui::{
    AnyWindowHandle, AppContext, Context, EmptyView, IntoElement, Menu, MouseButton, Pixels, Point,
    Render, Styled, TestAppContext, VisualTestContext, Window, WindowId, div, point, px, rems,
    size,
};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
};
use yard_shell::{self as shell, CloseDecision, Extension, SideBar, SizeHints, View};

#[derive(Clone, Default)]
struct Draws(Rc<RefCell<BTreeMap<WindowId, usize>>>);

impl Render for Draws {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let id = window.window_handle().window_id();
        *self.0.borrow_mut().entry(id).or_default() += 1;
        div().size_full()
    }
}

struct Windows {
    ext: Extension,
    a: AnyWindowHandle,
    b: AnyWindowHandle,
    draws: Draws,
}

impl Windows {
    async fn open(cx: &mut TestAppContext) -> Self {
        let draws = Draws::default();
        let ext = cx.update(|cx| {
            yard_ui::init(cx);
            let ext = Extension::new(cx, "tour").unwrap();
            // The side bar stays visible even when zoom replaces the body.
            let counter = draws.clone();
            ext.register_view(
                cx,
                View::new("counter").at(SideBar::Left).title("Counter"),
                move |_, cx| cx.new(|_| counter.clone()).into(),
            );
            ext.show_view_at_first(cx, "counter");
            ext.register(cx, "tour.card", &[], |_, _, _, cx| {
                cx.new(|_| EmptyView).into()
            });
            ext.place_root(cx, "root", "yard.row");
            for strip in ["left", "right"] {
                ext.place(cx, strip, "yard.tabs", "root", "children");
            }
            for (node, strip) in [("first", "left"), ("second", "left"), ("third", "right")] {
                ext.place(cx, node, "tour.card", strip, "children");
            }
            ext.named_layout(cx, "tour.single", |layout| layout.set_hidden("right", true));
            ext
        });
        async fn open(cx: &mut TestAppContext) -> AnyWindowHandle {
            let handle = cx
                .update(|cx| cx.open_window(Default::default(), shell::new_shell))
                .await
                .unwrap()
                .into();
            cx.simulate_window_resize(handle, size(px(1200.), px(800.)));
            handle
        }
        let b = open(cx).await;
        let a = open(cx).await;
        a.update(cx, |_, window, _| window.activate_window())
            .unwrap();
        let windows = Self { ext, a, b, draws };
        windows.assert_both(cx, "opening");
        windows
    }

    fn take_draws(&self, cx: &TestAppContext) -> [usize; 2] {
        // Run pending frame callbacks without forcing a draw that would mask a missed refresh.
        cx.run_until_parked();
        cx.update(|cx| {
            for handle in cx.windows() {
                handle
                    .update(cx, |_, window, cx| window.simulate_next_frame(cx))
                    .unwrap();
            }
        });
        cx.run_until_parked();
        let counts = self.draws.0.take();
        [self.a, self.b].map(|handle| counts.get(&handle.window_id()).copied().unwrap_or_default())
    }

    fn assert_local(&self, cx: &TestAppContext) {
        let [a, b] = self.take_draws(cx);
        assert!(a > 0, "A did not redraw");
        assert_eq!(b, 0, "B redrew after a change in A");
    }

    fn assert_both(&self, cx: &TestAppContext, change: &str) {
        let [a, b] = self.take_draws(cx);
        assert!(a > 0 && b > 0, "{change} drew A {a} times and B {b} times");
    }

    fn drop_tab(&self, cx: &TestAppContext, to: Point<Pixels>) {
        let mut visual = VisualTestContext::from_window(self.a, cx);
        let from = visual.debug_bounds("TAB-first").unwrap().center();
        visual.simulate_mouse_move(from, None, Default::default());
        visual.simulate_mouse_down(from, MouseButton::Left, Default::default());
        visual.simulate_mouse_move(
            point(from.x + px(5.), from.y),
            MouseButton::Left,
            Default::default(),
        );
        visual.simulate_mouse_move(to, MouseButton::Left, Default::default());
        self.take_draws(cx);
        visual.simulate_mouse_up(to, MouseButton::Left, Default::default());
    }

    fn zoom(&self, cx: &mut TestAppContext) {
        let zoomed = self
            .a
            .update(cx, |_, window, cx| {
                self.ext.set_zoomed(window, cx, "left");
                shell::zoomed(window, cx)
            })
            .unwrap();
        assert_eq!(zoomed.as_deref(), Some("left"));
    }
}

#[gpui::test]
async fn reordering_a_tab_redraws_only_its_window(cx: &mut TestAppContext) {
    let windows = Windows::open(cx).await;
    let mut visual = VisualTestContext::from_window(windows.a, cx);
    windows.drop_tab(cx, visual.debug_bounds("TAB-second").unwrap().center());
    assert_eq!(
        windows
            .a
            .update(cx, |_, window, cx| shell::inspect(window, cx))
            .unwrap()[2]
            .id,
        "second"
    );
    windows.assert_local(cx);
}

#[gpui::test]
async fn moving_a_tab_to_another_strip_redraws_only_its_window(cx: &mut TestAppContext) {
    let windows = Windows::open(cx).await;
    let mut visual = VisualTestContext::from_window(windows.a, cx);
    windows.drop_tab(cx, visual.debug_bounds("TABBAR-right").unwrap().center());
    assert_eq!(
        windows
            .a
            .update(cx, |_, window, cx| shell::inspect(window, cx))
            .unwrap()
            .last()
            .unwrap()
            .id,
        "first"
    );
    windows.assert_local(cx);
}

#[gpui::test]
async fn splitting_on_drop_redraws_only_its_window(cx: &mut TestAppContext) {
    let windows = Windows::open(cx).await;
    let right = windows
        .a
        .update(cx, |_, window, cx| shell::node_bounds(window, cx, "right"))
        .unwrap()
        .unwrap();
    windows.drop_tab(cx, point(right.center().x, right.bottom() - px(8.)));
    assert!(
        windows
            .a
            .update(cx, |_, window, cx| shell::node_bounds(
                window, cx, "split-1"
            ))
            .unwrap()
            .is_some()
    );
    windows.assert_local(cx);
}

#[gpui::test]
async fn hiding_a_node_redraws_only_its_window(cx: &mut TestAppContext) {
    let windows = Windows::open(cx).await;
    windows
        .a
        .update(cx, |_, window, cx| {
            windows.ext.set_hidden(window, cx, "right", true)
        })
        .unwrap();
    assert!(
        windows
            .a
            .update(cx, |_, window, cx| shell::is_hidden(window, cx, "right"))
            .unwrap()
    );
    windows.assert_local(cx);
}

#[gpui::test]
async fn zoom_redraws_only_its_window(cx: &mut TestAppContext) {
    let windows = Windows::open(cx).await;
    windows.zoom(cx);
    windows.assert_local(cx);
}

#[gpui::test]
async fn zoom_out_redraws_only_its_window(cx: &mut TestAppContext) {
    let windows = Windows::open(cx).await;
    windows.zoom(cx);
    windows.take_draws(cx);
    windows
        .a
        .update(cx, |_, window, cx| windows.ext.zoom_out(window, cx))
        .unwrap();
    assert!(
        windows
            .a
            .update(cx, |_, window, cx| shell::zoomed(window, cx))
            .unwrap()
            .is_none()
    );
    windows.assert_local(cx);
}

#[gpui::test]
async fn resetting_changes_redraws_only_its_window(cx: &mut TestAppContext) {
    let windows = Windows::open(cx).await;
    windows
        .a
        .update(cx, |_, window, cx| {
            windows.ext.set_hidden(window, cx, "right", true)
        })
        .unwrap();
    assert!(
        windows
            .a
            .update(cx, |_, window, cx| shell::is_hidden(window, cx, "right"))
            .unwrap()
    );
    windows.take_draws(cx);
    windows
        .a
        .update(cx, |_, window, cx| windows.ext.reset_layout(window, cx))
        .unwrap();
    assert!(
        !windows
            .a
            .update(cx, |_, window, cx| shell::is_hidden(window, cx, "right"))
            .unwrap()
    );
    windows.assert_local(cx);
}

#[gpui::test]
async fn resetting_only_zoom_redraws_only_its_window(cx: &mut TestAppContext) {
    let windows = Windows::open(cx).await;
    windows.zoom(cx);
    assert_eq!(
        windows
            .a
            .update(cx, |_, window, cx| shell::user_layer_len(window, cx))
            .unwrap(),
        0
    );
    windows.take_draws(cx);
    windows
        .a
        .update(cx, |_, window, cx| windows.ext.reset_layout(window, cx))
        .unwrap();
    assert!(
        windows
            .a
            .update(cx, |_, window, cx| shell::zoomed(window, cx))
            .unwrap()
            .is_none()
    );
    windows.assert_local(cx);
}

#[gpui::test]
async fn switching_named_layouts_redraws_only_its_window(cx: &mut TestAppContext) {
    let windows = Windows::open(cx).await;
    windows
        .a
        .update(cx, |_, window, cx| {
            windows.ext.show_layout(window, cx, "tour.single");
            assert_eq!(shell::shown_layout(cx, window), "tour.single");
        })
        .unwrap();
    windows.assert_local(cx);
}

#[gpui::test]
async fn shared_changes_redraw_both_windows(cx: &mut TestAppContext) {
    let windows = Windows::open(cx).await;
    cx.update(|cx| windows.ext.set_view_badge(cx, "counter", Some(3)));
    windows.assert_both(cx, "badge");

    cx.update(|cx| {
        windows.ext.register_view(
            cx,
            View::new("extra").at(SideBar::Right).title("Extra"),
            |_, cx| cx.new(|_| EmptyView).into(),
        )
    });
    windows.assert_both(cx, "view registration");

    cx.update(|cx| shell::set_window_title(cx, "Workspace"));
    windows.assert_both(cx, "title");

    cx.update(|cx| shell::set_menus(cx, vec![Menu::new("File")]));
    windows.assert_both(cx, "menus");

    cx.update(|cx| {
        windows.ext.size_hints(
            cx,
            "tour.card",
            SizeHints {
                min: size(rems(8.), rems(8.)),
                preferred: size(None, None),
            },
        )
    });
    windows.assert_both(cx, "size hints");
}

#[gpui::test]
async fn a_tab_close_approved_after_its_window_closed_leaves_the_other_alone(
    cx: &mut TestAppContext,
) {
    let windows = Windows::open(cx).await;
    let pending = Rc::new(Cell::new(None));
    let guard = pending.clone();
    cx.update(|cx| {
        windows
            .ext
            .on_tab_close(cx, "tour.card", move |node, _, cx| {
                assert_eq!(node, "first");
                let (approve, answer) = oneshot::channel();
                guard.set(Some(approve));
                CloseDecision::Wait(cx.spawn(async move |_| answer.await.unwrap()))
            })
    });
    let mut visual = VisualTestContext::from_window(windows.a, cx);
    let tab = visual.debug_bounds("TAB-first").unwrap().center();
    visual.simulate_mouse_down(tab, MouseButton::Middle, Default::default());
    visual.simulate_mouse_up(tab, MouseButton::Middle, Default::default());
    let approve = pending.take().expect("tab close is waiting for approval");
    visual.update(|window, _| window.remove_window());
    windows
        .b
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    windows.take_draws(cx);
    assert_eq!(cx.windows(), [windows.b]);
    let before = windows
        .b
        .update(cx, |_, window, cx| shell::inspect(window, cx))
        .unwrap();
    approve.send(true).unwrap();
    assert_eq!(windows.take_draws(cx)[1], 0);
    assert_eq!(
        windows
            .b
            .update(cx, |_, window, cx| shell::inspect(window, cx))
            .unwrap(),
        before
    );
    assert_eq!(
        windows
            .b
            .update(cx, |_, window, cx| shell::user_layer_len(window, cx))
            .unwrap(),
        0
    );
}
