use super::with_bars;
use gpui::{
    App, AppContext, Bounds, Context, Global, IntoElement, ParentElement, Pixels, Render, Styled,
    Window, canvas, px,
};
use std::{cell::RefCell, collections::BTreeMap};
use yard_shell::Extension;

type PaintBounds = (Bounds<Pixels>, Bounds<Pixels>);

#[derive(Default)]
struct PaintLog(RefCell<BTreeMap<String, PaintBounds>>);
impl Global for PaintLog {}

struct Wide(String);

impl Render for Wide {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let id = self.0.clone();
        gpui::div().w(px(600.)).h(px(20.)).flex_shrink_0().child(
            canvas(
                |_, _, _| {},
                move |element, (), window, cx| {
                    let clipped = element.intersect(&window.content_mask().bounds);
                    cx.global::<PaintLog>()
                        .0
                        .borrow_mut()
                        .insert(id.clone(), (element, clipped));
                },
            )
            .size_full(),
        )
    }
}

pub(super) fn wide_items(cx: &mut App, ext: &Extension) {
    with_bars(cx, ext);
    cx.set_global(PaintLog::default());
    ext.register(cx, "probe.wide", &[], |node, _, _, cx| {
        cx.new(|_| Wide(node.to_string())).into()
    });
    for (id, parent, slot) in [
        ("wide-title-left", "title_bar", "left"),
        ("wide-title-right", "title_bar", "right"),
        ("wide-status-left", "status_bar", "left"),
        ("wide-status-right", "status_bar", "right"),
    ] {
        ext.place(cx, id, "probe.wide", parent, slot);
    }
}

pub(super) fn paint(cx: &App, id: &str) -> PaintBounds {
    cx.global::<PaintLog>().0.borrow()[id]
}
