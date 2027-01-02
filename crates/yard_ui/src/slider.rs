//! A controlled horizontal slider with pointer, keyboard and accessibility input.

use crate::button::{FieldAccessibility, TooltipBuilder};
use crate::{Space, button::control_focus, h_flex};
use gpui::{
    AnyView, App, Bounds, ElementId, FocusHandle, InteractiveElement, IntoElement, MouseButton,
    MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, RenderOnce, SharedString,
    StatefulInteractiveElement, Styled, Window,
    accesskit::{Action, ActionData, Node, Orientation, Role},
    canvas, div,
    prelude::FluentBuilder,
    relative,
};
use std::{cell::Cell, rc::Rc};
use theme::ActiveTheme;

type Change = Box<dyn Fn(f64, &mut Window, &mut App)>;
const ACTIONS: [Action; 3] = [Action::Increment, Action::Decrement, Action::SetValue];

/// A horizontal range control. The caller owns its value.
#[derive(IntoElement)]
pub struct Slider {
    id: ElementId,
    tooltip: Option<TooltipBuilder>,
    field: FieldAccessibility,
    focus: Option<FocusHandle>,
    label: SharedString,
    value: f64,
    min: f64,
    max: f64,
    step: f64,
    large_step: Option<f64>,
    disabled: bool,
    change: Option<Change>,
    end: Option<Change>,
}

#[derive(Default)]
struct Interaction {
    drag_value: Cell<Option<f64>>,
    warned: Cell<bool>,
}

