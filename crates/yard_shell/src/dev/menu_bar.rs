use gpui::{
    App, Bounds, Global, InteractiveElement, IntoElement, MouseButton, OwnedMenu, OwnedMenuItem,
    ParentElement, Pixels, SharedString, StatefulInteractiveElement, Styled, Window, WindowId,
    accesskit::{Action, HasPopup, Node, NodeId, Orientation, Role},
    canvas, div,
    prelude::FluentBuilder,
};
use std::{cell::Cell, collections::HashMap, rc::Rc};
use yard_ui::{
    ButtonSize, Icon, IconName, Label, LabelSize, Menu, Space, TextColor, TitleBar,
    close_window_overlay, window_overlay_origin,
};

const BAR_ID: &str = "yard-menu-bar";
const OVERFLOW_ID: &str = "yard-menu-bar-overflow";

#[derive(Default)]
struct MenuBar {
    forced: bool,
    menus: Rc<[OwnedMenu]>,
    windows: HashMap<WindowId, WindowBar>,
}

impl Global for MenuBar {}

#[derive(Default)]
struct WindowBar {
    collapsed: bool,
    built: Option<Rc<[OwnedMenu]>>,
    normalized: Rc<[OwnedMenu]>,
    window_title: Option<SharedString>,
    buttons: Vec<Button>,
    label: SharedString,
}

#[derive(Clone)]
struct Button {
    id: SharedString,
    label: SharedString,
    disabled: bool,
    overflow: bool,
}

impl Button {
    fn node(&self, index: usize, count: usize, window: &Window, cx: &App) -> Node {
        let mut node = Node::new(Role::MenuItem);
        node.set_label(self.label.to_string());
        node.set_position_in_set(index);
        node.set_size_of_set(count);
        node.set_has_popup(HasPopup::Menu);
        node.set_expanded(self.is_open(window, cx));
        if self.disabled {
            node.set_disabled();
        } else {
            for action in [Action::Click, Action::Expand, Action::Collapse] {
                node.add_action(action);
            }
        }
        node
    }

    fn is_open(&self, window: &Window, cx: &App) -> bool {
        Menu::open_bar_id(window, cx) == Some(self.id.clone().into())
    }
}

fn state(cx: &mut App) -> &mut MenuBar {
    if !cx.has_global::<MenuBar>() {
        cx.set_global(MenuBar {
            menus: installed_menus(cx),
            ..MenuBar::default()
        });
        cx.on_window_closed(|cx, id| {
            cx.global_mut::<MenuBar>().windows.remove(&id);
        })
        .detach();
    }
    cx.global_mut::<MenuBar>()
}

fn installed_menus(cx: &App) -> Rc<[OwnedMenu]> {
    cx.get_menus().unwrap_or_default().into()
}

fn menus_changed(cx: &mut App) {
    let menus = installed_menus(cx);
    state(cx).menus = menus;
    close_open_bars(cx, "menus-changed");
}

fn close_open_bars(cx: &mut App, reason: &'static str) {
    let windows = cx.windows();
    cx.defer(move |cx| {
        for handle in windows {
            let _ = handle.update(cx, |_, window, cx| close_open_bar(window, cx, reason));
        }
    });
}

/// Installs the drawn menu bar from the dev application composition.
pub fn register_menu_bar(cx: &mut App) {
    if !cx.has_global::<crate::TitleMenuProvider>() {
        cx.set_global(crate::TitleMenuProvider {
            attach,
            menus_changed,
        });
        cx.refresh_windows();
    }
}

/// Overrides the host policy for testing and review.
pub fn force_menu_bar(cx: &mut App, force: bool) {
    register_menu_bar(cx);
    state(cx).forced = force;
    if !force && !cfg!(any(target_os = "linux", target_os = "windows")) {
        close_open_bars(cx, "disabled");
    }
    cx.refresh_windows();
}

#[doc(hidden)]
pub fn menu_bar_a11y_nodes(window: &Window, cx: &App) -> Option<yard_ui::MenuAccessibility> {
    let bar = cx
        .try_global::<MenuBar>()?
        .windows
        .get(&window.window_handle().window_id())?;
    if bar.buttons.is_empty() {
        return None;
    }
    let mut root = Node::new(Role::MenuBar);
    root.set_label(bar.label.to_string());
    root.set_orientation(Orientation::Horizontal);
    let children: Vec<_> = bar
        .buttons
        .iter()
        .enumerate()
        .map(|(index, button)| {
            (
                NodeId(index as u64 + 2),
                button.node(index, bar.buttons.len(), window, cx),
            )
        })
        .collect();
    root.set_children(children.iter().map(|(id, _)| *id).collect::<Vec<_>>());
    Some((NodeId(1), root, children))
}

