//! A single-line decimal editor with commit-time validation and stepping.

use super::text_field::FieldChrome;
use crate::{
    Icon, IconName, IconSize, Space, TextInput, TextInputEvent, Tooltip, h_flex,
    text_input::{
        NumberDecrease, NumberIncrease, NumberLargeDecrease, NumberLargeIncrease,
        NumericAccessibility,
    },
};
use gpui::{
    App, AppContext, Context, Entity, EventEmitter, FocusHandle, Focusable, InteractiveElement,
    IntoElement, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled,
    Subscription, Window,
    accesskit::{Action, ActionData, Invalid, Node, Role},
    div,
    prelude::FluentBuilder,
    rems,
};
use std::rc::Rc;
use theme::ActiveTheme;

const ACTIONS: [Action; 3] = [Action::Increment, Action::Decrement, Action::SetValue];

/// A committed number change or confirmation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NumberFieldEvent {
    Changed(f64),
    Confirmed(f64),
}

enum EditState {
    Unchanged,
    Valid { value: f64, clamped: bool },
    Invalid,
}

/// An editable number with a single focus stop.
pub struct NumberField {
    input: Entity<TextInput>,
    pub(crate) menu: crate::text_input::context_menu::Options,
    focus: FocusHandle,
    label: Option<SharedString>,
    help: Option<SharedString>,
    error: Option<SharedString>,
    value: f64,
    decimal: SharedString,
    bounds: Option<(f64, f64)>,
    step: f64,
    large_step: Option<f64>,
    precision: usize,
    disabled: bool,
    empty_range: bool,
    read_only: bool,
    id: gpui::EntityId,
    button_names: [SharedString; 2],
    _subscriptions: [Subscription; 3],
    menu_focus: Vec<Subscription>,
}

impl EventEmitter<NumberFieldEvent> for NumberField {}