impl Slider {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, value: f64) -> Self {
        Self {
            id: id.into(),
            tooltip: None,
            field: FieldAccessibility::default(),
            focus: None,
            label: label.into(),
            value,
            min: 0.,
            max: 100.,
            step: 1.,
            large_step: None,
            disabled: false,
            change: None,
            end: None,
        }
    }

    pub fn tooltip(mut self, tooltip: impl Fn(&mut Window, &mut App) -> AnyView + 'static) -> Self {
        self.tooltip = Some(Box::new(tooltip));
        self
    }

    pub fn field_accessibility(mut self, description: Option<SharedString>, invalid: bool) -> Self {
        self.field = FieldAccessibility {
            description,
            invalid,
        };
        self
    }

    pub fn with_focus_handle(mut self, focus: FocusHandle) -> Self {
        self.focus = Some(focus);
        self
    }

    pub fn range(mut self, min: f64, max: f64) -> Self {
        self.min = min;
        self.max = max;
        self
    }
    pub fn step(mut self, step: f64) -> Self {
        self.step = step;
        self
    }
    pub fn large_step(mut self, step: f64) -> Self {
        self.large_step = Some(step);
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_change(mut self, callback: impl Fn(f64, &mut Window, &mut App) + 'static) -> Self {
        self.change = Some(Box::new(callback));
        self
    }

    pub fn on_change_end(
        mut self,
        callback: impl Fn(f64, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.end = Some(Box::new(callback));
        self
    }

    fn jump(&self) -> f64 {
        self.large_step
            .unwrap_or_else(|| (self.step * 10.).min(f64::MAX))
    }

    fn valid(&self) -> bool {
        self.value.is_finite()
            && self.min.is_finite()
            && self.max.is_finite()
            && self.min < self.max
            && self.step.is_finite()
            && self.step > 0.
            && self.jump().is_finite()
            && self.jump() > 0.
    }

    fn enabled(&self) -> bool {
        !self.disabled && self.valid()
    }

    fn snap(&self, value: f64) -> f64 {
        let value = value.clamp(self.min, self.max);
        if value == self.max {
            return value;
        }
        let steps = self.grid_steps(value);
        if !steps.is_finite() {
            return value;
        }
        self.value_at_index(stable_grid_index(steps).round())
    }

    fn grid_steps(&self, value: f64) -> f64 {
        let distance = value - self.min;
        if distance.is_finite() {
            distance / self.step
        } else {
            value / self.step - self.min / self.step
        }
    }

    fn value_at_index(&self, index: f64) -> f64 {
        if index <= 0. {
            return self.min;
        }
        if index >= stable_grid_index(self.grid_steps(self.max)) {
            return self.max;
        }
        index.mul_add(self.step, self.min).min(self.max)
    }

    fn stepped(&self, delta: f64) -> f64 {
        let value = self.snap(self.value);
        let index = stable_grid_index(self.grid_steps(value));
        let end = stable_grid_index(self.grid_steps(self.max));
        let count = (delta.abs() / self.step).round().max(1.);
        if !index.is_finite() || !end.is_finite() || !count.is_finite() {
            return value + delta;
        }
        let next = if delta > 0. {
            index.floor() + count
        } else {
            index.ceil() - count
        };
        self.value_at_index(next)
    }

    fn write_a11y(&self, node: &mut Node) {
        node.set_label(self.label.to_string());
        self.field.write(node);
        node.set_orientation(Orientation::Horizontal);
        if self.valid() {
            node.set_numeric_value(self.snap(self.value));
            node.set_min_numeric_value(self.min);
            node.set_max_numeric_value(self.max);
            node.set_numeric_value_step(self.step);
            node.set_numeric_value_jump(self.jump());
        }
        if self.enabled() {
            node.add_action(Action::Focus);
            for action in ACTIONS {
                node.add_action(action);
            }
        } else {
            node.set_disabled();
            node.remove_action(Action::Focus);
            for action in ACTIONS {
                node.remove_action(action);
            }
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn a11y_action(
        &self,
        action: Action,
        data: Option<ActionData>,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.handle_a11y_action(action, data, window, cx);
    }

    fn handle_a11y_action(
        &self,
        action: Action,
        data: Option<ActionData>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if !self.enabled() {
            tracing::trace!(
                control = "slider",
                ?action,
                reason = "disabled or invalid",
                "form control action refused"
            );
            return;
        }
        let (name, next) = match (action, data) {
            (Action::Increment, _) => ("increment", self.stepped(self.step)),
            (Action::Decrement, _) => ("decrement", self.stepped(-self.step)),
            (Action::SetValue, Some(ActionData::NumericValue(value))) if value.is_finite() => {
                ("set_value", value)
            }
            _ => return,
        };
        let _span =
            tracing::info_span!("form-control-a11y", control = "slider", action = name).entered();
        self.commit(next, window, cx);
    }

    fn report(&self, next: f64, window: &mut Window, cx: &mut App) {
        let _span = tracing::debug_span!("form-control-change", control = "slider", id = %self.id)
            .entered();
        tracing::debug!("reporting form control change");
        if let Some(change) = &self.change {
            change(next, window, cx);
        }
    }

    fn finish(&self, next: f64, window: &mut Window, cx: &mut App) {
        if let Some(end) = &self.end {
            end(next, window, cx);
        }
    }

    fn commit(&self, next: f64, window: &mut Window, cx: &mut App) {
        let next = self.snap(next);
        if next != self.snap(self.value) {
            self.report(next, window, cx);
            self.finish(next, window, cx);
        }
    }

    fn pointer_value(&self, fraction: f64) -> f64 {
        let fraction = fraction.clamp(0., 1.);
        self.snap(self.min * (1. - fraction) + self.max * fraction)
    }

    fn fraction(&self) -> f32 {
        if !self.valid() {
            return 0.;
        }
        let value = self.snap(self.value);
        let span = self.max - self.min;
        let fraction = if span.is_finite() {
            (value - self.min) / span
        } else {
            (value / 2. - self.min / 2.) / (self.max / 2. - self.min / 2.)
        };
        fraction as f32
    }
}

fn stable_grid_index(index: f64) -> f64 {
    let nearest = index.round();
    if (index - nearest).abs() <= 1e-9 {
        nearest
    } else {
        index
    }
}

impl RenderOnce for Slider {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tooltip = self.tooltip.take();
        let enabled = self.enabled();
        let focus = self
            .focus
            .take()
            .unwrap_or_else(|| control_focus(&self.id, window, cx))
            .tab_stop(enabled);
        let state = window
            .use_keyed_state((self.id.clone(), "slider-interaction"), cx, |_, _| {
                Rc::new(Interaction::default())
            })
            .read(cx)
            .clone();
        if !self.valid() && !state.warned.replace(true) {
            tracing::warn!(id = %self.id, "invalid slider range, value or step");
        }
        if !enabled {
            state.drag_value.set(None);
        }
        let theme = cx.theme();
        let colors = theme.colors();
        let forced_disabled = crate::forced_colors_active(cx) && !enabled;
        let accent = if forced_disabled {
            colors.text_disabled
        } else {
            colors.text_accent
        };
        let border_focused = colors.border_focused;
        let focused_background = colors.element_background;
        let focused = enabled && focus.is_focused(window) && window.last_input_was_keyboard();
        let fraction = self.fraction();
        let slider = Rc::new(self);
        let track_bounds = Rc::new(Cell::new(gpui::Bounds::default()));
        let height = Space::S20.rems(cx);
        let rail = Space::S4.rems(cx);
        let thumb = Space::S12.rems(cx);
        let track = div()
            .id("slider-track")
            .debug_selector(|| "slider-track".into())
            .relative()
            .w_full()
            .h(height)
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top((height - rail) / 2.)
                    .h(rail)
                    .rounded_full()
                    .bg(if forced_disabled {
                        colors.text_disabled
                    } else {
                        colors.border
                    }),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top((height - rail) / 2.)
                    .w(relative(fraction))
                    .h(rail)
                    .rounded_full()
                    .bg(accent),
            )
            .child(
                div()
                    .debug_selector(|| "slider-thumb".into())
                    .absolute()
                    .top((height - thumb) / 2.)
                    .left(relative(fraction))
                    .ml(thumb * -0.5)
                    .size(thumb)
                    .rounded_full()
                    .bg(accent),
            )
            .when(enabled, |track| {
                let slider = slider.clone();
                let state = state.clone();
                let focus = focus.clone();
                let track_bounds = track_bounds.clone();
                track
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                        let bounds = track_bounds.get();
                        if bounds.size.width <= Pixels::ZERO {
                            return;
                        }
                        window.focus(&focus, cx);
                        let next = slider.pointer_value(
                            ((event.position.x - bounds.left()) / bounds.size.width) as f64,
                        );
                        state.drag_value.set(Some(next));
                        if next != slider.snap(slider.value) {
                            slider.report(next, window, cx);
                        }
                        cx.stop_propagation();
                    })
            });
        let track = div()
            .on_children_prepainted({
                let track_bounds = track_bounds.clone();
                move |bounds, _, _| {
                    if let Some(bounds) = bounds.first() {
                        track_bounds.set(*bounds);
                    }
                }
            })
            .child(track);
        let element = h_flex()
            .id(slider.id.clone())
            .debug_selector(|| "slider".into())
            .track_focus(&focus)
            .role(Role::Slider)
            .when_some(tooltip, |control, tooltip| control.tooltip(tooltip))
            .w_full()
            .min_w(Space::S40.rems(cx))
            .relative()
            .px(Space::S8.rems(cx))
            .border_2()
            .a11y_synthetic_children({
                let slider = slider.clone();
                move |builder| slider.write_a11y(builder.parent_node())
            })
            .when(!enabled, |element| {
                element
                    .opacity(if forced_disabled { 1.0 } else { 0.5 })
                    .capture_any_mouse_down(|_, window, _| window.prevent_default())
                    .on_a11y_action(Action::Focus, |_, _, _| {})
            })
            .when(enabled, |element| {
                let keys = slider.clone();
                let element = element
                    .when(focused, |element| {
                        element.child(crate::text_field::control_surface(
                            focused_background,
                            border_focused,
                            Space::S2.px(window, cx),
                        ))
                    })
                    .on_key_down(move |event, window, cx| {
                        if !focus.is_focused(window) || event.keystroke.modifiers.modified() {
                            return;
                        }
                        let next = match event.keystroke.key.as_str() {
                            "right" | "up" => keys.stepped(keys.step),
                            "left" | "down" => keys.stepped(-keys.step),
                            "pageup" => keys.stepped(keys.jump()),
                            "pagedown" => keys.stepped(-keys.jump()),
                            "home" => keys.min,
                            "end" => keys.max,
                            _ => return,
                        };
                        cx.stop_propagation();
                        keys.commit(next, window, cx);
                    });
                ACTIONS
                    .into_iter()
                    .fold(element, |element, action| {
                        let slider = slider.clone();
                        element.on_a11y_action(action, move |data, window, cx| {
                            slider.handle_a11y_action(action, data.cloned(), window, cx);
                        })
                    })
                    .child(drag_listener(slider.clone(), state, track_bounds))
            });
        element.child(div().flex_1().min_w_0().child(track))
    }
}

