use crate::shell::window_menu_bar;
#[cfg(any(test, feature = "test-support"))]
use gpui::accesskit::{Node, NodeId};
use gpui::{
    App, Bounds, Context, DispatchPhase, Div, FocusHandle, Global, InputPreference,
    InteractiveElement, IntoElement, KeyDownEvent, Menu as AppMenu, MenuItem, Modifiers,
    MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent, ParentElement, Pixels,
    ScrollEvent, SharedString, StatefulInteractiveElement, Styled, Window,
    accesskit::{Action, HasPopup, Orientation, Role},
    canvas, div,
    prelude::FluentBuilder,
};
use std::{
    cell::Cell,
    collections::HashSet,
    rc::Rc,
    time::{Duration, Instant},
};
use yard_ui::{
    ButtonSize, Icon, IconName, Label, LabelSize, Menu, MenuAccessKey, MenuBarNavigation, MenuOpen,
    OverlayCloseReason, Space, TextColor, TitleBar, close_window_overlay, window_overlay_origin,
};

pub(crate) type DrawnActionRow =
    fn(Menu, &MenuItem, Option<&FocusHandle>, bool, &Window, &App) -> Menu;

pub(crate) struct DrawnActionRows(pub DrawnActionRow);

impl Global for DrawnActionRows {}

const BAR_ID: &str = "yard-menu-bar";
const OVERFLOW_ID: &str = "yard-menu-bar-overflow";
const ACTIVATION_ALT_GUARD: Duration = Duration::from_millis(250);

#[derive(Default)]
struct MenuBar {
    forced: bool,
    always_underline: bool,
    #[cfg(any(test, feature = "test-support"))]
    underline_override: Option<bool>,
    menus: Rc<[AppMenu]>,
}

impl Global for MenuBar {}

#[derive(Default)]
pub(crate) struct WindowMenuBar {
    activated_at: Option<Instant>,
    bar: Option<WindowBar>,
}

struct WindowBar {
    collapsed: bool,
    built: Rc<[AppMenu]>,
    normalized: Rc<[AppMenu]>,
    window_title: Option<SharedString>,
    buttons: Vec<Button>,
    titles: Vec<Button>,
    label: SharedString,
    focus: FocusHandle,
    entered: Option<Entered>,
    mouse_exited: bool,
    #[cfg(any(test, feature = "test-support"))]
    simulated_hover: Option<bool>,
    alt_tap: bool,
    activation_alt: bool,
    tap_modifiers: Modifiers,
}

struct Entered {
    index: usize,
    origin: Option<FocusHandle>,
}

#[derive(Clone)]
struct Button {
    id: SharedString,
    label: SharedString,
    disabled: bool,
    overflow: bool,
    access_key: Option<MenuAccessKey>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    hovered: Rc<Cell<bool>>,
}

impl Button {
    #[cfg(any(test, feature = "test-support"))]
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
            always_underline: read_keyboard_cues(cx),
            ..MenuBar::default()
        });
    }
    cx.global_mut::<MenuBar>()
}

#[cfg(any(test, feature = "test-support"))]
struct SimulatedKeyboardCues(bool);

#[cfg(any(test, feature = "test-support"))]
impl Global for SimulatedKeyboardCues {}

fn read_keyboard_cues(_cx: &App) -> bool {
    #[cfg(any(test, feature = "test-support"))]
    if _cx.is_test()
        && let Some(cues) = _cx.try_global::<SimulatedKeyboardCues>()
    {
        return cues.0;
    }
    system_always_underline()
}

pub(crate) fn restart_activation_guard(window: &Window, cx: &mut App) {
    if cx.has_global::<MenuBar>()
        && let Some(state) = window_menu_bar(window, cx)
    {
        state.update(cx, |state, cx| {
            state.activated_at = Some(cx.background_executor().now());
            if let Some(bar) = &mut state.bar {
                bar.alt_tap = false;
            }
        });
    }
}

pub(crate) fn disarm_alt_tap(window: &Window, cx: &mut App) {
    update_bar(window, cx, |bar, _| bar.alt_tap = false);
}

fn window_activated(window: &Window, cx: &mut App) {
    if window.is_window_active() {
        restart_activation_guard(window, cx);
    }
    let current = read_keyboard_cues(cx);
    let bar = state(cx);
    if bar.always_underline != current {
        bar.always_underline = current;
        cx.refresh_windows();
    }
}

