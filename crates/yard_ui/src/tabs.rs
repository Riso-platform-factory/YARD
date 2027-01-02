//! Wraps Zed's `ui` crate at revision
//! ddb90e5e89d346f21847281727e1644b8bb2cc37, licensed GPL-3.0-or-later.
//! Copyright Zed Industries, Inc.

use crate::{
    ButtonSize, ContextMenuExt, Icon, IconButton, IconButtonShape, IconId, IconName, IconSize,
    Menu, TextColor,
    toolbar::{Activate, RovingGroup, RovingKind, roving_member},
};
use gpui::{
    AnyElement, AnyView, App, AppContext, Context, Div, ElementId, FocusHandle, InteractiveElement,
    IntoElement, ParentElement, Pixels, Render, RenderOnce, Role, ScrollHandle, SharedString,
    Stateful, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder,
};
use std::rc::Rc;
use ui::Toggleable;

const TITLE_WIDTH: gpui::Rems = gpui::rems(12.);

fn title_overflows(title: &SharedString, window: &Window, cx: &App) -> bool {
    let text = ui::utils::replace_control_characters_remapping_offsets(title, &mut [])
        .map(SharedString::from)
        .unwrap_or_else(|| title.clone());
    let size = crate::LabelSize::Default
        .rems()
        .to_pixels(window.rem_size());
    let mut run = window.text_style().to_run(text.len());
    run.font.weight = theme::theme_settings(cx).ui_font(cx).weight;
    window
        .text_system()
        .shape_line(text, size, &[run], None)
        .width()
        > TITLE_WIDTH.to_pixels(window.rem_size())
}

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
type TabModifier = Box<dyn FnOnce(Stateful<Div>) -> Stateful<Div>>;
type BarModifier = Box<dyn Fn(Stateful<Div>) -> Stateful<Div>>;

/// Preserves the pinned tab bar's layout and interactions while letting its parent paint.
#[derive(IntoElement)]
struct TransparentTabBar(ui::TabBar);

impl RenderOnce for TransparentTabBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let mut element = self.0.render(window, cx).into_element();
        if let Some(root) = crate::button::stateful_div_mut(&mut element, "tabs", cx) {
            root.style().background = None;
        }
        element.into_any_element()
    }
}

fn tab_background(
    mut tab: Stateful<Div>,
    selected: bool,
    transparent: bool,
    forced: bool,
) -> Stateful<Div> {
    if transparent && !selected && !forced {
        tab.style().background = None;
    }
    tab
}

struct DragPreview(AnyView);

impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.0.clone()
    }
}

/// The edge of a tab where a drop would insert the dragged tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabDropSide {
    Left,
    Right,
}

/// A tab with a label, selection state, click handler, optional close button, and drag-and-drop hooks.
#[derive(IntoElement)]
pub struct Tab {
    id: ElementId,
    label: SharedString,
    field: crate::button::FieldAccessibility,
    selected: bool,
    edited: bool,
    icon: Option<IconId>,
    on_click: Option<OnClick>,
    on_close: Option<OnClose>,
    selectors: Option<(SharedString, SharedString)>,
    caption_control: bool,
    close_label: Option<SharedString>,
    show_selected_close: bool,
    transparent_background: bool,
    /// The strip a caption control scrolls with the wheel, on Windows.
    caption_scroll: Option<ScrollHandle>,
    tooltip: Option<TabModifier>,
    modifiers: Vec<TabModifier>,
}

