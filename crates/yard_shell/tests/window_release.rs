use gpui::{
    AppContext, Context, IntoElement, ParentElement, Render, Styled, TestAppContext,
    VisualTestContext, Window, WindowHandle, div, px, size,
};
use std::{cell::RefCell, rc::Rc};
use yard_shell::{self as shell, Extension, Page, Shell, SideBar, Slots, View};

struct Panel {
    name: String,
    slots: Option<Slots>,
}

impl Render for Panel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .children(self.slots.iter().flat_map(|slots| slots.views("children")))
    }
}

fn setup(cx: &TestAppContext) -> Extension {
    cx.update(|cx| {
        yard_ui::init(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        ext.register(cx, "tour.panel", &["children"], |node, slots, _, cx| {
            cx.new(|_| Panel {
                name: node.to_string(),
                slots: Some(slots),
            })
            .into()
        });
        ext.place_root(cx, "root", "tour.panel");
        ext.place(cx, "split", "yard.row", "root", "children");
        ext.place(cx, "tabs", "yard.tabs", "split", "children");
        ext.place(cx, "beside", "tour.panel", "split", "children");
        for node in ["first", "second"] {
            ext.place(cx, node, "tour.panel", "tabs", "children");
        }
        for (name, side) in [("left", SideBar::Left), ("right", SideBar::Right)] {
            ext.register_view(cx, View::new(name).at(side).title(name), move |_, cx| {
                cx.new(|_| Panel {
                    name: name.into(),
                    slots: None,
                })
                .into()
            });
        }
        ext.register_page(cx, Page::new("page").title("Page"), |_, cx| {
            cx.new(|_| Panel {
                name: "page".into(),
                slots: None,
            })
            .into()
        });
        ext
    })
}

async fn open(cx: &mut TestAppContext) -> WindowHandle<Shell> {
    let window = cx
        .update(|cx| cx.open_window(Default::default(), shell::new_shell))
        .await
        .unwrap();
    cx.simulate_window_resize(window.into(), size(px(1400.), px(800.)));
    window
        .update(cx, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    window
}

fn settle_bars(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    visual.update(|window, cx| window.simulate_next_frame(cx));
    visual.run_until_parked();
}

#[gpui::test]
async fn closing_a_window_releases_its_tree_page_and_side_bars(cx: &mut TestAppContext) {
    let ext = setup(cx);
    let survivor = open(cx).await;
    // The snapshot checks all entities with GPUI_LEAK_DETECTION=1. Weak handles also work without it.
    let snapshot = cx.read(|cx| cx.leak_detector_snapshot());
    let panels = Rc::new(RefCell::new(Vec::new()));
    let observed = panels.clone();
    let _subscription = cx.read(|cx| {
        cx.observe_new::<Panel>(move |panel, _, cx| {
            observed
                .borrow_mut()
                .push((panel.name.clone(), cx.entity().downgrade()));
        })
    });
    let closing = open(cx).await;
    let root = closing.root(cx).unwrap().downgrade();
    let mut visual = VisualTestContext::from_window(closing.into(), cx);
    assert!(visual.debug_bounds("TAB-second").is_some());
    visual.update(|window, cx| {
        ext.show_view(window, cx, "left");
        ext.show_view(window, cx, "right");
    });
    settle_bars(&mut visual);
    assert!(visual.debug_bounds("yard-left-side-bar").is_some());
    visual.update(|window, cx| ext.toggle_view(window, cx, "left"));
    settle_bars(&mut visual);
    assert!(visual.debug_bounds("yard-left-side-bar").is_none());
    visual.update(|window, cx| ext.show_view(window, cx, "left"));
    visual.update(|window, cx| ext.open_page(window, cx, "page"));
    settle_bars(&mut visual);
    assert!(visual.debug_bounds("yard-left-side-bar").is_some());
    assert!(visual.debug_bounds("yard-right-side-bar").is_some());
    assert_eq!(
        visual.update(|window, cx| shell::open_pages(window, cx)),
        ["page"]
    );
    for name in ["root", "beside", "first", "second", "left", "right", "page"] {
        assert!(
            panels
                .borrow()
                .iter()
                .any(|(id, weak)| id == name && weak.upgrade().is_some()),
            "missing {name}"
        );
    }

    visual.update(|window, _| window.remove_window());
    cx.run_until_parked();
    root.assert_released();
    for (_, panel) in panels.take() {
        panel.assert_released();
    }
    cx.read(|cx| cx.assert_no_new_leaks(&snapshot));

    let mut visual = VisualTestContext::from_window(survivor.into(), cx);
    visual.update(|window, _| window.activate_window());
    cx.run_until_parked();
    assert!(visual.debug_bounds("TAB-second").is_some());
    visual.update(|window, cx| ext.set_hidden(window, cx, "second", true));
    cx.run_until_parked();
    assert!(visual.debug_bounds("TAB-second").is_none());
    assert!(visual.debug_bounds("TAB-first").is_some());
}

#[gpui::test]
async fn slots_kept_by_a_component_are_empty_after_close(cx: &mut TestAppContext) {
    setup(cx);
    let kept = Rc::new(RefCell::new(None));
    let captured = kept.clone();
    let _subscription = cx.read(|cx| {
        cx.observe_new::<Panel>(move |panel, _, _| {
            if panel.name == "root" {
                *captured.borrow_mut() = panel.slots.clone();
            }
        })
    });
    let window = open(cx).await;
    let slots = kept.take().unwrap();
    assert_eq!(slots.nodes("children")[0].as_str(), "split");
    let split = slots.views("children")[0].downgrade();
    window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert!(slots.nodes("children").is_empty());
    assert!(slots.views("children").is_empty());
    assert!(split.upgrade().is_none());
}