#[cfg(target_os = "windows")]
fn system_always_underline() -> bool {
    use windows::{
        Win32::UI::WindowsAndMessaging::{SPI_GETKEYBOARDCUES, SystemParametersInfoW},
        core::BOOL,
    };
    let mut enabled = BOOL(0);
    // The SPI_GETKEYBOARDCUES query writes one BOOL to pvParam.
    unsafe {
        SystemParametersInfoW(
            SPI_GETKEYBOARDCUES,
            0,
            Some((&mut enabled as *mut BOOL).cast()),
            Default::default(),
        )
    }
    .is_ok()
        && enabled.as_bool()
}

#[cfg(not(target_os = "windows"))]
fn system_always_underline() -> bool {
    false
}

fn menus_changed(menus: Rc<[AppMenu]>, cx: &mut App) {
    state(cx).menus = menus;
    sync_bars(cx, Some(OverlayCloseReason::MenusChanged));
}

fn sync_bars(cx: &mut App, reason: Option<OverlayCloseReason>) {
    cx.defer(move |cx| {
        // A window under construction joins the window list after its first draw.
        for handle in cx.windows() {
            handle
                .update(cx, |_, window, cx| {
                    let Some(state) = window_menu_bar(window, cx) else {
                        return;
                    };
                    if let Some(reason) = reason {
                        close_open_bar(window, cx, reason);
                    }
                    state.update(cx, WindowMenuBar::sync);
                })
                // Closing a menu can also close a window in the list.
                .ok();
        }
    });
}

/// Installs the drawn menu bar from the dev application composition.
pub fn register_menu_bar(cx: &mut App) {
    if !cx.has_global::<crate::TitleMenuProvider>() {
        let menus = crate::application_menus(cx);
        state(cx).menus = menus;
        cx.set_global(crate::TitleMenuProvider {
            attach,
            attach_input,
            menus_changed,
            window_activated,
        });
        yard_i18n::on_locale_change(cx, |cx| sync_bars(cx, None));
        sync_bars(cx, None);
        // GPUI updates Window::modifiers before dispatch, but a bound Alt
        // release can skip the raw modifier listener entirely.
        cx.intercept_keystrokes(|event, window, cx| {
            if event.keystroke.key == "alt" {
                update_bar(window, cx, |bar, cx| {
                    let before = show_alt_keys(bar, bar.tap_modifiers);
                    bar.tap_modifiers = window.modifiers();
                    if !bar.tap_modifiers.alt {
                        bar.activation_alt = false;
                    }
                    if show_alt_keys(bar, bar.tap_modifiers) != before {
                        cx.notify();
                    }
                });
            }
        })
        .detach();
        cx.observe_keystrokes(|event, window, cx| {
            let stroke = &event.keystroke;
            if stroke.key == "alt" {
                let tap = update_bar(window, cx, |bar, _| std::mem::take(&mut bar.alt_tap))
                    .unwrap_or(false);
                if event.action.is_none() && tap && toggle_bar(OverlayCloseReason::Alt, window, cx)
                {
                    cx.stop_propagation();
                }
            } else if event.action.is_none()
                && event.input_preference == InputPreference::KeyBindings
                && open_access_key(stroke.key_char.as_deref(), stroke.modifiers, window, cx)
            {
                cx.stop_propagation();
            }
        })
        .detach();
        cx.refresh_windows();
    }
}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn set_menu_bar_always_underline(cx: &mut App, enabled: bool) {
    if cx.is_test() {
        state(cx).underline_override = Some(enabled);
        cx.refresh_windows();
    }
}

/// Simulates the platform value read on window activation or creation.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn set_menu_bar_system_always_underline(cx: &mut App, enabled: bool) {
    if cx.is_test() {
        cx.set_global(SimulatedKeyboardCues(enabled));
    }
}

/// GPUI's test window stores the native hover callback but cannot dispatch it.
#[cfg(any(test, feature = "test-support"))]
pub fn simulate_window_hover(window: &mut Window, cx: &mut App, hovered: bool) {
    update_bar(window, cx, |bar, cx| {
        bar.simulated_hover = Some(hovered);
        cx.notify();
    });
}

/// Overrides the host policy for testing and review.
pub fn force_menu_bar(cx: &mut App, force: bool) {
    register_menu_bar(cx);
    state(cx).forced = force;
    let disabled = !force && !cfg!(any(target_os = "linux", target_os = "windows"));
    sync_bars(cx, disabled.then_some(OverlayCloseReason::Disabled));
    cx.refresh_windows();
}

