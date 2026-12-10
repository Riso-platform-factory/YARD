use super::{
    PickerKey, Refusal, RefusedEdit, State,
    accessibility::{PICKER, Semantic, segment_id},
    named, tr,
};
use crate::{Label, Space, TextColor, h_flex};
use chrono::{Datelike, NaiveDate};
use gpui::{
    App, Context, Entity, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, Styled, Window,
    accesskit::{Action, ActionData, Node, Role},
    prelude::FluentBuilder,
};
use theme::ActiveTheme;
use yard_i18n::{DateField, DateFieldPart};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Segment(DateField);

impl Segment {
    pub(super) fn index(self) -> usize {
        match self.0 {
            DateField::Year => 0,
            DateField::Month => 1,
            DateField::Day => 2,
        }
    }

    pub(super) fn key(self) -> &'static str {
        match self.0 {
            DateField::Year => "year",
            DateField::Month => "month",
            DateField::Day => "day",
        }
    }

    fn max(self) -> u32 {
        match self.0 {
            DateField::Year => 9999,
            DateField::Month => 12,
            DateField::Day => 31,
        }
    }

    fn width(self) -> usize {
        if self.0 == DateField::Year { 4 } else { 2 }
    }

    fn label(self, cx: &App) -> SharedString {
        tr(cx, self.key())
    }
}

pub(super) struct Draft {
    values: [Option<i32>; 3],
    typing: Option<(Segment, usize)>,
}

impl Draft {
    fn new(date: Option<NaiveDate>) -> Self {
        Self {
            values: date.map_or([None; 3], |date| {
                [
                    Some(date.year()),
                    Some(date.month() as i32),
                    Some(date.day() as i32),
                ]
            }),
            typing: None,
        }
    }

    fn set(&mut self, segment: Segment, value: i32) {
        self.values[segment.index()] = Some(value);
        self.typing = None;
    }

    fn push(&mut self, segment: Segment, digit: i32) {
        let (value, count) = match self.typing {
            Some((active, count)) if active == segment && count < segment.width() => (
                self.values[segment.index()].unwrap_or_default() * 10 + digit,
                count + 1,
            ),
            _ => (digit, 1),
        };
        self.set(segment, value);
        self.typing = Some((segment, count));
    }

    fn date(&self) -> Result<Option<NaiveDate>, Refusal> {
        let [Some(year), Some(month), Some(day)] = self.values else {
            return Err(Refusal::Impossible);
        };
        NaiveDate::from_ymd_opt(year, month as u32, day as u32)
            .map(Some)
            .ok_or(Refusal::Impossible)
    }
}

pub(super) fn localize_digits(text: &str, digits: [char; 10]) -> SharedString {
    text.chars()
        .map(|ch| ch.to_digit(10).map_or(ch, |index| digits[index as usize]))
        .collect::<String>()
        .into()
}