fn attach(bar: TitleBar, window: &Window, cx: &mut App) -> TitleBar {
    let id = window.window_handle().window_id();
    let model = state(cx);
    if !model.forced && !cfg!(any(target_os = "linux", target_os = "windows")) {
        model.windows.remove(&id);
        return bar;
    }
    if model.menus.is_empty() {
        if let Some(window_bar) = model.windows.remove(&id) {
            let _build = tracing::debug_span!(
                "menu-bar-build",
                menus = 0,
                collapsed = window_bar.collapsed
            )
            .entered();
            drop(window_bar);
        }
        return bar;
    }
    let source = model.menus.clone();
    let forced = model.forced;
    let window_title =
        (cfg!(target_os = "macos") && forced && source.iter().any(|menu| menu.name == "Window"))
            .then(|| yard_i18n::t(cx, "yard_shell.window"));
    let label = yard_i18n::t(cx, "yard_shell.menu_bar.application_menu");
    let bar_state = state(cx).windows.entry(id).or_default();
    let collapsed = bar_state.collapsed;
    if bar_state
        .built
        .as_ref()
        .is_none_or(|built| !Rc::ptr_eq(built, &source))
        || bar_state.window_title != window_title
    {
        let _build =
            tracing::debug_span!("menu-bar-build", menus = source.len(), collapsed).entered();
        bar_state.normalized = source
            .iter()
            .cloned()
            .map(|menu| {
                let is_window_menu = menu.name == "Window";
                let mut menu = normalize(menu);
                if is_window_menu && let Some(title) = &window_title {
                    menu.name = title.clone();
                }
                menu
            })
            .collect();
        bar_state.window_title = window_title;
        bar_state.built = Some(source.clone());
        bar_state.buttons = buttons(&bar_state.normalized, &label, collapsed);
    } else if bar_state.label != label && collapsed {
        bar_state.buttons = buttons(&bar_state.normalized, &label, collapsed);
    }
    bar_state.label = label.clone();
    let controls = bar_state.buttons.clone();
    let menus = bar_state.normalized.clone();

    let font_size = LabelSize::Small.rems().to_pixels(window.rem_size());
    let padding = Space::S4.px(window, cx);
    let gap = Space::S4.px(window, cx);
    let style = window.text_style();
    let desired: Pixels = menus
        .iter()
        .map(|menu| {
            let label = &menu.name;
            let line = window.text_system().shape_line(
                label.clone(),
                font_size,
                &[style.to_run(label.len())],
                None,
            );
            line.width().ceil() + padding * 2.
        })
        .sum::<Pixels>()
        + gap * menus.len().saturating_sub(1) as f32;

    let count = controls.len();
    // TODO(app-menu-bar): Bind keyboard entry and movement in part B.
    let root = div()
        .id(BAR_ID)
        .debug_selector(|| BAR_ID.into())
        .flex()
        .flex_none()
        .h_full()
        .items_center()
        .gap(gap)
        .role(Role::MenuBar)
        .aria_label(label.clone())
        .aria_orientation(Orientation::Horizontal)
        .children(controls.into_iter().enumerate().map(|(index, button)| {
            button_element(button, index, count, menus.clone(), window, cx)
        }));

    bar.left_prefix(root, move |room, window, cx| {
        let collapse = desired > room;
        if collapse == collapsed {
            return;
        }
        let menus = menus.clone();
        let label = label.clone();
        let source = source.clone();
        window.defer(cx, move |window, cx| {
            let bar = cx.global_mut::<MenuBar>();
            if !Rc::ptr_eq(&source, &bar.menus) {
                return;
            }
            let Some(state) = bar.windows.get_mut(&id) else {
                return;
            };
            if state.collapsed == collapse {
                return;
            }
            let _build =
                tracing::debug_span!("menu-bar-build", menus = menus.len(), collapsed = collapse)
                    .entered();
            close_open_bar(window, cx, "layout-changed");
            let state = cx.global_mut::<MenuBar>().windows.get_mut(&id).unwrap();
            state.collapsed = collapse;
            state.buttons = buttons(&menus, &label, collapse);
            window.refresh();
        });
    })
}