#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub fn menu_bar_a11y_nodes(window: &Window, cx: &App) -> Option<yard_ui::MenuAccessibility> {
    let bar = window_bar(window, cx)?;
    let mut root = Node::new(Role::MenuBar);
    root.set_label(bar.label.to_string());
    root.set_orientation(Orientation::Horizontal);
    root.set_size_of_set(bar.buttons.len());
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
    if !crate::has_modal(window, cx)
        && let Some(entered) = &bar.entered
        && let Some((id, _)) = children.get(entered.index)
    {
        root.set_active_descendant(*id);
    }
    Some((NodeId(1), root, children))
}

impl WindowMenuBar {
    pub(crate) fn sync(&mut self, cx: &mut Context<Self>) {
        let Some(model) = cx.try_global::<MenuBar>() else {
            return;
        };
        if !model.forced && !cfg!(any(target_os = "linux", target_os = "windows")) {
            if self.bar.take().is_some() {
                cx.notify();
            }
            return;
        }
        if model.menus.is_empty() {
            if let Some(bar) = &self.bar {
                let _build =
                    tracing::debug_span!("menu-bar-build", menus = 0, collapsed = bar.collapsed)
                        .entered();
                self.bar = None;
                cx.notify();
            }
            return;
        }
        let source = &model.menus;
        let window_title = (cfg!(target_os = "macos")
            && model.forced
            && source.iter().any(|menu| menu.name == "Window"))
        .then(|| yard_i18n::t(cx, "yard_shell.window"));
        let label = yard_i18n::t(cx, "yard_shell.menu_bar.application_menu");
        if let Some(bar) = &mut self.bar
            && Rc::ptr_eq(&bar.built, source)
            && bar.window_title == window_title
        {
            if bar.label != label {
                bar.label = label;
                if bar.collapsed {
                    bar.buttons = buttons(&bar.titles, &bar.label, true);
                }
                cx.notify();
            }
            return;
        }
        let collapsed = self.bar.as_ref().is_some_and(|bar| bar.collapsed);
        let _build =
            tracing::debug_span!("menu-bar-build", menus = source.len(), collapsed).entered();
        let normalized: Rc<[AppMenu]> = source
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
        let titles = title_buttons(&normalized);
        let bar = self.bar.get_or_insert_with(|| WindowBar {
            focus: cx.focus_handle(),
            collapsed: false,
            built: Rc::default(),
            normalized: Rc::default(),
            window_title: None,
            buttons: Vec::new(),
            titles: Vec::new(),
            label: SharedString::default(),
            entered: None,
            mouse_exited: false,
            #[cfg(any(test, feature = "test-support"))]
            simulated_hover: None,
            alt_tap: false,
            activation_alt: false,
            tap_modifiers: Modifiers::default(),
        });
        bar.window_title = window_title;
        bar.built = source.clone();
        bar.normalized = normalized;
        bar.buttons = buttons(&titles, &label, collapsed);
        bar.titles = titles;
        bar.label = label;
        cx.notify();
    }
}