impl Tab {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            field: Default::default(),
            selected: false,
            edited: false,
            icon: None,
            on_click: None,
            on_close: None,
            selectors: None,
            caption_control: false,
            close_label: None,
            show_selected_close: false,
            transparent_background: false,
            caption_scroll: None,
            tooltip: None,
            modifiers: Vec::new(),
        }
    }

    pub fn field_accessibility(mut self, description: Option<SharedString>, invalid: bool) -> Self {
        self.field = crate::button::FieldAccessibility {
            description,
            invalid,
        };
        self
    }

    pub fn tooltip(mut self, tooltip: impl Fn(&mut Window, &mut App) -> AnyView + 'static) -> Self {
        self.tooltip = Some(Box::new(move |tab| tab.tooltip(tooltip)));
        self
    }

    /// Shows the parent surface behind an unselected tab, preserving forced colors.
    pub fn transparent_background(mut self) -> Self {
        self.transparent_background = true;
        self
    }

    pub fn icon(mut self, icon: impl Into<IconId>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Marks the tab as holding work that is not saved.
    pub fn edited(mut self, edited: bool) -> Self {
        self.edited = edited;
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

    pub fn context_menu(
        mut self,
        build: impl Fn(Menu, &mut Window, &mut App) -> Menu + 'static,
    ) -> Self {
        self.modifiers
            .push(Box::new(move |tab| tab.context_menu(build)));
        self
    }

    /// Debug selectors for the tab and its close button, in place of the defaults.
    pub fn debug_selectors(
        mut self,
        tab: impl Into<SharedString>,
        close: impl Into<SharedString>,
    ) -> Self {
        self.selectors = Some((tab.into(), close.into()));
        self
    }

    /// Makes the tab a control in a window's title bar: a press on it does not
    /// move or maximize the window, and on Windows it masks the native caption.
    pub fn caption_control(mut self) -> Self {
        self.caption_control = true;
        self
    }

    /// Overrides the accessible close name for a specialized tab.
    pub fn close_label(mut self, label: impl Into<SharedString>) -> Self {
        self.close_label = Some(label.into());
        self
    }

    /// Keeps a selected page tab's close button visible without hovering.
    pub fn show_close_when_selected(mut self) -> Self {
        self.show_selected_close = true;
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

    pub fn drop_side<T: 'static>(
        mut self,
        side: impl Fn(&T, &App) -> Option<TabDropSide> + 'static,
    ) -> Self {
        self.modifiers.push(Box::new(move |tab| {
            // The pinned tab uses different borders and padding at each position.
            // An absolute child leaves those edges and the content in place.
            let edge = Rc::new(std::cell::Cell::new(None));
            let paint = edge.clone();
            tab.drag_over::<T>(move |style, value, _, cx| {
                edge.set(side(value, cx));
                style
            })
            .child(
                gpui::canvas(
                    |_, _, _| (),
                    move |mut bounds, (), window, cx| {
                        let Some(side) = paint.take() else { return };
                        let Some(color) = crate::color("drop_target_border", cx) else {
                            return;
                        };
                        let width = gpui::px(2.); // ui-rules: fixed-width tab drop indicator, as in Zed.
                        if side == TabDropSide::Right {
                            bounds.origin.x = bounds.right() - width;
                        }
                        bounds.size.width = width;
                        window.paint_quad(gpui::fill(bounds, color));
                    },
                )
                .absolute()
                .inset_0()
                .size_full(),
            )
        }));
        self
    }

    fn element(
        self,
        position: ui::TabPosition,
        index: usize,
        palette: Option<crate::forced_colors::SystemPalette>,
        window: &mut Window,
        cx: &mut App,
    ) -> (Stateful<Div>, crate::button::FieldAccessibility) {
        let icon_id = self.id.clone();
        let content = ui::h_flex()
            .gap_1()
            .when(self.on_close.is_some(), |row| row.pr_0p5())
            .when_some(palette, |content, p| {
                content.text_color(gpui::Hsla::from(if self.selected {
                    p.highlight_text
                } else {
                    p.window_text
                }))
            })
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
                div().max_w(TITLE_WIDTH).child(
                    crate::Label::new(self.label.clone())
                        .color(if self.selected {
                            TextColor::Default
                        } else {
                            TextColor::Muted
                        })
                        .truncate(),
                ),
            );
        let close_selector = self.selectors.as_ref().map_or_else(
            || format!("CLOSE-{}", self.id),
            |(_, close)| close.to_string(),
        );
        let tab_selector = self.selectors.map(|(tab, _)| tab);
        let tab = ui::Tab::new(self.id.clone())
            .role(Role::Tab)
            .aria_label(self.label.clone())
            .aria_selected(self.selected)
            .aria_position_in_set(index + 1)
            .position(position)
            .toggle_state(self.selected)
            .child(content);
        let tab = match tab_selector {
            Some(selector) => tab.debug_selector(move || selector.to_string()),
            None => tab,
        };
        let tab = if self.caption_control {
            let scroll = self.caption_scroll.clone();
            tab.on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                // On Windows the tab masks the native caption for clicks. Its
                // mask also hides the strip behind it from the wheel, so the
                // tab scrolls the strip itself.
                .when(cfg!(target_os = "windows"), |tab| {
                    tab.occlude().when_some(scroll, |tab, scroll| {
                        tab.on_scroll(move |event, window, cx| {
                            let delta = event.delta.pixel_delta(window.line_height());
                            let step = if delta.x == gpui::Pixels::ZERO {
                                delta.y
                            } else {
                                delta.x
                            };
                            if step != gpui::Pixels::ZERO {
                                let mut offset = scroll.offset();
                                offset.x += step;
                                scroll.set_offset(offset);
                                window.refresh();
                                cx.stop_propagation();
                            }
                        })
                    })
                })
        } else {
            tab
        };
        let edited_id = self.id.clone();
        let mut tab = match self.on_click {
            Some(on_click) => {
                let click = move |window: &mut Window, cx: &mut App| {
                    let _group = tracing::debug_span!("tab-click", id = %self.id).entered();
                    on_click(window, cx);
                };
                let mouse_click = click.clone();
                tab.on_click(move |_, window, cx| mouse_click(window, cx))
                    .on_a11y_action(gpui::accesskit::Action::Click, move |_, window, cx| {
                        click(window, cx)
                    })
            }
            None => tab,
        };
        if let Some(on_close) = self.on_close {
            let close = on_close.clone();
            let button = IconButton::new("close tab", IconName::Close)
                .with_parent_focus()
                .aria_label(
                    self.close_label
                        .unwrap_or_else(|| tab_close_label(&self.label, cx)),
                )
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
            let button = if window.is_a11y_active() || self.selected && self.show_selected_close {
                button
            } else {
                button.visible_on_hover()
            };
            // Zed centers the scaled close button in a fixed-width slot.
            tab = tab
                .end_slot(
                    div()
                        .mr_0p5()
                        .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                            window.prevent_default()
                        })
                        .debug_selector(move || close_selector)
                        .child(button),
                )
                .on_aux_click(move |event, window, cx| {
                    if event.is_middle_click() {
                        cx.stop_propagation();
                        on_close(window, cx);
                    }
                });
        }
        let tab = tab.render(window, cx).when(self.edited, |tab| {
            let color = palette.map_or_else(
                || crate::color("icon_accent", cx).expect("the theme defines icon_accent"),
                |p| {
                    gpui::Hsla::from(if self.selected {
                        p.highlight_text
                    } else {
                        p.window_text
                    })
                },
            );
            tab.relative().child(
                div()
                    .absolute()
                    .left(crate::Space::S4.rems(cx))
                    .top(
                        (ui::Tab::content_height(cx)
                            - gpui::rems(0.375).to_pixels(window.rem_size()))
                            / 2.,
                    )
                    // ui-rules: Zed's edited indicator is a fixed 0.375rem dot, independent of density.
                    .size(gpui::rems(0.375))
                    .rounded_full()
                    .bg(color)
                    .debug_selector(move || format!("tab-edited:{edited_id}")),
            )
        });
        let mut tab = match self.tooltip {
            Some(apply) => apply(tab),
            None if title_overflows(&self.label, window, cx) => {
                tab.tooltip(crate::Tooltip::text_with_private_selector(
                    self.label.clone(),
                    Some("yard-tab-title-tooltip"),
                ))
            }
            None => tab,
        };
        for modify in self.modifiers {
            tab = modify(tab);
        }
        let mut field = self.field;
        if self.edited {
            let edited = yard_i18n::t(cx, "yard_ui.tab_edited");
            field.description = Some(match field.description {
                Some(description) => format!("{description}, {edited}").into(),
                None => edited,
            });
        }
        (tab, field)
    }
}