impl Focusable for NumberField {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl NumberField {
    #[allow(
        clippy::new_ret_no_self,
        reason = "the builder sets the initial value through value(n)"
    )]
    pub fn new<'a>(window: &mut Window, cx: &'a mut Context<Self>) -> NumberFieldBuilder<'a> {
        let menu = crate::text_input::context_menu::Options::default();
        let input = cx.new(|cx| {
            TextInput::new(window, cx)
                .numeric()
                .show_focus_ring(false)
                .with_menu(menu.clone())
        });
        let focus = input.focus_handle(cx);
        let subscriptions = [
            cx.subscribe(&input, |field, _, event: &TextInputEvent, cx| match event {
                TextInputEvent::Changed => cx.notify(),
                TextInputEvent::Confirmed => field.commit_editor(true, cx),
            }),
            cx.on_focus(&focus, window, |_, _, cx| cx.notify()),
            cx.on_blur(&focus, window, |field, window, cx| {
                field.editor_blurred(window, cx);
            }),
        ];
        let field = Self {
            input,
            menu,
            focus,
            label: None,
            help: None,
            error: None,
            value: 0.,
            decimal: yard_i18n::decimal_separator(cx),
            bounds: None,
            step: 1.,
            large_step: None,
            precision: 0,
            disabled: false,
            empty_range: false,
            read_only: false,
            id: cx.entity_id(),
            button_names: [
                yard_i18n::t(cx, "yard_ui.decrement"),
                yard_i18n::t(cx, "yard_ui.increment"),
            ],
            _subscriptions: subscriptions,
            menu_focus: Vec::new(),
        };
        NumberFieldBuilder(field, cx)
    }

    fn editor_blurred(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu_focus = crate::text_input::context_menu::focused_menu(&self.focus, window, cx)
            .into_iter()
            .flatten()
            .map(|handle| {
                cx.on_blur(&handle, window, |field, window, cx| {
                    if !field.focus.is_focused(window) {
                        field.editor_blurred(window, cx);
                    }
                })
            })
            .collect();
        if self.menu_focus.is_empty() {
            self.commit_on_blur(window, cx);
        }
    }

    fn commit_on_blur(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_editor(false, cx);
        // Notify after the focus-transition draw so observers see the commit.
        let entity = cx.weak_entity();
        window.on_next_frame(move |_, cx| {
            let _ = entity.update(cx, |_, cx| cx.notify());
        });
    }

    pub fn value(&self) -> f64 {
        self.value
    }

    /// Updates the committed value without emitting `Changed`. Pending edits
    /// stay in the editor and take precedence when committed.
    pub fn set_value(&mut self, value: f64, cx: &mut Context<Self>) {
        if value.is_finite() && self.update_committed_value(self.normalized(value), cx) {
            tracing::trace!(id = ?self.id, "number field value set");
            cx.notify();
        }
    }

    pub fn set_label(&mut self, label: Option<SharedString>, cx: &mut Context<Self>) {
        if self.label == label {
            return;
        }
        self.label = label.clone();
        self.input
            .update(cx, |input, cx| input.set_field_label(label, cx));
        tracing::trace!(id = ?self.id, "number field label set");
        cx.notify();
    }

    pub fn set_help(&mut self, help: Option<SharedString>, cx: &mut Context<Self>) {
        if self.help == help {
            return;
        }
        self.help = help;
        tracing::trace!(id = ?self.id, "number field help set");
        self.update_description(cx);
    }

    /// Applies the range at the field's precision. Clamping the committed
    /// value emits one `Changed` and preserves pending edits.
    pub fn set_range(&mut self, bounds: Option<(f64, f64)>, cx: &mut Context<Self>) {
        let old = (self.bounds, self.empty_range);
        self.apply_range(bounds);
        if old == (self.bounds, self.empty_range) {
            return;
        }
        self.input
            .update(cx, |input, cx| input.set_disabled(self.is_disabled(), cx));
        if self.update_committed_value(self.clamp(self.value), cx) {
            cx.emit(NumberFieldEvent::Changed(self.value));
        }
        tracing::trace!(id = ?self.id, "number field range set");
        cx.notify();
    }

    pub fn set_step(&mut self, step: f64, cx: &mut Context<Self>) {
        if !step.is_finite() || step <= 0. || self.step == step {
            return;
        }
        self.step = step;
        tracing::trace!(id = ?self.id, "number field step set");
        cx.notify();
    }

    pub fn set_large_step(&mut self, step: f64, cx: &mut Context<Self>) {
        if !step.is_finite() || step <= 0. || self.large_step == Some(step) {
            return;
        }
        self.large_step = Some(step);
        tracing::trace!(id = ?self.id, "number field large step set");
        cx.notify();
    }

    pub fn set_disabled(&mut self, disabled: bool, cx: &mut Context<Self>) {
        if self.disabled == disabled {
            return;
        }
        self.disabled = disabled;
        self.input
            .update(cx, |input, cx| input.set_disabled(self.is_disabled(), cx));
        cx.notify();
    }

    pub fn set_read_only(&mut self, read_only: bool, cx: &mut Context<Self>) {
        if self.read_only == read_only {
            return;
        }
        self.read_only = read_only;
        self.input
            .update(cx, |input, cx| input.set_read_only(read_only, cx));
        cx.notify();
    }

    pub fn set_error(&mut self, error: Option<SharedString>, cx: &mut Context<Self>) {
        if self.error == error {
            return;
        }
        self.error = error;
        self.update_description(cx);
    }

    fn update_description(&self, cx: &mut Context<Self>) {
        let description = self.description();
        self.input.update(cx, |input, cx| {
            input.set_field_accessibility(description, self.error.is_some(), cx)
        });
        cx.notify();
    }

    pub fn input(&self) -> &Entity<TextInput> {
        &self.input
    }

    fn is_disabled(&self) -> bool {
        self.disabled || self.empty_range
    }

    fn editable(&self) -> bool {
        !self.is_disabled() && !self.read_only
    }
    fn jump(&self) -> f64 {
        self.large_step
            .unwrap_or_else(|| (self.step * 10.).min(f64::MAX))
    }

    fn description(&self) -> Option<SharedString> {
        match (&self.error, &self.help) {
            (Some(error), Some(help)) => Some(format!("{error}. {help}").into()),
            (error, help) => error.clone().or_else(|| help.clone()),
        }
    }

    fn apply_range(&mut self, bounds: Option<(f64, f64)>) {
        let Some((min, max)) =
            bounds.filter(|(min, max)| min.is_finite() && max.is_finite() && min <= max)
        else {
            self.bounds = None;
            self.empty_range = false;
            return;
        };
        let scale = 10_f64.powi(self.precision as i32);
        let min = inward_bound(min, scale, 1.);
        let max = inward_bound(max, scale, -1.);
        // A range narrower than its display precision can have no legal value.
        self.empty_range = min > max;
        self.bounds = (min <= max).then_some((min, max));
    }

    fn clamp(&self, value: f64) -> f64 {
        self.bounds
            .map_or(value, |(min, max)| value.clamp(min, max))
    }

    fn normalized(&self, value: f64) -> f64 {
        let scale = 10_f64.powi(self.precision as i32);
        let scaled = value * scale;
        self.clamp(if scaled.is_finite() {
            scaled.round() / scale
        } else {
            value
        })
    }

    fn formatted(&self) -> String {
        format!("{:.*}", self.precision, self.value()).replace('.', &self.decimal)
    }

    fn update_committed_value(&mut self, next: f64, cx: &mut Context<Self>) -> bool {
        if self.value == next {
            return false;
        }
        let untouched = self.input.read(cx).text() == self.formatted();
        self.value = next;
        if untouched {
            self.write_value(cx);
        }
        true
    }

    fn write_value(&mut self, cx: &mut Context<Self>) {
        let text = self.formatted();
        self.input.update(cx, |input, cx| {
            if input.text() != text {
                input.set_text(text, cx);
            }
        });
    }

    fn change(&mut self, next: f64, cx: &mut Context<Self>) {
        let next = self.normalized(next);
        let changed = self.value() != next;
        self.value = next;
        self.write_value(cx);
        cx.notify();
        if changed {
            let _span = tracing::debug_span!("form-control-change", control = "number_field", id = ?self.id).entered();
            tracing::debug!("reporting form control change");
            cx.emit(NumberFieldEvent::Changed(next));
        }
    }

    fn edit_state(&self, cx: &App) -> EditState {
        let text = self.input.read(cx).text();
        if text == self.formatted() {
            EditState::Unchanged
        } else if let Some(value) = parse_locale(text, &self.decimal) {
            EditState::Valid {
                value: self.normalized(value),
                clamped: self.clamp(value) != value,
            }
        } else {
            EditState::Invalid
        }
    }

    /// Commits valid text without confirming the field. Invalid text is kept
    /// as typed and returns `None`; `value()` remains the last committed value.
    pub fn commit(&mut self, cx: &mut Context<Self>) -> Option<f64> {
        if !self.editable() {
            return Some(self.value());
        }
        let state = self.edit_state(cx);
        let _span = tracing::info_span!("number-field-commit", id = ?self.id).entered();
        tracing::debug!(
            valid = !matches!(state, EditState::Invalid),
            clamped = matches!(state, EditState::Valid { clamped: true, .. }),
            "committed number field"
        );
        match state {
            EditState::Unchanged => {}
            EditState::Valid { value, .. } => self.change(value, cx),
            EditState::Invalid => return None,
        }
        Some(self.value())
    }

    fn commit_editor(&mut self, confirmed: bool, cx: &mut Context<Self>) {
        if !self.editable() {
            return;
        }
        if self.commit(cx).is_none() {
            self.write_value(cx);
            cx.notify();
        }
        if confirmed {
            cx.emit(NumberFieldEvent::Confirmed(self.value()));
        }
    }

    fn step_disabled(&self, increase: bool, cx: &App) -> bool {
        let value = match self.edit_state(cx) {
            EditState::Valid { value, .. } => value,
            _ => self.value(),
        };
        !self.editable()
            || self.bounds.is_some_and(
                |(min, max)| {
                    if increase { value >= max } else { value <= min }
                },
            )
    }

    fn move_by(&mut self, delta: f64, cx: &mut Context<Self>) {
        if !self.editable() {
            return;
        }
        let value = match self.edit_state(cx) {
            EditState::Valid { value, .. } => value,
            _ => self.value(),
        };
        let next = (value + delta).clamp(-f64::MAX, f64::MAX);
        self.change(next, cx);
    }

    fn numeric_accessibility(
        &self,
        action: impl Fn(Action, Option<&ActionData>, &mut Window, &mut App) + 'static,
    ) -> NumericAccessibility {
        NumericAccessibility {
            value: self.value(),
            bounds: self.bounds,
            step: self.step,
            jump: self.jump(),
            action: Rc::new(action),
        }
    }

    #[doc(hidden)]
    pub fn a11y_node(&self, cx: &App) -> Node {
        let mut node = Node::new(Role::SpinButton);
        if let Some(label) = &self.label {
            node.set_label(label.to_string());
        }
        node.set_value(self.input.read(cx).text());
        if let Some(description) = self.description() {
            node.set_description(description.to_string());
        }
        self.numeric_accessibility(|_, _, _, _| {}).write(&mut node);
        if self.error.is_some() {
            node.set_invalid(Invalid::True);
        }
        if self.is_disabled() {
            node.set_disabled();
        } else {
            node.add_action(Action::Focus);
        }
        if self.read_only {
            node.set_read_only();
        }
        if self.editable() {
            for action in ACTIONS {
                node.add_action(action);
            }
        }
        node
    }

    #[doc(hidden)]
    pub fn a11y_button_nodes(&self, cx: &App) -> [Node; 2] {
        [false, true].map(|increase| {
            let mut node = Node::new(Role::Button);
            self.write_button_a11y(increase, &mut node, cx);
            node
        })
    }

    fn write_button_a11y(&self, increase: bool, node: &mut Node, cx: &App) {
        node.set_label(self.button_names[usize::from(increase)].to_string());
        if self.step_disabled(increase, cx) {
            node.set_disabled();
        } else {
            node.add_action(Action::Click);
        }
    }

    #[doc(hidden)]
    pub fn a11y_action(
        &mut self,
        action: Action,
        data: Option<ActionData>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.editable() {
            tracing::trace!(
                control = "number_field",
                ?action,
                reason = "disabled or read-only",
                "form control action refused"
            );
            return;
        }
        let action_name = match action {
            Action::Increment => "increment",
            Action::Decrement => "decrement",
            Action::SetValue => "set_value",
            _ => return,
        };
        let _span = tracing::info_span!(
            "form-control-a11y",
            control = "number_field",
            action = action_name
        )
        .entered();
        match action {
            Action::Increment => self.move_by(self.step, cx),
            Action::Decrement => self.move_by(-self.step, cx),
            Action::SetValue => {
                let value = match data {
                    Some(ActionData::NumericValue(value)) if value.is_finite() => Some(value),
                    Some(ActionData::Value(value)) => parse_locale(&value, &self.decimal),
                    _ => None,
                };
                if let Some(value) = value {
                    self.change(value, cx);
                }
            }
            _ => {}
        }
    }

    fn button(&self, increase: bool, cx: &Context<Self>) -> impl IntoElement + use<> {
        let id = if increase {
            "number-field-increment"
        } else {
            "number-field-decrement"
        };
        let disabled = self.step_disabled(increase, cx);
        let delta = if increase { self.step } else { -self.step };
        let step = cx.listener(move |field, _: &(), _, cx| {
            if disabled || field.step_disabled(increase, cx) {
                tracing::trace!(
                    control = "number_field",
                    action = "click",
                    reason = "disabled",
                    "form control action refused"
                );
                return;
            }
            field.move_by(delta, cx);
        });
        let label = self.button_names[usize::from(increase)].clone();
        let colors = cx.theme().colors();
        let icon = if increase {
            IconName::Plus
        } else {
            IconName::Dash
        };
        let color = if disabled {
            colors.icon_disabled
        } else {
            colors.icon
        };
        h_flex()
            .id(id)
            .debug_selector(move || id.into())
            .role(Role::Button)
            .on_a11y_action(Action::Click, move |_, window, cx| step(&(), window, cx))
            .aria_label(label.clone())
            .tooltip(Tooltip::text(label))
            .size(Space::S20.rems(cx) + rems(0.125))
            .flex_none()
            .justify_center()
            .child(Icon::new(icon).size(IconSize::Small).tint(color))
            // TODO(accesskit-disabled-buttons-atspi): In accesskit_atspi_common 0.21.2,
            // NodeWrapper::state (src/node.rs) now omits Enabled and Sensitive for
            // disabled nodes. Keep this until the Linux runner confirms disabled
            // stepper buttons are announced as disabled.
            // https://github.com/Riso-platform-factory/YARD/issues/27
            .when(disabled, |button| {
                button.a11y_synthetic_children(|builder| {
                    let node = builder.parent_node();
                    node.set_disabled();
                    node.remove_action(Action::Click);
                })
            })
            .when(!disabled, |button| {
                button
                    .rounded_sm()
                    .hover(|style| style.bg(colors.ghost_element_hover))
                    .active(|style| style.bg(colors.ghost_element_active))
                    .cursor_pointer()
                    .on_click(cx.listener(move |field, _, _, cx| field.move_by(delta, cx)))
            })
    }
}

