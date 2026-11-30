//! Wraps Zed's `ui` crate at revision
//! ddb90e5e89d346f21847281727e1644b8bb2cc37, licensed GPL-3.0-or-later.
//! Copyright Zed Industries, Inc.

use crate::{
    ButtonSize, Icon, IconButton, IconButtonShape, IconId, IconName, IconSize, TextColor,
    title_bar::window_drag_area,
    toolbar::{Activate, RovingGroup, RovingKind, roving_member},
};
use gpui::{
    AnyElement, AnyView, App, AppContext, Bounds, ContentMask, Context, Div, Element, ElementId,
    FocusHandle, GlobalElementId, Hsla, InspectorElementId, InteractiveElement, IntoElement,
    LayoutId, MouseButton, ParentElement, Pixels, Render, RenderOnce, Role, ScrollHandle,
    SharedString, Stateful, StatefulInteractiveElement, Styled, Window, div,
    prelude::FluentBuilder, px,
};
use std::rc::Rc;
use ui::{LabelCommon, Toggleable};

/// The height a tab bar gives itself, as Zed's `TabBar` does.
pub fn tab_bar_height(cx: &App) -> Pixels {
    ui::Tab::container_height(cx)
}

/// The accessible name of a tab's close button.
fn tab_close_label(label: &str, cx: &App) -> SharedString {
    yard_i18n::t_with(cx, "yard_ui.close_named", &[("label", label)])
}

type OnClick = Activate;
type OnClose = Rc<dyn Fn(&mut Window, &mut App)>;
type TabModifier = Box<dyn FnOnce(ui::Tab) -> ui::Tab>;
type BarModifier = Box<dyn Fn(Stateful<Div>) -> Stateful<Div>>;

struct DragPreview(AnyView);

impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.0.clone()
    }
}

/// A tab with a label, selection state, click handler, optional close button, and drag-and-drop hooks.
#[derive(IntoElement)]
pub struct Tab {
    id: ElementId,
    label: SharedString,
    selected: bool,
    icon: Option<IconId>,
    on_click: Option<OnClick>,
    on_close: Option<OnClose>,
    modifiers: Vec<TabModifier>,
}

impl Tab {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            selected: false,
            icon: None,
            on_click: None,
            on_close: None,
            modifiers: Vec::new(),
        }
    }

    pub fn icon(mut self, icon: impl Into<IconId>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn on_click(mut self, on_click: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(on_click));
        self
    }

    pub fn on_close(mut self, on_close: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(on_close));
        self
    }

    pub fn on_drag<T: 'static>(
        mut self,
        value: T,
        preview: impl Fn(&T, &mut Window, &mut App) -> AnyView + 'static,
    ) -> Self {
        self.modifiers.push(Box::new(move |tab| {
            tab.on_drag(value, move |value, _, window, cx| {
                let view = preview(value, window, cx);
                cx.new(|_| DragPreview(view))
            })
        }));
        self
    }

    pub fn on_drop<T: 'static>(
        mut self,
        handler: impl Fn(&T, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.modifiers.push(Box::new(move |tab| {
            tab.drag_over::<T>(|style, _, _, cx| style.bg(crate::palette(cx).drop_target))
                .on_drop(handler)
        }));
        self
    }

    fn element(
        self,
        position: ui::TabPosition,
        index: usize,
        accessibility_active: bool,
        cx: &App,
    ) -> ui::Tab {
        let icon_id = self.id.clone();
        let content = ui::h_flex()
            .gap_1()
            .children(self.icon.map(|icon| {
                div()
                    .debug_selector(move || format!("ICON-{icon_id}"))
                    .child(
                        Icon::new(icon)
                            .size(IconSize::Small)
                            .color(TextColor::Muted),
                    )
            }))
            .child(
                ui::Label::new(self.label.clone())
                    .single_line()
                    .color(if self.selected {
                        ui::Color::Default
                    } else {
                        ui::Color::Muted
                    }),
            );
        let close_id = self.id.clone();
        let tab = ui::Tab::new(self.id)
            .role(Role::Tab)
            .aria_label(self.label.clone())
            .aria_selected(self.selected)
            .aria_position_in_set(index)
            .position(position)
            .toggle_state(self.selected)
            .child(content);
        let mut tab = match self.on_click {
            Some(on_click) => tab.on_click(move |_, window, cx| on_click(window, cx)),
            None => tab,
        };
        if let Some(on_close) = self.on_close {
            let close = on_close.clone();
            let button = IconButton::new("close tab", IconName::Close)
                .with_parent_focus()
                .aria_label(tab_close_label(&self.label, cx))
                .shape(IconButtonShape::Square)
                .icon_color(TextColor::Muted)
                .size(ButtonSize::None)
                .icon_size(IconSize::Small)
                .tooltip(crate::Tooltip::text(yard_i18n::t(cx, "yard_ui.close_tab")))
                .on_click(move |window, cx| {
                    cx.stop_propagation();
                    close(window, cx);
                });
            // GPUI dispatches accessibility clicks through the button hitbox.
            let button = if accessibility_active {
                button
            } else {
                button.visible_on_hover()
            };
            tab = tab
                .end_slot(
                    div()
                        .debug_selector(move || format!("CLOSE-{close_id}"))
                        .child(button),
                )
                .on_aux_click(move |event, window, cx| {
                    if event.is_middle_click() {
                        cx.stop_propagation();
                        on_close(window, cx);
                    }
                });
        }
        for modify in self.modifiers {
            tab = modify(tab);
        }
        tab
    }
}