impl State {
    pub(super) fn segments(&self) -> impl Iterator<Item = Segment> + '_ {
        self.parts.iter().filter_map(|part| match part {
            DateFieldPart::Field(field) => Some(Segment(*field)),
            DateFieldPart::Literal(_) => None,
        })
    }

    fn value_in(&self, segment: Segment) -> Option<i32> {
        self.draft.as_ref().map_or_else(
            || Draft::new(self.props.value).values[segment.index()],
            |draft| draft.values[segment.index()],
        )
    }

    fn digit(&self, ch: char) -> Option<u32> {
        ch.to_digit(10).or_else(|| {
            self.digits
                .iter()
                .position(|&digit| digit == ch)
                .map(|index| index as u32)
        })
    }

    fn segment_display(&self, segment: Segment) -> SharedString {
        let width = segment.width();
        self.value_in(segment).map_or_else(
            || "-".repeat(width).into(),
            |value| {
                let is_typing = self
                    .draft
                    .as_ref()
                    .and_then(|draft| draft.typing)
                    .filter(|(active, _)| *active == segment);
                let width = is_typing.map_or(width, |(_, count)| count);
                localize_digits(&format!("{value:0width$}"), self.digits)
            },
        )
    }

    fn edit(&mut self) -> &mut Draft {
        self.refused_edit = None;
        self.draft
            .get_or_insert_with(|| Draft::new(self.props.value))
    }

    fn step(&mut self, segment: Segment, increment: bool) {
        let value = self.value_in(segment).map_or(1, |value| {
            (if increment {
                value.saturating_add(1)
            } else {
                value.saturating_sub(1)
            })
            .clamp(1, segment.max() as i32)
        });
        self.edit().set(segment, value);
    }

    fn segment_key(
        &mut self,
        segment: Segment,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.props.disabled {
            return;
        }
        match key {
            "up" | "down" => {
                tracing::trace!("stepped date segment");
                self.step(segment, key == "up");
            }
            "enter" => {
                if let Some(draft) = &self.draft {
                    self.submit_edit(segment, draft.date(), "segment", window, cx);
                }
            }
            "escape" => self.cancel_edit(window, cx),
            "left" | "right" => {
                tracing::trace!("moved between date segments");
                let segments: Vec<_> = self.segments().collect();
                if let Some(current) = segments.iter().position(|&field| field == segment) {
                    let next = if key == "left" {
                        current.checked_sub(1)
                    } else {
                        Some(current + 1)
                    };
                    if let Some(next) = next.and_then(|index| segments.get(index)) {
                        self.segment_focus[next.index()].focus(window, cx);
                        if let Some(draft) = &mut self.draft {
                            draft.typing = None;
                        }
                    }
                }
            }
            _ => {}
        }
        window.refresh();
    }

    fn submit_edit(
        &mut self,
        segment: Segment,
        value: Result<Option<NaiveDate>, Refusal>,
        via: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.submit(value, via, window, cx) {
            self.refused_edit = Some(RefusedEdit {
                candidate: value.ok().flatten(),
                segment,
            });
            self.segment_focus[segment.index()].focus(window, cx);
            window.refresh();
        }
    }

    pub(super) fn segment_node(&self, segment: Segment, cx: &App) -> Node {
        let mut node = Node::new(Role::SpinButton);
        node.set_label(segment.label(cx).to_string());
        node.set_value(self.segment_display(segment).to_string());
        if let Some(value) = self.value_in(segment) {
            node.set_numeric_value(f64::from(value));
        }
        node.set_min_numeric_value(1.);
        node.set_max_numeric_value(f64::from(segment.max()));
        node.set_numeric_value_step(1.);
        let refused = self
            .refused_edit
            .as_ref()
            .is_some_and(|edit| edit.segment == segment);
        let reason = if refused {
            self.message()
        } else {
            self.message().filter(|_| self.refused_edit.is_none())
        };
        if reason.is_some() {
            node.set_invalid(gpui::accesskit::Invalid::True);
        }
        if let Some(description) = self.description(reason, cx) {
            node.set_description(description);
        }
        if self.props.disabled {
            node.set_disabled();
        }
        node
    }

    pub(super) fn segment_action(
        &mut self,
        segment: Segment,
        action: Action,
        data: Option<&ActionData>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.props.disabled {
            return false;
        }
        match action {
            Action::Increment | Action::Decrement => {
                self.step(segment, action == Action::Increment)
            }
            Action::SetValue => {
                let value = match data {
                    Some(ActionData::NumericValue(value))
                        if value.fract() == 0.
                            && (1. ..=f64::from(segment.max())).contains(value) =>
                    {
                        Some(*value as u32)
                    }
                    Some(ActionData::Value(text)) => text
                        .chars()
                        .try_fold(0u32, |value, ch| {
                            value.checked_mul(10)?.checked_add(self.digit(ch)?)
                        })
                        .filter(|value| (1..=segment.max()).contains(value)),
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
                    return true;
                };
                self.edit().set(segment, value as i32);
            }
            _ => return false,
        }
        let value = self.draft.as_ref().expect("editing creates a draft").date();
        self.submit_edit(segment, value, "segment-accessibility", window, cx);
        true
    }

    pub(super) fn render_segments(
        &self,
        state: &Entity<State>,
        window: &Window,
        cx: &App,
    ) -> impl IntoElement {
        let first = self.segments().next();
        h_flex()
            .id("date-segments")
            .track_focus(&self.field_focus)
            .tab_stop(false)
            .key_context("YardDateSegments")
            .children(self.parts.iter().enumerate().map(|(index, part)| {
                match part {
                    DateFieldPart::Literal(literal) => {
                        named(gpui::div(), self.selector(&format!("literal/{index}")))
                            .child(Label::new(literal.clone()))
                            .into_any_element()
                    }
                    DateFieldPart::Field(field) => {
                        let segment = Segment(*field);
                        self.render_segment(state, segment, Some(segment) == first, window, cx)
                            .into_any_element()
                    }
                }
            }))
    }

    fn render_segment(
        &self,
        state: &Entity<State>,
        segment: Segment,
        first: bool,
        window: &Window,
        cx: &App,
    ) -> impl IntoElement {
        let focus = &self.segment_focus[segment.index()];
        let colors = cx.theme().colors();
        let node = self.segment_node(segment, cx);
        let disabled = self.props.disabled;
        let weak = state.downgrade();
        let mut semantic =
            Semantic::new(&self.rendered, segment_id(segment.index()), PICKER, node).focus(focus);
        if !disabled {
            for action in [Action::Increment, Action::Decrement, Action::SetValue] {
                let weak = weak.clone();
                semantic = semantic.on_action(action, move |data, window, cx| {
                    let _ = weak.update(cx, |state, cx| {
                        state.segment_action(segment, action, data, window, cx)
                    });
                });
            }
        }
        let control = semantic
            .render(named(
                h_flex(),
                self.selector(&format!("segment/{}", segment.key())),
            ))
            .track_focus(&focus.clone().tab_stop(first && !disabled))
            .justify_center()
            .min_w(if segment.width() == 4 {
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
                    .on_mouse_down(MouseButton::Left, {
                        let focus = focus.clone();
                        let weak = weak.clone();
                        move |_, window, cx| {
                            focus.focus(window, cx);
                            let _ = weak.update(cx, |state, _| {
                                if let Some(draft) = &mut state.draft {
                                    draft.typing = None;
                                }
                            });
                        }
                    })
                    .on_action({
                        let weak = weak.clone();
                        move |key: &PickerKey, window, cx| {
                            let _ = weak.update(cx, |state, cx| {
                                state.segment_key(segment, key.0, window, cx)
                            });
                        }
                    })
                    .on_key_down({
                        let weak = weak.clone();
                        move |event, window, cx| {
                            if event.keystroke.modifiers.control
                                || event.keystroke.modifiers.alt
                                || event.keystroke.modifiers.platform
                            {
                                return;
                            }
                            let mut chars = event
                                .keystroke
                                .key_char
                                .as_deref()
                                .unwrap_or(&event.keystroke.key)
                                .chars();
                            if let (Some(ch), None) = (chars.next(), chars.next()) {
                                let handled = weak
                                    .update(cx, |state, _| {
                                        if let Some(digit) = state.digit(ch) {
                                            tracing::trace!("edited date segment");
                                            state.edit().push(segment, digit as i32);
                                            window.refresh();
                                            true
                                        } else {
                                            false
                                        }
                                    })
                                    .unwrap_or(false);
                                if handled {
                                    cx.stop_propagation();
                                }
                            }
                        }
                    })
            });
        crate::button::with_focus_ring(control, focus, window, cx)
    }
}
