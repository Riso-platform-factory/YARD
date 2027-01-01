use super::{
    PickerKey, Refusal,
    accessibility::{Rendered, Semantic, track_actions},
    feedback::{self, Kind, decorate},
    named,
};
use crate::{Label, Space, TextColor, h_flex};
use gpui::{
    App, Context, Entity, FocusHandle, FocusOutEvent, InteractiveElement, IntoElement, Keystroke,
    MouseButton, ParentElement, SharedString, StatefulInteractiveElement, Styled, Window,
    accesskit::{Action, ActionData, Node, Role},
    prelude::FluentBuilder,
};
use std::{cell::RefCell, rc::Rc};
use theme::ActiveTheme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Segment {
    index: usize,
    pub(super) key: &'static str,
    min: i32,
    max: i32,
    width: usize,
}

impl Segment {
    pub(super) const fn new(
        index: usize,
        key: &'static str,
        min: i32,
        max: i32,
        width: usize,
    ) -> Self {
        Self {
            index,
            key,
            min,
            max,
            width,
        }
    }

    pub(super) fn index(self) -> usize {
        self.index
    }

    pub(super) fn contains(self, value: i32) -> bool {
        (self.min..=self.max).contains(&value)
    }
}

pub(super) struct Draft {
    pub(super) values: [Option<i32>; 3],
    typing: Option<(Segment, usize)>,
}

impl Draft {
    fn new(values: [Option<i32>; 3]) -> Self {
        Self {
            values,
            typing: None,
        }
    }

    pub(super) fn set(&mut self, segment: Segment, value: i32) {
        self.values[segment.index()] = Some(value);
        self.typing = None;
    }

    fn push(&mut self, segment: Segment, digit: i32) {
        let (value, count) = match self.typing {
            Some((active, count)) if active == segment && count < segment.width => (
                self.values[segment.index()].unwrap_or_default() * 10 + digit,
                count + 1,
            ),
            _ => (digit, 1),
        };
        self.set(segment, value);
        self.typing = Some((segment, count));
    }
}

struct RefusedEdit<V> {
    refusal: EditRefusal<V>,
    segment: Segment,
}

pub(super) enum EditRefusal<V> {
    Candidate(V),
    Invalid(Refusal),
    Step(Refusal),
}

pub(super) struct EditState<V> {
    draft: Option<Draft>,
    refused: Option<RefusedEdit<V>>,
}

impl<V> Default for EditState<V> {
    fn default() -> Self {
        Self {
            draft: None,
            refused: None,
        }
    }
}

impl<V> EditState<V> {
    pub(super) fn cancel(&mut self, window: &mut Window) {
        let edited = self.draft.take().is_some();
        let refused = self.refused.take().is_some();
        if edited || refused {
            window.refresh();
        }
    }

    pub(super) fn clear_refusal(&mut self) {
        self.refused = None;
    }
}

pub(super) fn localize_digits(text: &str, digits: [char; 10]) -> SharedString {
    text.chars()
        .map(|ch| ch.to_digit(10).map_or(ch, |index| digits[index as usize]))
        .collect::<String>()
        .into()
}

fn digit(ch: char, digits: [char; 10]) -> Option<u32> {
    ch.to_digit(10).or_else(|| {
        digits
            .iter()
            .position(|&digit| digit == ch)
            .map(|index| index as u32)
    })
}

fn typed_char(keystroke: &Keystroke) -> Option<char> {
    let modifiers = keystroke.modifiers;
    if modifiers.control || modifiers.alt || modifiers.platform {
        return None;
    }
    let mut chars = keystroke
        .key_char
        .as_deref()
        .unwrap_or(&keystroke.key)
        .chars();
    let first = chars.next()?;
    chars.next().is_none().then_some(first)
}

pub(super) type OnChange<V> = Rc<dyn Fn(Option<V>, &mut Window, &mut App)>;