impl RenderOnce for Tab {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let selected = self.selected;
        let transparent = self.transparent_background;
        let palette = crate::forced_colors::active_palette(cx);
        let (tab, field) = self.element(ui::TabPosition::First, 0, palette, window, cx);
        tab.when(field.invalid || field.description.is_some(), |tab| {
            tab.a11y_synthetic_children(move |builder| field.write(builder.parent_node()))
        })
        .map(|tab| tab_background(tab, selected, transparent, palette.is_some()))
        .when_some(palette.filter(|_| selected), |tab, p| {
            tab.bg(p.highlight)
                .border_b_2()
                .border_color(p.highlight_text)
        })
    }
}

#[derive(IntoElement)]
struct BarTab {
    tab: Tab,
    position: ui::TabPosition,
    index: usize,
    tab_stop: bool,
    a11y_tabs: Rc<std::cell::RefCell<Vec<gpui::accesskit::NodeId>>>,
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
        let selected = self.tab.selected;
        let transparent = self.tab.transparent_background;
        let palette = crate::forced_colors::active_palette(cx);
        let (tab, field) = self
            .tab
            .element(self.position, self.index, palette, window, cx);
        let tab = tab
            .track_focus(&focus)
            .on_any_mouse_down(move |event, window, cx| {
                if event.button != gpui::MouseButton::Left
                    || cfg!(target_os = "macos") && event.modifiers.control
                {
                    window.prevent_default();
                } else if !window.default_prevented() {
                    if let Some(focus) = &self.mouse_focus {
                        focus.focus(window, cx);
                    }
                    window.prevent_default();
                }
            })
            .map(|tab| tab_background(tab, selected, transparent, palette.is_some()))
            .when_some(palette.filter(|_| selected), |tab, p| {
                tab.bg(p.highlight)
                    .border_b_2()
                    .border_color(p.highlight_text)
            });
        let a11y_tabs = self.a11y_tabs;
        let tab = crate::a11y_producer::produce(tab.into_element(), move |id, node, _, _| {
            field.write(node);
            a11y_tabs.borrow_mut().push(id);
            Vec::new()
        });
        div().relative().flex_none().child(tab).when(
            focus.is_focused(window) && window.last_input_was_keyboard(),
            |tab| tab.child(crate::button::focus_ring(cx)),
        )
    }
}