fn attach(bar: TitleBar, window: &Window, cx: &App) -> TitleBar {
    let Some(bar_state) = window_bar(window, cx) else {
        return bar;
    };
    let model = cx.global::<MenuBar>();
    let always_underline = {
        #[cfg(any(test, feature = "test-support"))]
        let override_value = cx.is_test().then_some(model.underline_override).flatten();
        #[cfg(not(any(test, feature = "test-support")))]
        let override_value: Option<bool> = None;
        override_value.unwrap_or(model.always_underline)
    };
    let modal = crate::has_modal(window, cx);
    let focus = &bar_state.focus;
    let collapsed = bar_state.collapsed;
    let source = bar_state.built.clone();
    let titles = &bar_state.titles;
    let controls = &bar_state.buttons;
    let selected = bar_state
        .entered
        .as_ref()
        .filter(|_| !modal && (focus.is_focused(window) || Menu::open_bar_id(window, cx).is_some()))
        .map(|entered| entered.index);
    let show_alt_keys = show_alt_keys(bar_state, window.modifiers());
    let show_keys = always_underline || !modal && (selected.is_some() || show_alt_keys);

    let font_size = LabelSize::Small.rems().to_pixels(window.rem_size());
    let padding = Space::S4.px(window, cx);
    let gap = Space::S4.px(window, cx);
    let style = window.text_style();
    let desired: Pixels = titles
        .iter()
        .map(|button| {
            let label = &button.label;
            let line = window.text_system().shape_line(
                label.clone(),
                font_size,
                &[style.to_run(label.len())],
                None,
            );
            line.width().ceil() + padding * 2.
        })
        .sum::<Pixels>()
        + gap * titles.len().saturating_sub(1) as f32;

    let count = controls.len();
    let root = div()
        .id(BAR_ID)
        .debug_selector(|| BAR_ID.into())
        .flex()
        .flex_none()
        .h_full()
        .items_center()
        .gap(gap)
        .role(Role::MenuBar)
        .aria_label(bar_state.label.clone())
        .aria_orientation(Orientation::Horizontal)
        .aria_size_of_set(count)
        .track_focus(focus)
        .children(controls.iter().cloned().enumerate().map(|(index, button)| {
            let selected = selected == Some(index) && focus.is_focused(window);
            button_element(button, index, count, selected, show_keys, window, cx)
        }))
        .child(
            canvas(
                |_, _, _| {},
                |_, (), window, _| {
                    window.on_mouse_event(|_: &MouseExitEvent, phase, window, cx| {
                        if phase == DispatchPhase::Capture {
                            update_bar(window, cx, |bar, cx| {
                                bar.mouse_exited = true;
                                cx.notify();
                            });
                        }
                    });
                    window.on_mouse_event(|_: &MouseMoveEvent, phase, window, cx| {
                        if phase == DispatchPhase::Capture
                            && window_bar(window, cx).is_some_and(|bar| bar.mouse_exited)
                        {
                            update_bar(window, cx, |bar, cx| {
                                bar.mouse_exited = false;
                                cx.notify();
                            });
                        }
                    });
                    window.on_mouse_event(|event: &MouseDownEvent, phase, window, cx| {
                        if phase == DispatchPhase::Capture {
                            pointer_down(event, window, cx);
                        }
                    });
                    window.on_mouse_event(|_: &ScrollEvent, phase, window, cx| {
                        if phase == DispatchPhase::Capture {
                            disarm_alt_tap(window, cx);
                        }
                    });
                },
            )
            .absolute()
            .inset_0(),
        );

    bar.left_prefix(root, move |room, window, cx| {
        let collapse = desired > room;
        if collapse == collapsed {
            return;
        }
        let source = source.clone();
        window.defer(cx, move |window, cx| {
            let Some(bar) = window_bar(window, cx) else {
                return;
            };
            if bar.collapsed == collapse || !Rc::ptr_eq(&source, &cx.global::<MenuBar>().menus) {
                return;
            }
            let _build = tracing::debug_span!(
                "menu-bar-build",
                menus = bar.titles.len(),
                collapsed = collapse
            )
            .entered();
            close_open_bar(window, cx, OverlayCloseReason::LayoutChanged);
            update_bar(window, cx, |bar, cx| {
                bar.collapsed = collapse;
                bar.buttons = buttons(&bar.titles, &bar.label, collapse);
                cx.notify();
            });
        });
    })
}

fn buttons(titles: &[Button], label: &SharedString, collapsed: bool) -> Vec<Button> {
    if collapsed {
        return vec![Button {
            id: OVERFLOW_ID.into(),
            label: label.clone(),
            disabled: false,
            overflow: true,
            access_key: None,
            bounds: Rc::default(),
            hovered: Rc::default(),
        }];
    }
    titles.to_vec()
}

fn title_buttons(menus: &[AppMenu]) -> Vec<Button> {
    let mut used = HashSet::new();
    menus
        .iter()
        .enumerate()
        .map(|(index, menu)| {
            let (label, access_key) = MenuAccessKey::assign(&menu.name, &mut used);
            Button {
                id: format!("app-menu-{index}").into(),
                label,
                disabled: menu.disabled,
                overflow: false,
                access_key,
                bounds: Rc::default(),
                hovered: Rc::default(),
            }
        })
        .collect()
}