fn buttons(menus: &[OwnedMenu], label: &SharedString, collapsed: bool) -> Vec<Button> {
    if collapsed {
        return vec![Button {
            id: OVERFLOW_ID.into(),
            label: label.clone(),
            disabled: false,
            overflow: true,
        }];
    }
    menus
        .iter()
        .enumerate()
        .map(|(index, menu)| Button {
            id: format!("app-menu-{index}").into(),
            label: menu.name.clone(),
            disabled: menu.disabled,
            overflow: false,
        })
        .collect()
}

fn button_element(
    button: Button,
    index: usize,
    count: usize,
    menus: Rc<[OwnedMenu]>,
    window: &Window,
    cx: &App,
) -> impl IntoElement + use<> {
    let selector = button.id.to_string();
    let open = button.is_open(window, cx);
    let disabled = button.disabled;
    let overflow = button.overflow;
    let label = button.label.clone();
    let bounds = Rc::<Cell<Bounds<Pixels>>>::default();
    let probe = bounds.clone();
    let activate = move |action, via, window: &mut Window, cx: &mut App| match action {
        Action::Click if button.is_open(window, cx) => {
            close_window_overlay(window, cx, "toggle");
        }
        Action::Collapse if button.is_open(window, cx) => {
            close_window_overlay(window, cx, "collapse");
        }
        Action::Click => open_button(&button, &menus, index, bounds.get(), via, window, cx),
        Action::Expand if !button.is_open(window, cx) => {
            open_button(&button, &menus, index, bounds.get(), via, window, cx);
        }
        _ => {}
    };
    let hover = activate.clone();
    let click = activate.clone();
    let expand = activate.clone();
    div()
        .relative()
        .id(selector.clone())
        .debug_selector(move || selector)
        .flex_none()
        .h(ButtonSize::Default.rems())
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .child(
            div()
                .id("button")
                .flex()
                .h_full()
                .items_center()
                .px(Space::S4.rems(cx))
                .rounded_sm()
                .role(Role::MenuItem)
                .aria_label(label.clone())
                .when(overflow, |button| {
                    button
                        .w(gpui::rems(1.75))
                        .justify_center()
                        .tooltip(yard_ui::Tooltip::text(label.clone()))
                        .child(Icon::new(IconName::Menu))
                })
                .aria_position_in_set(index)
                .aria_size_of_set(count)
                .aria_expanded(open)
                .a11y_synthetic_children(move |tree| {
                    let node = tree.parent_node();
                    node.set_has_popup(HasPopup::Menu);
                    if disabled {
                        node.set_disabled();
                    }
                })
                .when_some(
                    yard_ui::color(
                        if open {
                            "ghost_element_selected"
                        } else {
                            "ghost_element_background"
                        },
                        cx,
                    ),
                    |button, color| button.bg(color),
                )
                .when(!disabled, |button| {
                    button
                        .when_some(
                            yard_ui::color("ghost_element_hover", cx),
                            |button, color| button.hover(|style| style.bg(color)),
                        )
                        .when_some(
                            yard_ui::color("ghost_element_active", cx),
                            |button, color| button.active(|style| style.bg(color)),
                        )
                        .on_click(move |_, window, cx| {
                            click(Action::Click, "pointer", window, cx);
                            cx.stop_propagation();
                        })
                        .on_hover(move |entered, window, cx| {
                            if *entered && Menu::open_bar_id(window, cx).is_some() {
                                hover(Action::Expand, "hover", window, cx);
                            }
                        })
                        .on_a11y_action(Action::Click, move |_, window, cx| {
                            expand(Action::Click, "accessibility", window, cx)
                        })
                        .on_a11y_action(Action::Expand, {
                            let expand = activate.clone();
                            move |_, window, cx| expand(Action::Expand, "accessibility", window, cx)
                        })
                        .on_a11y_action(Action::Collapse, move |_, window, cx| {
                            activate(Action::Collapse, "accessibility", window, cx);
                        })
                })
                .when(!overflow, |button| {
                    button.child(Label::new(label).size(LabelSize::Small).color(if disabled {
                        TextColor::Disabled
                    } else {
                        TextColor::Default
                    }))
                }),
        )
        .child(
            canvas(move |rect, _, _| probe.set(rect), |_, (), _, _| {})
                .absolute()
                .inset_0(),
        )
}