fn parse_locale(text: &str, separator: &str) -> Option<f64> {
    if separator != "." && text.contains('.') {
        return None;
    }
    parse(&text.replace(separator, "."))
}

fn parse(text: &str) -> Option<f64> {
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    let mut dot = false;
    if digits.bytes().any(|byte| {
        if byte == b'.' && !dot {
            dot = true;
            false
        } else {
            !byte.is_ascii_digit()
        }
    }) {
        return None;
    }
    text.parse::<f64>().ok().filter(|value| value.is_finite())
}

impl Render for NumberField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let decimal = yard_i18n::decimal_separator(cx);
        if self.decimal != decimal && !self.focus.is_focused(window) {
            self.decimal = decimal;
            self.write_value(cx);
            cx.notify();
        }
        self.button_names = [
            yard_i18n::t(cx, "yard_ui.decrement"),
            yard_i18n::t(cx, "yard_ui.increment"),
        ];
        let weak = cx.weak_entity();
        let numeric = self.numeric_accessibility(move |action, data, window, cx| {
            let _ = weak.update(cx, |field, cx| {
                field.a11y_action(action, data.cloned(), window, cx)
            });
        });
        self.input
            .update(cx, |input, cx| input.set_numeric_accessibility(numeric, cx));
        let editor = h_flex()
            .w_full()
            .gap(Space::S4.rems(cx))
            .child(div().flex_1().min_w_0().child(self.input.clone()))
            .child(self.button(false, cx))
            .child(self.button(true, cx));
        div()
            .key_context("NumberField")
            .on_action(
                cx.listener(|field, _: &NumberIncrease, _, cx| field.move_by(field.step, cx)),
            )
            .on_action(
                cx.listener(|field, _: &NumberDecrease, _, cx| field.move_by(-field.step, cx)),
            )
            .on_action(
                cx.listener(|field, _: &NumberLargeIncrease, _, cx| {
                    field.move_by(field.jump(), cx)
                }),
            )
            .on_action(
                cx.listener(|field, _: &NumberLargeDecrease, _, cx| {
                    field.move_by(-field.jump(), cx)
                }),
            )
            .child(
                FieldChrome {
                    focus: &self.focus,
                    menu: &self.menu,
                    label: self.label.clone(),
                    help: self.help.clone(),
                    error: self.error.clone(),
                    disabled: self.is_disabled(),
                }
                .render(editor.into_any_element(), &self.input, window, cx),
            )
    }
}