fn button_element(
    button: Button,
    index: usize,
    count: usize,
    selected: bool,
    show_keys: bool,
    window: &Window,
    cx: &App,
) -> impl IntoElement + use<> {
    let selector = button.id.to_string();
    let open = button.is_open(window, cx);
    // GPUI retains the last hit test after MouseExited, so gate its hover callback until reentry.
    let mouse_exited = window_bar(window, cx).is_some_and(|bar| bar.mouse_exited);
    // GPUI's platform hover-status callback refreshes the window, including on Windows mouse leave.
    let window_hovered = window.is_window_hovered();
    #[cfg(any(test, feature = "test-support"))]
    let window_hovered = window_bar(window, cx)
        .and_then(|bar| bar.simulated_hover)
        .unwrap_or(window_hovered);
    let hovered = button.hovered.get()
        && window_hovered
        && !mouse_exited
        && !window.last_input_was_keyboard();
    let hover_state = button.hovered.clone();
    let highlighted = open || hovered;
    let disabled = button.disabled;
    let overflow = button.overflow;
    let label = button.label.clone();
    let underline = button
        .access_key
        .as_ref()
        .filter(|_| show_keys)
        .map(MenuAccessKey::range);
    let probe = button.bounds.clone();
    let activate = move |action, via, window: &mut Window, cx: &mut App| match action {
        Action::Click if button.is_open(window, cx) => {
            close_window_overlay(window, cx, OverlayCloseReason::Toggle);
        }
        Action::Collapse if button.is_open(window, cx) => {
            close_window_overlay(window, cx, OverlayCloseReason::Collapse);
        }
        Action::Click => open_button(index, None, via, window, cx),
        Action::Expand if !button.is_open(window, cx) => {
            open_button(index, None, via, window, cx);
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
                .aria_position_in_set(index + 1)
                .aria_size_of_set(count)
                .aria_expanded(open)
                .when(selected, |button| button.aria_active_descendant())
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
                .when(yard_ui::forced_colors_active(cx), |button| {
                    // Keep the fill and foreground in the same rendered state after dismissal.
                    button
                        .bg(yard_ui::color(
                            if highlighted && !disabled {
                                "ghost_element_selected"
                            } else {
                                "background"
                            },
                            cx,
                        )
                        .unwrap())
                        .when(hovered && !disabled, |button| {
                            button
                                .border_1()
                                .border_color(yard_ui::color("border_selected", cx).unwrap())
                        })
                        .text_color(
                            yard_ui::color(
                                if disabled {
                                    "text_disabled"
                                } else if highlighted {
                                    "border_selected"
                                } else {
                                    "text"
                                },
                                cx,
                            )
                            .unwrap(),
                        )
                })
                .when(selected, |button| button.child(yard_ui::focus_ring(cx)))
                .when(!disabled, |button| {
                    button
                        .when_some(
                            yard_ui::color("ghost_element_hover", cx),
                            |button, color| {
                                if yard_ui::forced_colors_active(cx) {
                                    button
                                } else {
                                    button.hover(|style| style.bg(color))
                                }
                            },
                        )
                        .when_some(
                            yard_ui::color("ghost_element_active", cx),
                            |button, color| {
                                button.active(|style| {
                                    let style = style.bg(color);
                                    if yard_ui::forced_colors_active(cx) {
                                        style
                                            .text_color(
                                                yard_ui::color("border_selected", cx).unwrap(),
                                            )
                                            .border_b_2()
                                            .border_color(
                                                yard_ui::color("border_selected", cx).unwrap(),
                                            )
                                    } else {
                                        style
                                    }
                                })
                            },
                        )
                        .on_click(move |_, window, cx| {
                            click(Action::Click, MenuOpen::Pointer, window, cx);
                            cx.stop_propagation();
                        })
                        .on_hover(move |entered, window, cx| {
                            hover_state.set(*entered);
                            if yard_ui::forced_colors_active(cx) {
                                update_bar(window, cx, |_, cx| cx.notify());
                            }
                            if *entered
                                && !window_bar(window, cx).is_some_and(|bar| bar.mouse_exited)
                                && Menu::open_bar_id(window, cx).is_some()
                            {
                                hover(Action::Expand, MenuOpen::Hover, window, cx);
                            }
                        })
                        .on_a11y_action(Action::Click, move |_, window, cx| {
                            expand(Action::Click, MenuOpen::Accessibility, window, cx)
                        })
                        .on_a11y_action(Action::Expand, {
                            let expand = activate.clone();
                            move |_, window, cx| {
                                expand(Action::Expand, MenuOpen::Accessibility, window, cx)
                            }
                        })
                        .on_a11y_action(Action::Collapse, move |_, window, cx| {
                            activate(Action::Collapse, MenuOpen::Accessibility, window, cx);
                        })
                })
                .when(!overflow, |button| {
                    button.child(
                        Label::new(label)
                            .size(LabelSize::Small)
                            .underline_range(underline)
                            .color(if disabled {
                                TextColor::Disabled
                            } else {
                                TextColor::Default
                            }),
                    )
                }),
        )
        .child(
            canvas(move |rect, _, _| probe.set(rect), |_, (), _, _| {})
                .absolute()
                .inset_0(),
        )
}

fn close_open_bar(window: &mut Window, cx: &mut App, reason: OverlayCloseReason) {
    if Menu::open_bar_id(window, cx).is_some() {
        close_window_overlay(window, cx, reason);
    } else {
        leave_bar(reason, true, window, cx);
    }
}

fn window_bar<'a>(window: &Window, cx: &'a App) -> Option<&'a WindowBar> {
    window_menu_bar(window, cx)?.read(cx).bar.as_ref()
}