/// A bar that arranges its tabs around the selected one.
#[derive(IntoElement)]
pub struct TabBar {
    id: ElementId,
    tabs: Vec<Tab>,
    drop_handlers: Vec<BarModifier>,
    scroll_handle: Option<ScrollHandle>,
    end_children: Vec<AnyElement>,
    mouse_focus: Option<FocusHandle>,
    label: Option<SharedString>,
    transparent_background: bool,
}

impl TabBar {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            tabs: Vec::new(),
            drop_handlers: Vec::new(),
            scroll_handle: None,
            end_children: Vec::new(),
            mouse_focus: None,
            label: None,
            transparent_background: false,
        }
    }

    /// Lets the parent paint empty space and unselected tabs.
    /// Selected and forced-color tabs retain their component styling.
    pub fn transparent_background(mut self) -> Self {
        self.transparent_background = true;
        self
    }

    /// Names the tab list for assistive technology.
    pub fn aria_label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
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

    fn element(self, cx: &App) -> impl gpui::Element {
        let a11y_tabs = Rc::new(std::cell::RefCell::new(Vec::new()));
        let children = a11y_tabs.clone();
        let selected_index = self.tabs.iter().position(|tab| tab.selected).unwrap_or(0);
        let count = self.tabs.len();
        let bar_id = self.id.clone();
        let tabs = self.tabs.into_iter().enumerate().map(|(index, tab)| {
            let position = if index == 0 {
                ui::TabPosition::First
            } else if index == count - 1 {
                ui::TabPosition::Last
            } else {
                ui::TabPosition::Middle(index.cmp(&selected_index))
            };
            let mut tab = tab;
            if self.transparent_background {
                tab = tab.transparent_background();
            }
            if tab.caption_control {
                tab.caption_scroll = self.scroll_handle.clone();
            }
            BarTab {
                tab,
                position,
                index,
                tab_stop: index == selected_index,
                a11y_tabs: a11y_tabs.clone(),
                mouse_focus: self.mouse_focus.clone(),
            }
        });
        let drop_target = |element| {
            self.drop_handlers
                .iter()
                .fold(element, |target, modify| modify(target))
        };
        let blank = if self.drop_handlers.is_empty() {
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
                    .h(tab_bar_height(cx))
                    .flex_grow(1.)
                    .child(""),
            ))
        };
        let bar = {
            let bar = ui::TabBar::new("tabs")
                .children(tabs)
                .children(blank)
                .end_children(self.end_children);
            let bar = match &self.scroll_handle {
                Some(handle) => bar.track_scroll(handle),
                None => bar,
            };
            if self.transparent_background {
                TransparentTabBar(bar).into_any_element()
            } else {
                bar.into_any_element()
            }
        };
        let bar = div()
            .id(self.id)
            .tab_group()
            .role(Role::TabList)
            .when_some(self.label, |bar, label| bar.aria_label(label))
            // The AT-SPI and UI Automation adapters look up the count on ancestors.
            .aria_size_of_set(count)
            .flex()
            .flex_none()
            .w_full()
            .child(bar);
        crate::a11y_producer::produce(
            RovingGroup::new(bar, RovingKind::Tabs, true),
            move |_, node, _, _| {
                node.set_children(std::mem::take(&mut *children.borrow_mut()));
                Vec::new()
            },
        )
    }
}

impl RenderOnce for TabBar {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        self.element(cx)
    }
}

#[cfg(test)]
mod tests;