/// Configures a NumberField before it is rendered.
pub struct NumberFieldBuilder<'a>(pub(crate) NumberField, &'a mut App);

impl NumberFieldBuilder<'_> {
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.0.label = Some(label.into());
        self
    }

    pub fn help(mut self, help: impl Into<SharedString>) -> Self {
        self.0.help = Some(help.into());
        self
    }

    pub fn error(mut self, error: impl Into<SharedString>) -> Self {
        self.0.error = Some(error.into());
        self
    }

    pub fn range(mut self, min: f64, max: f64) -> Self {
        self.0.bounds = Some((min, max));
        self
    }

    pub fn step(mut self, step: f64) -> Self {
        if step.is_finite() && step > 0. {
            self.0.step = step;
        }
        self
    }

    pub fn large_step(mut self, step: f64) -> Self {
        if step.is_finite() && step > 0. {
            self.0.large_step = Some(step);
        }
        self
    }

    pub fn precision(mut self, precision: usize) -> Self {
        self.0.precision = precision.min(308);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.0.disabled = disabled;
        self
    }
    pub fn read_only(mut self, read_only: bool) -> Self {
        self.0.read_only = read_only;
        self
    }

    /// Builds the field with the supplied initial value.
    pub fn value(mut self, value: f64) -> NumberField {
        if value.is_finite() {
            self.0.value = value;
        }
        self.build()
    }

    /// Builds the field with its default initial value.
    pub fn build(mut self) -> NumberField {
        self.0.apply_range(self.0.bounds);
        self.0.value = self.0.normalized(self.0.value);
        let text = self.0.formatted();
        let description = self.0.description();
        self.0.input.update(self.1, |input, cx| {
            input.set_text(text, cx);
            if let Some(label) = &self.0.label {
                input.set_label(label.clone(), cx);
            }
            input.set_disabled(self.0.is_disabled(), cx);
            input.set_read_only(self.0.read_only, cx);
            input.set_field_accessibility(description, self.0.error.is_some(), cx);
        });
        self.0
    }
}

fn inward_bound(value: f64, scale: f64, direction: f64) -> f64 {
    let units = (value * scale).round();
    if !units.is_finite() {
        return value;
    }
    // Compare in value units so a decimal already on the grid stays there
    // even if multiplying by the scale incurred a small rounding error.
    let rounded = units / scale;
    if (rounded - value) * direction < 0. {
        (units + direction) / scale
    } else {
        rounded
    }
}