// Observe window events during a drag so leaving the track does not end it.
fn drag_listener(
    slider: Rc<Slider>,
    state: Rc<Interaction>,
    track_bounds: Rc<Cell<Bounds<Pixels>>>,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |_, (), window, _| {
            let moving = state.clone();
            let changes = slider.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if !phase.capture() {
                    return;
                }
                if event.pressed_button != Some(MouseButton::Left) {
                    if let Some(value) = moving.drag_value.take() {
                        tracing::debug!(id = %changes.id, "slider drag ended without a release");
                        changes.finish(value, window, cx);
                    }
                    return;
                }
                let Some(last) = moving.drag_value.get() else {
                    return;
                };
                let bounds = track_bounds.get();
                if bounds.size.width <= Pixels::ZERO {
                    return;
                }
                let fraction = (event.position.x - bounds.left()) / bounds.size.width;
                let next = changes.pointer_value(f64::from(fraction));
                if next != last {
                    moving.drag_value.set(Some(next));
                    tracing::trace!(id = %changes.id, "reporting slider drag");
                    if let Some(change) = &changes.change {
                        change(next, window, cx);
                    }
                }
            });
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                if phase.capture()
                    && event.button == MouseButton::Left
                    && let Some(value) = state.drag_value.take()
                {
                    slider.finish(value, window, cx);
                }
            });
        },
    )
    .absolute()
    .inset_0()
}