fn update_bar<R>(
    window: &Window,
    cx: &mut App,
    update: impl FnOnce(&mut WindowBar, &mut Context<WindowMenuBar>) -> R,
) -> Option<R> {
    window_menu_bar(window, cx)?.update(cx, |state, cx| {
        state.bar.as_mut().map(|bar| update(bar, cx))
    })
}

pub(crate) fn track_focus(window: &mut Window, cx: &mut App) {
    if let Some(bar) = window_bar(window, cx)
        && bar.entered.is_some()
        && !bar.focus.is_focused(window)
        && Menu::open_bar_id(window, cx).is_none()
    {
        leave_bar(OverlayCloseReason::FocusOut, false, window, cx);
    }
}

fn is_alt(modifiers: Modifiers) -> bool {
    modifiers.alt && !modifiers.control && !modifiers.platform && !modifiers.function
}

fn show_alt_keys(bar: &WindowBar, modifiers: Modifiers) -> bool {
    bar.tap_modifiers.alt && !bar.activation_alt && is_alt(modifiers)
}

fn is_activation_alt(window: &Window, cx: &App) -> bool {
    // GPUI can deliver the activation Alt before its active-status callback.
    !window.is_window_active()
        || window_menu_bar(window, cx)
            .and_then(|state| state.read(cx).activated_at)
            .is_some_and(|started| cx.background_executor().now() - started < ACTIVATION_ALT_GUARD)
}

fn attach_input(root: Div) -> Div {
    root.capture_key_down(key_down)
        .on_modifiers_changed(|event, window, cx| {
            let modal = crate::has_modal(window, cx);
            let activation_alt = event.modifiers.alt
                && window_bar(window, cx).is_some_and(|bar| !bar.tap_modifiers.alt)
                && is_activation_alt(window, cx);
            update_bar(window, cx, |bar, cx| {
                let before = show_alt_keys(bar, bar.tap_modifiers);
                if !bar.tap_modifiers.alt || !event.modifiers.alt {
                    bar.activation_alt = activation_alt;
                }
                if event.modifiers == Modifiers::alt() && bar.tap_modifiers == Modifiers::default()
                {
                    bar.alt_tap = !modal && !bar.activation_alt;
                } else if event.modifiers != Modifiers::default()
                    && event.modifiers != bar.tap_modifiers
                {
                    bar.alt_tap = false;
                }
                bar.tap_modifiers = event.modifiers;
                if show_alt_keys(bar, event.modifiers) != before {
                    cx.notify();
                }
            });
        })
}

fn pointer_down(event: &MouseDownEvent, window: &mut Window, cx: &mut App) {
    disarm_alt_tap(window, cx);
    if let Some(bar) = window_bar(window, cx)
        && bar.entered.is_some()
        && bar.focus.is_focused(window)
        && !bar
            .buttons
            .iter()
            .any(|button| button.bounds.get().contains(&event.position))
    {
        leave_bar(OverlayCloseReason::Outside, true, window, cx);
    }
}

fn key_down(event: &KeyDownEvent, window: &mut Window, cx: &mut App) {
    let Some(bar) = window_bar(window, cx) else {
        return;
    };
    if crate::has_modal(window, cx) {
        return;
    }
    // GPUI dispatches the focused keymap before raw capture and bubble handlers.
    let stroke = &event.keystroke;
    let modifiers = stroke.modifiers;
    if modifiers == Modifiers::default() && stroke.key == "f10" {
        if !event.is_held && toggle_bar(OverlayCloseReason::F10, window, cx) {
            cx.stop_propagation();
        }
        return;
    }
    let focused = bar.focus.is_focused(window);
    if !focused || modifiers != Modifiers::default() {
        return;
    }
    let Some(index) = bar.entered.as_ref().map(|entered| entered.index) else {
        return;
    };
    match stroke.key.as_str() {
        "left" => move_bar(false, false, window, cx),
        "right" => move_bar(true, false, window, cx),
        "home" => select(0, window, cx),
        "end" => select(bar.buttons.len() - 1, window, cx),
        "down" | "enter" | "space" => open_button(index, None, MenuOpen::Keyboard, window, cx),
        "escape" => leave_bar(OverlayCloseReason::Escape, true, window, cx),
        _ => return,
    }
    cx.stop_propagation();
}

