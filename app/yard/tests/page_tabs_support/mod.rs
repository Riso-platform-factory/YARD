#![allow(dead_code)]
use crate::{pages::*, window_bars_support::*};
use gpui::{
    App, AppContext, FocusHandle, Global, InteractiveElement, IntoElement, ParentElement, Render,
    StatefulInteractiveElement, Styled, TestAppContext, VisualTestContext, div,
};
use std::collections::BTreeMap;
use yard_shell::Extension;

#[cfg(target_os = "macos")]
pub const CLOSE_KEY: &str = "cmd-w";
#[cfg(not(target_os = "macos"))]
pub const CLOSE_KEY: &str = "ctrl-w";

pub fn select(visual: &mut VisualTestContext, id: &str) {
    let selector: &'static str = Box::leak(format!("page-tab:{id}").into_boxed_str());
    let tab = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}: page tabs must be drawn"));
    visual.simulate_click(tab.center(), Default::default());
    visual.run_until_parked();
}

pub fn middle(visual: &mut VisualTestContext, selector: &'static str) {
    let at = bounds(visual, selector).center();
    visual.simulate_mouse_down(at, gpui::MouseButton::Middle, Default::default());
    visual.simulate_mouse_up(at, gpui::MouseButton::Middle, Default::default());
    visual.run_until_parked();
}

pub fn assert_order(visual: &mut VisualTestContext, ids: &[&str]) {
    let mut right = None;
    for id in ids {
        let tab = visual
            .debug_bounds(Box::leak(format!("page-tab:{id}").into_boxed_str()))
            .unwrap_or_else(|| panic!("missing page-tab:{id}"));
        if let Some(right) = right {
            assert!(right <= tab.left(), "tab order: {ids:?}");
        }
        right = Some(tab.right());
    }
}

type PageControls = BTreeMap<&'static str, [FocusHandle; 2]>;
#[derive(Default)]
struct Controls(PageControls);
impl Global for Controls {}
struct Form([FocusHandle; 2]);
impl Render for Form {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .children(self.0.iter().enumerate().map(|(index, focus)| {
                div()
                    .id(index)
                    .role(gpui::Role::Button)
                    .track_focus(focus)
                    .w_20()
                    .h_8()
            }))
    }
}
pub fn focus_pages(cx: &mut App, ext: &Extension) {
    counted_root(cx, ext);
    for (id, title) in PAGES {
        ext.register_page(cx, Page::new(id).title(title), move |_, cx| {
            let handles = [
                cx.focus_handle().tab_index(0).tab_stop(true),
                cx.focus_handle().tab_index(0).tab_stop(true),
            ];
            cx.default_global::<Controls>()
                .0
                .insert(id, handles.clone());
            cx.new(|_| Form(handles)).into()
        });
    }
}
pub fn control(cx: &TestAppContext, id: &'static str, index: usize) -> FocusHandle {
    cx.read(|cx| cx.global::<Controls>().0[id][index].clone())
}
pub fn assert_focused(
    visual: &mut VisualTestContext,
    cx: &TestAppContext,
    id: &'static str,
    index: usize,
) {
    let focus = control(cx, id, index);
    assert!(
        visual.update(|window, _| focus.is_focused(window)),
        "{id} control {index} must have focus"
    );
}

type TabPaint = Vec<(gpui::Background, gpui::Hsla)>;
pub fn paint(visual: &mut VisualTestContext, selector: &'static str) -> TabPaint {
    let tab = bounds(visual, selector);
    visual.update(|window, _| {
        let scale = window.scale_factor();
        window
            .painted_quads()
            .into_iter()
            .filter_map(|quad| {
                let rect = quad.bounds.map(|edge| gpui::px(edge.as_f32() / scale));
                let overlap = rect.intersect(&tab).size;
                (overlap.width > gpui::px(0.)
                    && overlap.height > gpui::px(0.)
                    && rect.size.width <= tab.size.width + gpui::px(2.))
                .then_some((quad.background, quad.border_color))
            })
            .collect()
    })
}