impl RenderOnce for Tab {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        self.element(ui::TabPosition::First, 0, window.is_a11y_active(), cx)
    }
}

#[derive(IntoElement)]
struct BarTab {
    tab: Tab,
    position: ui::TabPosition,
    index: usize,
    tab_stop: bool,
    height: Option<Pixels>,
    top_left: Pixels,
    mouse_focus: Option<FocusHandle>,
}

impl RenderOnce for BarTab {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = crate::button::control_focus(&self.tab.id, window, cx);
        let focus = roving_member(
            RovingKind::Tabs,
            focus,
            true,
            self.tab_stop,
            self.tab.on_click.clone(),
        );
        let tab = self
            .tab
            .element(self.position, self.index, window.is_a11y_active(), cx);
        let tab = tab
            .track_focus(&focus)
            .on_any_mouse_down(move |_, window, cx| {
                if !window.default_prevented() {
                    if let Some(focus) = &self.mouse_focus {
                        focus.focus(window, cx);
                    }
                    window.prevent_default();
                }
            })
            .render(window, cx)
            .when_some(self.height, |tab, height| {
                tab.h(height)
                    .flex_none()
                    .flex()
                    .items_center()
                    .rounded_tl(self.top_left)
            });
        div().relative().flex_none().child(tab).when(
            focus.is_focused(window) && window.last_input_was_keyboard(),
            |tab| {
                tab.child(
                    crate::button::focus_ring(cx).when(self.top_left > Pixels::ZERO, |ring| {
                        ring.rounded_tl(self.top_left)
                    }),
                )
            },
        )
    }
}

#[derive(IntoElement)]
struct DragArea {
    target: Stateful<Div>,
    id: ElementId,
}

impl RenderOnce for DragArea {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        window_drag_area(self.target, self.id, true, window, cx)
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
    }
}

struct CaptionRow {
    height: Pixels,
    reserve: [Pixels; 2],
    background: Hsla,
    corners: [Pixels; 2],
}

/// Clips both paint and input where scrolled content crosses a rounded corner.
struct CornerClip {
    child: AnyElement,
    scroll: ScrollHandle,
    radii: [Pixels; 2],
    region: CornerRegion,
}

enum CornerRegion {
    Tabs,
    LeadingClearance,
    TrailingClearance,
}

impl IntoElement for CornerClip {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for CornerClip {
    type RequestLayoutState = ();
    type PrepaintState = ContentMask<Pixels>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        // The viewport clamps the offset before prepainting its children.
        let offset = self.scroll.offset().x;
        let max_offset = self.scroll.max_offset().x;
        // At the ends of the scroll range, the first tab and the blank tail
        // can paint their own curves. In between, clip the affected edge.
        let mut bounds = self.scroll.bounds();
        let left = if offset < Pixels::ZERO {
            self.radii[0]
        } else {
            Pixels::ZERO
        };
        let right = if offset > -max_offset {
            self.radii[1]
        } else {
            Pixels::ZERO
        };
        match self.region {
            CornerRegion::Tabs => {
                bounds.origin.x += left;
                bounds.size.width = (bounds.size.width - left - right).max(Pixels::ZERO);
            }
            CornerRegion::LeadingClearance => bounds.size.width = left,
            CornerRegion::TrailingClearance => {
                bounds.origin.x = bounds.right() - right;
                bounds.size.width = right;
            }
        }
        let mask = ContentMask { bounds };
        window.with_content_mask(Some(mask), |window| self.child.prepaint(window, cx));
        mask
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        mask: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_content_mask(Some(*mask), |window| self.child.paint(window, cx));
    }
}