fn open_access_key(
    text: Option<&str>,
    modifiers: Modifiers,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let Some(text) = text else {
        return false;
    };
    let mut chars = text.chars();
    if !chars.next().is_some_and(char::is_alphabetic)
        || chars.next().is_some()
        || crate::has_modal(window, cx)
    {
        return false;
    }
    let Some(bar) = window_bar(window, cx) else {
        return false;
    };
    let focused = bar.focus.is_focused(window);
    if !(is_alt(modifiers)
        || focused && (modifiers == Modifiers::default() || modifiers == Modifiers::shift()))
    {
        return false;
    }
    let letter = text.to_lowercase();
    let Some(index) = bar.titles.iter().position(|title| {
        !title.disabled
            && title
                .access_key
                .as_ref()
                .is_some_and(|key| key.matches(&letter))
    }) else {
        return false;
    };
    let (index, submenu) = if bar.collapsed {
        (0, Some(index))
    } else {
        (index, None)
    };
    open_button(index, submenu, MenuOpen::AccessKey, window, cx);
    true
}

fn toggle_bar(via: OverlayCloseReason, window: &mut Window, cx: &mut App) -> bool {
    let Some(bar) = window_bar(window, cx) else {
        return false;
    };
    if crate::has_modal(window, cx) {
        return false;
    }
    if bar.entered.is_some() {
        close_open_bar(window, cx, via);
        return true;
    }
    let _enter = tracing::info_span!("menu-bar-enter", via = via.as_str()).entered();
    let origin = window_overlay_origin(window, cx);
    close_window_overlay(window, cx, OverlayCloseReason::Replaced);
    if let Some(focus) = update_bar(window, cx, |bar, cx| {
        bar.entered = Some(Entered { index: 0, origin });
        cx.notify();
        bar.focus.clone()
    }) {
        focus.focus(window, cx);
    }
    true
}

fn leave_bar(reason: OverlayCloseReason, restore: bool, window: &mut Window, cx: &mut App) {
    let Some((entered, focus)) = update_bar(window, cx, |bar, cx| {
        let entered = bar.entered.take()?;
        cx.notify();
        Some((entered, bar.focus.clone()))
    })
    .flatten() else {
        return;
    };
    tracing::debug!(reason = reason.as_str(), "left application menu bar");
    if restore && yard_ui::may_restore_overlay_focus(Some(&focus), window, cx) {
        if let Some(origin) = entered.origin.filter(|origin| origin.is_rendered(window)) {
            origin.focus(window, cx);
        } else {
            window.blur(cx);
        }
    }
}

fn select(index: usize, window: &mut Window, cx: &mut App) {
    update_bar(window, cx, |bar, cx| {
        if let Some(entered) = &mut bar.entered {
            entered.index = index;
            tracing::trace!(index, "moved application menu selection");
            cx.notify();
        }
    });
}

fn move_bar(forward: bool, open: bool, window: &mut Window, cx: &mut App) {
    let Some(bar) = window_bar(window, cx) else {
        return;
    };
    let Some(current) = bar.entered.as_ref().map(|entered| entered.index) else {
        return;
    };
    let len = bar.buttons.len();
    if let Some(index) = (1..len)
        .map(|step| {
            if forward {
                (current + step) % len
            } else {
                (current + len - step) % len
            }
        })
        .find(|&index| !open || !bar.buttons[index].disabled)
    {
        select(index, window, cx);
        if open {
            open_button(index, None, MenuOpen::Keyboard, window, cx);
        }
    }
}

fn open_button(
    index: usize,
    submenu: Option<usize>,
    via: MenuOpen,
    window: &mut Window,
    cx: &mut App,
) {
    if crate::has_modal(window, cx) {
        return;
    }
    let Some(bar) = window_bar(window, cx) else {
        return;
    };
    let Some(button) = bar
        .buttons
        .get(index)
        .filter(|button| !button.disabled)
        .cloned()
    else {
        return;
    };
    if Menu::open_bar_id(window, cx) == Some(button.id.clone().into()) && submenu.is_none() {
        return;
    }
    let menus = bar.normalized.clone();
    let _enter = bar
        .entered
        .is_none()
        .then(|| tracing::info_span!("menu-bar-enter", via = via.as_str()).entered());
    let origin = bar.entered.as_ref().map_or_else(
        || window_overlay_origin(window, cx),
        |entered| entered.origin.clone(),
    );
    update_bar(window, cx, |bar, cx| {
        bar.entered = Some(Entered {
            index,
            origin: origin.clone(),
        });
        cx.notify();
    });
    if via == MenuOpen::Hover {
        tracing::trace!(index, "switched application menu");
    }
    let menu = Menu::new(button.id.clone());
    let menu = if button.overflow {
        menus.iter().fold(menu, |menu, top| {
            menu.submenu(top.name.clone(), |menu| {
                add_items(menu, &top.items, &origin, true, false, window, cx)
            })
            .disabled(top.disabled)
        })
    } else {
        add_items(menu, &menus[index].items, &origin, false, false, window, cx)
    };
    let menu = if let Some(submenu) = submenu {
        menu.expand_submenu(submenu)
    } else {
        menu
    };
    menu.with_access_keys()
        .with_bar_navigation(MenuBarNavigation {
            origin,
            on_edge: Rc::new(|forward, window, cx| move_bar(forward, true, window, cx)),
            on_close: Rc::new(|reason, may_restore, window, cx| match reason {
                OverlayCloseReason::MenuBarSwitch => true,
                OverlayCloseReason::Escape | OverlayCloseReason::NoRoom => {
                    if may_restore
                        && let Some(focus) = window_bar(window, cx).map(|bar| bar.focus.clone())
                        && focus.is_rendered(window)
                    {
                        focus.focus(window, cx);
                        true
                    } else {
                        leave_bar(reason, false, window, cx);
                        false
                    }
                }
                _ => {
                    leave_bar(reason, false, window, cx);
                    false
                }
            }),
        })
        .open_from_bar(window, cx, button.bounds.get(), via);
}