fn close_open_bar(window: &mut Window, cx: &mut App, reason: &'static str) {
    if Menu::open_bar_id(window, cx).is_some() {
        close_window_overlay(window, cx, reason);
    }
}

fn open_button(
    button: &Button,
    menus: &[OwnedMenu],
    index: usize,
    bounds: Bounds<Pixels>,
    via: &'static str,
    window: &mut Window,
    cx: &mut App,
) {
    if crate::has_modal(window, cx) {
        return;
    }
    let _enter = (Menu::open_bar_id(window, cx).is_none())
        .then(|| tracing::info_span!("menu-bar-enter", via).entered());
    if via == "hover" {
        tracing::trace!(index, "switched application menu");
    }
    let focus = window_overlay_origin(window, cx);
    let menu = Menu::new(button.id.clone());
    let menu = if button.overflow {
        menus.iter().fold(menu, |menu, top| {
            menu.submenu(top.name.clone(), |menu| {
                add_items(menu, &top.items, &focus, true, false)
            })
            .disabled(top.disabled)
        })
    } else {
        add_items(menu, &menus[index].items, &focus, false, false)
    };
    menu.open_from_bar(window, cx, bounds, via);
}

fn add_items(
    menu: Menu,
    items: &[OwnedMenuItem],
    focus: &Option<gpui::FocusHandle>,
    inline: bool,
    inherited_disabled: bool,
) -> Menu {
    items.iter().fold(menu, |menu, item| match item {
        OwnedMenuItem::Separator => menu.separator(),
        OwnedMenuItem::Submenu(sub) if inline => add_items(
            menu.header(sub.name.clone()),
            &sub.items,
            focus,
            true,
            inherited_disabled || sub.disabled,
        ),
        OwnedMenuItem::Submenu(sub) => menu
            .submenu(sub.name.clone(), |menu| {
                add_items(menu, &sub.items, focus, true, inherited_disabled)
            })
            .disabled(inherited_disabled || sub.disabled),
        OwnedMenuItem::Action {
            name,
            action,
            checked,
            disabled,
            ..
        } => {
            let menu = menu.action_disabled(
                name.clone(),
                action.boxed_clone(),
                focus.clone(),
                inherited_disabled || *disabled,
            );
            if *checked { menu.checked(true) } else { menu }
        }
        OwnedMenuItem::SystemMenu(_) => menu,
    })
}

fn normalize(mut menu: OwnedMenu) -> OwnedMenu {
    menu.name = display_label(&menu.name).into();
    let mut items = Vec::new();
    let mut separator = false;
    for item in menu.items {
        let item = match item {
            OwnedMenuItem::Separator => {
                if items.is_empty() || separator {
                    tracing::debug!("collapsed separator");
                } else {
                    separator = true;
                }
                continue;
            }
            OwnedMenuItem::SystemMenu(_) => {
                tracing::debug!("dropped system menu");
                continue;
            }
            OwnedMenuItem::Submenu(sub) => {
                let sub = normalize(sub);
                if sub.items.is_empty() {
                    tracing::debug!("dropped empty submenu");
                    continue;
                }
                OwnedMenuItem::Submenu(sub)
            }
            OwnedMenuItem::Action {
                name,
                action,
                os_action,
                checked,
                disabled,
            } => OwnedMenuItem::Action {
                name: display_label(&name),
                action,
                os_action,
                checked,
                disabled,
            },
        };
        if separator {
            items.push(OwnedMenuItem::Separator);
            separator = false;
        }
        items.push(item);
    }
    if separator {
        tracing::debug!("dropped trailing separator");
    }
    menu.items = items;
    menu
}

fn display_label(label: &str) -> String {
    let mut clean = String::with_capacity(label.len());
    let mut chars = label.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '&' if chars.next_if_eq(&'&').is_some() => clean.push('&'),
            '&' if chars.peek().is_some_and(|ch| ch.is_alphabetic()) => {}
            '\n' | '\r' => clean.push(' '),
            _ => clean.push(ch),
        }
    }
    clean
}