/// A bar that arranges its tabs around the selected one.
#[derive(IntoElement)]
pub struct TabBar {
    id: ElementId,
    tabs: Vec<Tab>,
    drop_handlers: Vec<BarModifier>,
    scroll_handle: Option<ScrollHandle>,
    caption: Option<CaptionRow>,
    end_children: Vec<AnyElement>,
    mouse_focus: Option<FocusHandle>,
}

impl TabBar {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            tabs: Vec::new(),
            drop_handlers: Vec::new(),
            scroll_handle: None,
            caption: None,
            end_children: Vec::new(),
            mouse_focus: None,
        }
    }

    /// Lays the tabs in a row that scrolls along `handle`, as Zed's `TabBar` does.
    pub fn track_scroll(mut self, handle: &ScrollHandle) -> Self {
        self.scroll_handle = Some(handle.clone());
        self
    }

    /// Adds an element at the bar's end, after the scrolling row, spaced as
    /// Zed's `TabBar` end slot.
    pub fn end_child(mut self, child: impl IntoElement) -> Self {
        self.end_children.push(child.into_any_element());
        self
    }

    /// Reserves space at the start and end and makes the blank area a window drag target.
    pub fn window_drag_area(
        mut self,
        height: Pixels,
        reserve: [Pixels; 2],
        background: Hsla,
    ) -> Self {
        self.caption = Some(CaptionRow {
            height,
            reserve,
            background,
            corners: [Pixels::ZERO; 2],
        });
        self
    }

    /// Rounds the caption row where it meets a window corner.
    pub fn round_top_corner(mut self, left: bool, radius: Pixels) -> Self {
        if let Some(caption) = &mut self.caption {
            caption.corners[usize::from(!left)] = radius;
        }
        self
    }

    pub fn tabs(mut self, tabs: Vec<Tab>) -> Self {
        self.tabs = tabs;
        self
    }

    /// Focuses the owning pane on a mouse press, keeping tab focus for keyboard navigation.
    pub fn focus_on_mouse_down(mut self, focus: FocusHandle) -> Self {
        self.mouse_focus = Some(focus);
        self
    }

    pub fn on_drop<T: 'static>(
        mut self,
        handler: impl Fn(&T, &mut Window, &mut App) + 'static,
    ) -> Self {
        let handler = Rc::new(handler);
        self.drop_handlers.push(Box::new(move |bar| {
            let handler = handler.clone();
            bar.drag_over::<T>(|style, _, _, cx| style.bg(crate::palette(cx).drop_target))
                .on_drop(move |value, window, cx| handler(value, window, cx))
        }));
        self
    }

    fn element(self, cx: &App) -> RovingGroup {
        let selected_index = self.tabs.iter().position(|tab| tab.selected).unwrap_or(0);
        let count = self.tabs.len();
        let bar_id = self.id.clone();
        let height = self.caption.as_ref().map(|caption| caption.height);
        let corners = self
            .caption
            .as_ref()
            .map_or([Pixels::ZERO; 2], |caption| caption.corners);
        let tab_corners = self.caption.as_ref().map_or([Pixels::ZERO; 2], |caption| {
            std::array::from_fn(|side| {
                if caption.reserve[side] == Pixels::ZERO
                    && (side == 0 || self.end_children.is_empty())
                {
                    corners[side]
                } else {
                    Pixels::ZERO
                }
            })
        });
        let tabs = self.tabs.into_iter().enumerate().map(|(index, tab)| {
            let position = if index == 0 {
                ui::TabPosition::First
            } else if index == count - 1 {
                ui::TabPosition::Last
            } else {
                ui::TabPosition::Middle(index.cmp(&selected_index))
            };
            BarTab {
                tab,
                position,
                index,
                tab_stop: index == selected_index,
                height,
                top_left: if index == 0 {
                    tab_corners[0]
                } else {
                    Pixels::ZERO
                },
                mouse_focus: self.mouse_focus.clone(),
            }
        });
        let drop_target = |element| {
            self.drop_handlers
                .iter()
                .fold(element, |target, modify| modify(target))
        };
        let blank = if self.drop_handlers.is_empty() && self.caption.is_none() {
            None
        } else {
            Some(drop_target(
                div()
                    .id("tab_bar_drop_target")
                    .debug_selector({
                        let bar_id = bar_id.clone();
                        move || format!("TABBAR-{bar_id}")
                    })
                    .min_w_6()
                    .h(height.unwrap_or_else(|| tab_bar_height(cx)))
                    .flex_grow(1.)
                    .rounded_tr(tab_corners[1])
                    .child(""),
            ))
        };
        let bar = if let Some(caption) = self.caption {
            let [start, end] = caption.reserve;
            let scroll = if tab_corners == [Pixels::ZERO; 2] {
                self.scroll_handle
            } else {
                Some(self.scroll_handle.unwrap_or_default())
            };
            let clip = |child: AnyElement, region| match &scroll {
                Some(scroll) if tab_corners != [Pixels::ZERO; 2] => CornerClip {
                    child,
                    region,
                    scroll: scroll.clone(),
                    radii: tab_corners,
                }
                .into_any_element(),
                _ => child,
            };
            let viewport = div()
                .id("tabs")
                .flex()
                .flex_1()
                .min_w_0()
                .overflow_x_scroll()
                .when_some(scroll.as_ref(), |row, handle| row.track_scroll(handle))
                .children(tabs.map(|tab| clip(tab.into_any_element(), CornerRegion::Tabs)))
                .children(blank.map(|target| {
                    clip(
                        DragArea { target, id: bar_id }.into_any_element(),
                        CornerRegion::Tabs,
                    )
                }));
            let clearance = |id: &'static str, width, leading| DragArea {
                id: id.into(),
                target: drop_target(div().id(id).absolute().top_0().h_full().w(width).map(
                    |area| {
                        if leading {
                            area.left_0().rounded_tl(corners[0])
                        } else {
                            area.right_0().rounded_tr(corners[1])
                        }
                    },
                )),
            };
            // Keep the scroll viewport between the fixed caption reserves.
            // The background spans the row, including the caption buttons.
            div()
                .relative()
                .flex()
                .w_full()
                .h(caption.height)
                .pl(start)
                .pr(end)
                .bg(caption.background)
                .rounded_tl(corners[0])
                .rounded_tr(corners[1])
                .child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .h(px(1.))
                        .bg(crate::palette(cx).border),
                )
                .when(start > Pixels::ZERO, |row| {
                    row.child(clearance("leading-caption-clearance", start, true))
                })
                .child(viewport)
                .when(tab_corners[0] > Pixels::ZERO, |row| {
                    row.child(clip(
                        clearance("leading-corner-clearance", tab_corners[0], true)
                            .into_any_element(),
                        CornerRegion::LeadingClearance,
                    ))
                })
                .when(tab_corners[1] > Pixels::ZERO, |row| {
                    row.child(clip(
                        clearance("trailing-corner-clearance", tab_corners[1], false)
                            .into_any_element(),
                        CornerRegion::TrailingClearance,
                    ))
                })
                .when(end > Pixels::ZERO, |row| {
                    row.child(clearance("trailing-caption-clearance", end, false))
                })
                .when(!self.end_children.is_empty(), |row| {
                    row.child(
                        crate::h_flex()
                            .flex_none()
                            .px_1p5()
                            .gap_1()
                            .children(self.end_children),
                    )
                })
                .into_any_element()
        } else {
            let bar = ui::TabBar::new("tabs")
                .children(tabs)
                .children(blank)
                .end_children(self.end_children);
            let bar = match &self.scroll_handle {
                Some(handle) => bar.track_scroll(handle),
                None => bar,
            };
            bar.into_any_element()
        };
        let bar = div()
            .id(self.id)
            .tab_group()
            .role(Role::TabList)
            // The AT-SPI and UI Automation adapters look up the count on ancestors.
            .aria_size_of_set(count)
            .flex()
            .flex_none()
            .w_full()
            .child(bar);
        RovingGroup::new(bar, RovingKind::Tabs, true)
    }
}

impl RenderOnce for TabBar {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        self.element(cx)
    }
}

#[cfg(test)]
mod tests;