pub(super) trait Segmented: Sized + 'static {
    type Value: Copy;
    const KIND: Kind;

    fn editor(&self) -> &EditState<Self::Value>;
    fn editor_mut(&mut self) -> &mut EditState<Self::Value>;
    fn owned_parts(&self) -> [Option<i32>; 3];
    fn assemble(&self, draft: &Draft) -> Result<Self::Value, Refusal>;
    fn check(&self, candidate: Self::Value) -> Result<(), Refusal>;
    fn problem(&self) -> Option<Refusal>;
    fn disabled(&self) -> bool;
    fn help(&self) -> Option<&SharedString>;
    fn digits(&self) -> [char; 10];
    fn ordered_segments(&self) -> impl Iterator<Item = Segment> + '_;
    fn segment_focus(&self, segment: Segment) -> &FocusHandle;
    fn rendered(&self) -> &Rc<RefCell<Rendered>>;
    fn selector(&self, suffix: &str) -> String;
    fn owned_value(&self) -> Option<Self::Value>;
    fn on_change(&self) -> Option<OnChange<Self::Value>>;

    fn step_increment(&self, _: Segment, key: &str) -> bool {
        key == "up"
    }

    fn display_width(&self, segment: Segment) -> usize {
        segment.width
    }

    fn submit(
        &mut self,
        value: Result<Option<Self::Value>, Refusal>,
        via: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.disabled() {
            return false;
        }
        let value = value.and_then(|value| {
            if let Some(candidate) = value {
                self.check(candidate)?;
            }
            Ok(value)
        });
        feedback::submit(Self::KIND, value, via, |value| {
            self.editor_mut().cancel(window);
            if let Some(change) = self.on_change() {
                change(value, window, cx);
            }
            window.refresh();
        })
    }

    fn value_in(&self, segment: Segment) -> Option<i32> {
        self.editor().draft.as_ref().map_or_else(
            || self.owned_parts()[segment.index()],
            |draft| draft.values[segment.index()],
        )
    }

    fn segment_display(&self, segment: Segment) -> SharedString {
        self.value_in(segment).map_or_else(
            || "-".repeat(segment.width).into(),
            |value| {
                let width = self
                    .editor()
                    .draft
                    .as_ref()
                    .and_then(|draft| draft.typing)
                    .filter(|(active, _)| *active == segment)
                    .map_or_else(|| self.display_width(segment), |(_, count)| count);
                localize_digits(&format!("{value:0width$}"), self.digits())
            },
        )
    }

    fn edit(&mut self) -> &mut Draft {
        let parts = self.owned_parts();
        let editor = self.editor_mut();
        editor.clear_refusal();
        editor.draft.get_or_insert_with(|| Draft::new(parts))
    }

    fn end_typing(&mut self) {
        if let Some(draft) = &mut self.editor_mut().draft {
            draft.typing = None;
        }
    }

    fn edit_refusal(&self) -> Option<Refusal> {
        match self.editor().refused.as_ref()?.refusal {
            EditRefusal::Candidate(value) => self.check(value).err(),
            EditRefusal::Invalid(reason) | EditRefusal::Step(reason) => Some(reason),
        }
    }

    fn message(&self) -> Option<Refusal> {
        self.edit_refusal().or_else(|| self.problem())
    }

    fn segment_feedback(&self, node: &mut Node, segment: Segment, cx: &App) {
        let reason = match &self.editor().refused {
            Some(edit) if edit.segment != segment => None,
            _ => self.message(),
        };
        decorate(node, Self::KIND, reason, self.help(), cx);
        if self.disabled() {
            node.set_disabled();
        }
    }

    fn step(
        &mut self,
        segment: Segment,
        increment: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let value = if let Some(current) = self.value_in(segment) {
            let delta = if increment { 1 } else { -1 };
            let next = current + delta;
            match Self::KIND {
                Kind::Date | Kind::Range => next.clamp(segment.min, segment.max),
                Kind::Time if segment.contains(current) && segment.contains(next) => next,
                Kind::Time => {
                    let reason = if segment.contains(current) {
                        Refusal::Bounds
                    } else {
                        Refusal::Impossible
                    };
                    feedback::record_refusal(Self::KIND, reason);
                    self.refuse_edit(segment, EditRefusal::Step(reason), window);
                    self.segment_focus(segment).focus(window, cx);
                    return false;
                }
            }
        } else {
            segment.min
        };
        self.edit().set(segment, value);
        true
    }

    fn segment_key(
        &mut self,
        segment: Segment,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disabled() {
            return;
        }
        match key {
            "up" | "down" => {
                tracing::trace!(kind = Self::KIND.as_str(), "stepped picker segment");
                self.step(segment, self.step_increment(segment, key), window, cx);
            }
            "enter" => self.commit_draft(segment, "segment", window, cx),
            "escape" => self.editor_mut().cancel(window),
            "left" | "right" => {
                tracing::trace!(kind = Self::KIND.as_str(), "moved between picker segments");
                let next = {
                    let mut segments = self.ordered_segments();
                    let mut previous = None;
                    loop {
                        match segments.next() {
                            Some(current) if current == segment => {
                                break if key == "left" {
                                    previous
                                } else {
                                    segments.next()
                                };
                            }
                            Some(current) => previous = Some(current),
                            None => break None,
                        }
                    }
                };
                if let Some(next) = next {
                    self.segment_focus(next).focus(window, cx);
                    self.end_typing();
                }
            }
            _ => {}
        }
        window.refresh();
    }

    fn commit_on_blur(
        &mut self,
        event: FocusOutEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let segment = self
            .ordered_segments()
            .find(|&segment| self.segment_focus(segment) == &event.blurred)
            .or_else(|| self.ordered_segments().next());
        if let Some(segment) = segment {
            self.commit_draft(segment, "blur", window, cx);
        }
    }

    fn commit_draft(
        &mut self,
        segment: Segment,
        via: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor = self.editor();
        if editor
            .refused
            .as_ref()
            .is_some_and(|edit| matches!(edit.refusal, EditRefusal::Step(_)))
        {
            if via == "blur" {
                self.editor_mut().cancel(window);
            }
            return;
        }
        if let Some(draft) = &editor.draft {
            self.submit_edit(segment, self.assemble(draft), via, window, cx);
        }
    }

    fn submit_edit(
        &mut self,
        segment: Segment,
        value: Result<Self::Value, Refusal>,
        via: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.submit(value.map(Some), via, window, cx) {
            let refusal = match value {
                Ok(candidate) => EditRefusal::Candidate(candidate),
                Err(reason) => EditRefusal::Invalid(reason),
            };
            self.refuse_edit(segment, refusal, window);
            if via != "blur" {
                self.segment_focus(segment).focus(window, cx);
            }
        }
    }

    fn refuse_edit(
        &mut self,
        segment: Segment,
        refusal: EditRefusal<Self::Value>,
        window: &mut Window,
    ) {
        self.editor_mut().refused = Some(RefusedEdit { refusal, segment });
        window.refresh();
    }

    fn segment_node(&self, segment: Segment, cx: &App) -> Node {
        let mut node = Node::new(Role::SpinButton);
        node.set_label(Self::KIND.translate(cx, segment.key).to_string());
        node.set_value(self.segment_display(segment).to_string());
        if let Some(value) = self.value_in(segment) {
            node.set_numeric_value(f64::from(value));
        }
        node.set_min_numeric_value(f64::from(segment.min));
        node.set_max_numeric_value(f64::from(segment.max));
        node.set_numeric_value_step(1.);
        self.segment_feedback(&mut node, segment, cx);
        node
    }

    fn segment_action(
        &mut self,
        segment: Segment,
        action: Action,
        data: Option<&ActionData>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disabled() {
            return;
        }
        match action {
            Action::Increment | Action::Decrement => {
                if !self.step(segment, action == Action::Increment, window, cx) {
                    return;
                }
            }
            Action::SetValue => {
                let value = match data {
                    Some(ActionData::NumericValue(value))
                        if value.fract() == 0.
                            && (f64::from(segment.min)..=f64::from(segment.max))
                                .contains(value) =>
                    {
                        Some(*value as i32)
                    }
                    Some(ActionData::Value(text)) if !text.is_empty() => text
                        .chars()
                        .try_fold(0i32, |value, ch| {
                            value
                                .checked_mul(10)?
                                .checked_add(digit(ch, self.digits())? as i32)
                        })
                        .filter(|value| (segment.min..=segment.max).contains(value)),
                    _ => None,
                };
                let Some(value) = value else {
                    self.submit_edit(
                        segment,
                        Err(Refusal::Impossible),
                        "segment-accessibility",
                        window,
                        cx,
                    );
                    return;
                };
                self.edit().set(segment, value);
            }
            _ => return,
        }
        self.commit_draft(segment, "segment-accessibility", window, cx);
    }

    fn render_segment(
        &self,
        state: &Entity<Self>,
        segment: Segment,
        first: bool,
        window: &Window,
        cx: &App,
    ) -> impl IntoElement {
        let focus = self.segment_focus(segment);
        let colors = cx.theme().colors();
        let node = self.segment_node(segment, cx);
        let disabled = self.disabled();
        let weak = state.downgrade();
        let mut semantic = Semantic::new(node);
        if !disabled {
            for action in [Action::Increment, Action::Decrement, Action::SetValue] {
                let weak = weak.clone();
                semantic = semantic.on_action(action, move |data, window, cx| {
                    // Fails only when the view or window has gone.
                    weak.update(cx, |state, cx| {
                        state.segment_action(segment, action, data, window, cx)
                    })
                    .ok();
                });
            }
        }
        let (control, actions) = semantic.attach(named(
            h_flex(),
            self.selector(&format!("segment/{}", segment.key)),
        ));
        let control = control
            .track_focus(&focus.clone().tab_stop(first && !disabled))
            .justify_center()
            .min_w(if segment.width == 4 {
                Space::S32.rems(cx)
            } else {
                Space::S20.rems(cx)
            })
            .rounded_sm()
            .px(Space::S2.rems(cx))
            .child(
                Label::new(self.segment_display(segment)).color(if disabled {
                    TextColor::Disabled
                } else if self.value_in(segment).is_none() {
                    TextColor::Placeholder
                } else {
                    TextColor::Default
                }),
            )
            .when(!disabled, |control| {
                control
                    .hover(|style| style.bg(colors.ghost_element_hover))
                    .when(matches!(Self::KIND, Kind::Time), |control| {
                        control.active(|style| style.bg(colors.ghost_element_active))
                    })
                    .on_mouse_down(MouseButton::Left, {
                        let focus = focus.clone();
                        let weak = weak.clone();
                        move |_, window, cx| {
                            focus.focus(window, cx);
                            // Fails only when the view or window has gone.
                            weak.update(cx, |state, _| state.end_typing()).ok();
                        }
                    })
                    .on_action({
                        let weak = weak.clone();
                        move |key: &PickerKey, window, cx| {
                            // Fails only when the view or window has gone.
                            weak.update(cx, |state, cx| {
                                state.segment_key(segment, key.0, window, cx)
                            })
                            .ok();
                        }
                    })
                    .on_key_down({
                        let weak = weak.clone();
                        move |event, window, cx| {
                            if let Some(ch) = typed_char(&event.keystroke) {
                                let handled = weak
                                    .update(cx, |state, _| {
                                        let Some(digit) = digit(ch, state.digits()) else {
                                            return false;
                                        };
                                        tracing::trace!(
                                            kind = Self::KIND.as_str(),
                                            "edited picker segment"
                                        );
                                        state.edit().push(segment, digit as i32);
                                        window.refresh();
                                        true
                                    })
                                    .unwrap_or(false);
                                if handled {
                                    cx.stop_propagation();
                                }
                            }
                        }
                    })
            });
        let control = track_actions(self.rendered(), actions, control);
        crate::button::with_focus_ring(control, focus, window, cx)
    }
}