fn add_items(
    menu: Menu,
    items: &[MenuItem],
    focus: &Option<gpui::FocusHandle>,
    inline: bool,
    inherited_disabled: bool,
    window: &Window,
    cx: &App,
) -> Menu {
    items.iter().fold(menu, |menu, item| match item {
        MenuItem::Separator => menu.separator(),
        MenuItem::Submenu(sub) if inline => add_items(
            menu.header(sub.name.clone()),
            &sub.items,
            focus,
            true,
            inherited_disabled || sub.disabled,
            window,
            cx,
        ),
        MenuItem::Submenu(sub) => menu
            .submenu(sub.name.clone(), |menu| {
                add_items(
                    menu,
                    &sub.items,
                    focus,
                    true,
                    inherited_disabled,
                    window,
                    cx,
                )
            })
            .disabled(inherited_disabled || sub.disabled),
        MenuItem::Action {
            name,
            action,
            checked,
            disabled,
            ..
        } => {
            if (action.as_any().is::<crate::Undo>() || action.as_any().is::<crate::Redo>())
                && let Some(rows) = cx.try_global::<DrawnActionRows>()
            {
                return (rows.0)(menu, item, focus.as_ref(), inherited_disabled, window, cx);
            }
            if action.as_any().is::<crate::ToggleAlwaysOnTop>() {
                let state = cx
                    .try_global::<crate::shell::AlwaysOnTopActions>()
                    .and_then(|actions| (actions.state)(window, cx));
                let menu = menu
                    .action_disabled(
                        name.clone(),
                        action.boxed_clone(),
                        focus.clone(),
                        inherited_disabled || *disabled || state.is_none(),
                    )
                    .checked(state.unwrap_or(false));
                return if state.is_none() {
                    menu.description(yard_i18n::t(
                        cx,
                        "yard_shell.menu_bar.always_on_top_unavailable",
                    ))
                } else {
                    menu
                };
            }
            let name = if action.as_any().is::<crate::ToggleFullScreen>() {
                yard_i18n::t(
                    cx,
                    if window.is_fullscreen() {
                        "yard_shell.menu_bar.exit_full_screen"
                    } else {
                        "yard_shell.menu_bar.enter_full_screen"
                    },
                )
            } else {
                name.clone()
            };
            let menu = menu.action_disabled(
                name,
                action.boxed_clone(),
                focus.clone(),
                inherited_disabled || *disabled,
            );
            if *checked { menu.checked(true) } else { menu }
        }
        MenuItem::SystemMenu(_) => menu,
    })
}

fn normalize(mut menu: AppMenu) -> AppMenu {
    let mut items = Vec::new();
    let mut separator = false;
    for item in menu.items {
        let item = match item {
            MenuItem::Separator => {
                if items.is_empty() || separator {
                    tracing::debug!("collapsed separator");
                } else {
                    separator = true;
                }
                continue;
            }
            MenuItem::SystemMenu(_) => {
                tracing::debug!("dropped system menu");
                continue;
            }
            MenuItem::Submenu(sub) => {
                let sub = normalize(sub);
                if sub.items.is_empty() {
                    tracing::debug!("dropped empty submenu");
                    continue;
                }
                MenuItem::Submenu(sub)
            }
            action @ MenuItem::Action { .. } => action,
        };
        if separator {
            items.push(MenuItem::Separator);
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
