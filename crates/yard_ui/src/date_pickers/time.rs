#[cfg(any(test, feature = "test-support"))]
use super::accessibility::PickerRegistry;
use super::{
    PickerKey, Refusal,
    accessibility::{PICKER, Rendered, Semantic, segment_id},
    compact_label,
    feedback::{self, Kind},
    named,
    segments::{Draft, EditState, OnChange, Segment, Segmented},
};
use crate::{Label, Space, TextColor, TextField, h_flex, v_flex};
use chrono::{Datelike, NaiveDate, NaiveTime, Timelike};
#[cfg(any(test, feature = "test-support"))]
use gpui::accesskit::{ActionData, TreeUpdate};
use gpui::{
    App, Context, ElementId, Entity, FocusHandle, InteractiveElement, IntoElement, MouseButton,
    ParentElement, RenderOnce, SharedString, StatefulInteractiveElement, Styled, Subscription,
    Window,
    accesskit::{Action, Node, NodeId, Orientation, Role, Toggled},
    div,
    prelude::FluentBuilder,
};
use std::{cell::RefCell, rc::Rc, sync::Arc};
use theme::ActiveTheme;
use yard_i18n::{HourCycle, TimeField, TimeFieldPart, WeekInfo};

const MINUTE: Segment = Segment::new(1, "minute", 0, 59, 2);
const PERIOD: Segment = Segment::new(2, "period", 0, 1, 0);

fn has_day_period(cycle: HourCycle) -> bool {
    matches!(cycle, HourCycle::H11 | HourCycle::H12)
}

/// Inclusive civil time bounds and an optional date for weekend exclusion.
#[derive(Clone, Debug, Default)]
pub struct TimeConstraints {
    min: Option<NaiveTime>,
    max: Option<NaiveTime>,
    no_weekends: bool,
    date: Option<NaiveDate>,
}

impl TimeConstraints {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn min(mut self, time: NaiveTime) -> Self {
        self.min = Some(time);
        self
    }

    pub fn max(mut self, time: NaiveTime) -> Self {
        self.max = Some(time);
        self
    }

    pub fn no_weekends(mut self, excluded: bool) -> Self {
        self.no_weekends = excluded;
        self
    }

    pub fn on_date(mut self, date: NaiveDate) -> Self {
        self.date = Some(date);
        self
    }

    fn problem(&self, week: Option<WeekInfo>) -> Option<Refusal> {
        if self.min.zip(self.max).is_some_and(|(min, max)| min > max) {
            return Some(Refusal::Reversed);
        }
        if let Some(date) = self.date.filter(|_| self.no_weekends) {
            match week {
                None => return Some(Refusal::MissingWeek),
                Some(week) if week.is_weekend(date.weekday()) => return Some(Refusal::Weekend),
                Some(_) => {}
            }
        }

        let first_minute = self.min.map_or(0, |min| {
            let minute = min.hour() * 60 + min.minute();
            minute + u32::from(min.second() != 0 || min.nanosecond() != 0)
        });
        let last_minute = self.max.map_or(1439, |max| max.hour() * 60 + max.minute());
        (first_minute > last_minute).then_some(Refusal::Empty)
    }

    fn check(&self, time: NaiveTime, week: Option<WeekInfo>) -> Result<(), Refusal> {
        if let Some(problem) = self.problem(week) {
            return Err(problem);
        }
        if self.min.is_some_and(|min| time < min) || self.max.is_some_and(|max| time > max) {
            return Err(Refusal::Bounds);
        }
        Ok(())
    }
}

/// A controlled, localized segmented time field. Edits propose a minute-precision civil time.
#[derive(IntoElement)]
pub struct TimePicker {
    id: ElementId,
    props: Props,
}

#[derive(Clone)]
struct Props {
    label: SharedString,
    value: Option<NaiveTime>,
    constraints: TimeConstraints,
    disabled: bool,
    help: Option<SharedString>,
    on_change: Option<OnChange<NaiveTime>>,
}

impl TimePicker {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        value: Option<NaiveTime>,
        constraints: TimeConstraints,
    ) -> Self {
        Self {
            id: id.into(),
            props: Props {
                label: label.into(),
                value,
                constraints,
                disabled: false,
                help: None,
                on_change: None,
            },
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.props.disabled = disabled;
        self
    }

    pub fn help(mut self, help: impl Into<SharedString>) -> Self {
        self.props.help = Some(help.into());
        self
    }

    pub fn on_change(
        mut self,
        on_change: impl Fn(Option<NaiveTime>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.props.on_change = Some(Rc::new(on_change));
        self
    }

    /// Returns the accessibility elements mounted by the last frame.
    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn debug_a11y_snapshot(
        id: impl Into<ElementId>,
        window: &Window,
        cx: &App,
    ) -> Option<TreeUpdate> {
        let state = PickerRegistry::<State>::get(id.into(), window, cx)?;
        Some(state.read(cx).rendered.borrow().snapshot(window))
    }

    /// Uses the callback registered on the element for accessibility.
    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn dispatch_a11y_action(
        id: impl Into<ElementId>,
        node: NodeId,
        action: Action,
        data: Option<ActionData>,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let Some(state) = PickerRegistry::<State>::get(id.into(), window, cx) else {
            return false;
        };
        let rendered = state.read(cx).rendered.clone();
        Rendered::dispatch(&rendered, node, action, data, window, cx)
    }
}

struct State {
    id: ElementId,
    props: Props,
    locale: SharedString,
    cycle: HourCycle,
    parts: Vec<TimeFieldPart>,
    periods: [SharedString; 2],
    digits: [char; 10],
    week: Option<WeekInfo>,
    edit: EditState<NaiveTime>,
    field_focus: FocusHandle,
    clear_group: FocusHandle,
    segment_focus: [FocusHandle; 3],
    rendered: Rc<RefCell<Rendered>>,
    #[cfg(any(test, feature = "test-support"))]
    _registry: Subscription,
    _blur: Subscription,
}

impl State {
    fn new(id: ElementId, props: Props, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field_focus = cx.focus_handle();
        #[cfg(any(test, feature = "test-support"))]
        let registry = PickerRegistry::register(id.clone(), window, cx);
        let weak = cx.weak_entity();
        let blur = window.on_focus_out(&field_focus, cx, move |_, window, cx| {
            let _ = weak.update(cx, |state, _| state.edit.cancel(window));
        });
        Self {
            id,
            props,
            field_focus,
            locale: "".into(),
            cycle: HourCycle::H23,
            parts: Vec::new(),
            periods: ["AM".into(), "PM".into()],
            digits: ['0'; 10],
            week: None,
            edit: EditState::default(),
            clear_group: cx.focus_handle(),
            segment_focus: std::array::from_fn(|_| cx.focus_handle()),
            rendered: Rc::default(),
            #[cfg(any(test, feature = "test-support"))]
            _registry: registry,
            _blur: blur,
        }
    }

    fn segment(&self, field: TimeField) -> Segment {
        match field {
            TimeField::Hour => {
                let (min, max) = match self.cycle {
                    HourCycle::H11 => (0, 11),
                    HourCycle::H12 => (1, 12),
                    HourCycle::H23 => (0, 23),
                    HourCycle::H24 => (1, 24),
                };
                Segment::new(0, "hour", min, max, 2)
            }
            TimeField::Minute => MINUTE,
            TimeField::DayPeriod => PERIOD,
        }
    }

    fn render_segments(&self, state: &Entity<Self>, window: &Window, cx: &App) -> impl IntoElement {
        let first = self.ordered_segments().next();
        h_flex()
            .id("time-segments")
            .track_focus(&self.field_focus)
            .tab_stop(false)
            .key_context("YardTimeSegments")
            .flex_wrap()
            .children(self.parts.iter().enumerate().map(|(index, part)| {
                match part {
                    TimeFieldPart::Literal(literal) => {
                        named(div(), self.selector(&format!("literal/{index}")))
                            .child(Label::new(literal.clone()))
                            .into_any_element()
                    }
                    TimeFieldPart::Field(TimeField::DayPeriod) => self
                        .render_period(state, Some(PERIOD) == first, window, cx)
                        .into_any_element(),
                    TimeFieldPart::Field(field) => {
                        let segment = self.segment(*field);
                        self.render_segment(state, segment, Some(segment) == first, window, cx)
                            .into_any_element()
                    }
                }
            }))
    }

    fn render_period(
        &self,
        state: &Entity<Self>,
        first: bool,
        window: &Window,
        cx: &App,
    ) -> impl IntoElement {
        let mut node = Node::new(Role::RadioGroup);
        node.set_label(Self::KIND.translate(cx, "period").to_string());
        node.set_size_of_set(2);
        node.set_orientation(Orientation::Horizontal);
        self.segment_feedback(&mut node, PERIOD, cx);

        let focus = self.segment_focus(PERIOD);
        let weak = state.downgrade();
        let control = Semantic::new(&self.rendered, segment_id(PERIOD.index()), PICKER, node)
            .focus(focus)
            .render(named(h_flex(), self.selector("segment/period")))
            .gap(Space::S2.rems(cx))
            .track_focus(&focus.clone().tab_stop(first && !self.disabled()))
            .rounded_sm()
            .children(
                self.periods.iter().enumerate().map(|(index, label)| {
                    self.render_period_choice(state, index, label.clone(), cx)
                }),
            )
            .when(!self.disabled(), |control| {
                control
                    .on_mouse_down(MouseButton::Left, {
                        let focus = focus.clone();
                        move |_, window, cx| focus.focus(window, cx)
                    })
                    .on_action(move |key: &PickerKey, window, cx| {
                        let _ = weak
                            .update(cx, |state, cx| state.segment_key(PERIOD, key.0, window, cx));
                    })
            });
        crate::button::with_focus_ring(control, focus, window, cx)
    }

    fn render_period_choice(
        &self,
        state: &Entity<Self>,
        index: usize,
        label: SharedString,
        cx: &App,
    ) -> impl IntoElement {
        let selected = self.value_in(PERIOD) == Some(index as i32);
        let disabled = self.disabled();
        let parent = segment_id(PERIOD.index());
        let mut node = Node::new(Role::RadioButton);
        node.set_label(label.to_string());
        node.set_position_in_set(index);
        node.set_size_of_set(2);
        node.set_selected(selected);
        node.set_toggled(if selected {
            Toggled::True
        } else {
            Toggled::False
        });
        if disabled {
            node.set_disabled();
        }

        let colors = cx.theme().colors();
        let weak = state.downgrade();
        let choose = move |via, window: &mut Window, cx: &mut App| {
            let _ = weak.update(cx, |state, cx| {
                if !state.disabled() {
                    state.segment_focus(PERIOD).focus(window, cx);
                    state.edit().set(PERIOD, index as i32);
                    state.commit_draft(PERIOD, via, window, cx);
                }
            });
        };
        let mut semantic = Semantic::new(&self.rendered, NodeId(23 + index as u64), parent, node);
        if !disabled {
            let choose = choose.clone();
            semantic = semantic.on_action(Action::Click, move |_, window, cx| {
                choose("period-accessibility", window, cx)
            });
        }
        let suffix = if index == 0 { "am" } else { "pm" };
        semantic
            .render(named(
                h_flex(),
                self.selector(&format!("segment/period/{suffix}")),
            ))
            .rounded_sm()
            .border_1()
            .border_color(if selected {
                colors.border_selected
            } else {
                gpui::transparent_black()
            })
            .px(Space::S4.rems(cx))
            .child(Label::new(label).color(if disabled {
                TextColor::Disabled
            } else if selected {
                TextColor::Accent
            } else {
                TextColor::Default
            }))
            .when(selected, |control| control.bg(colors.element_selected))
            .when(!disabled, |control| {
                control
                    .hover(|style| style.bg(colors.ghost_element_hover))
                    .active(|style| style.bg(colors.ghost_element_active))
                    .on_click(move |_, window, cx| choose("period", window, cx))
            })
    }
}

impl Segmented for State {
    type Value = NaiveTime;
    const KIND: Kind = Kind::Time;

    fn editor(&self) -> &EditState<NaiveTime> {
        &self.edit
    }
    fn editor_mut(&mut self) -> &mut EditState<NaiveTime> {
        &mut self.edit
    }

    fn step_increment(&self, segment: Segment, key: &str) -> bool {
        if segment == PERIOD {
            key == "down"
        } else {
            key == "up"
        }
    }

    fn owned_parts(&self) -> [Option<i32>; 3] {
        self.props.value.map_or([None; 3], |time| {
            let (pm, hour_12) = time.hour12();
            let hour = match self.cycle {
                HourCycle::H11 => time.hour() % 12,
                HourCycle::H12 => hour_12,
                HourCycle::H23 => time.hour(),
                HourCycle::H24 => (time.hour() + 23) % 24 + 1,
            };
            [
                Some(hour as i32),
                Some(time.minute() as i32),
                Some(i32::from(pm)),
            ]
        })
    }

    fn display_width(&self, segment: Segment) -> usize {
        if self.cycle == HourCycle::H11 && segment == self.segment(TimeField::Hour) {
            1
        } else {
            2
        }
    }

    fn assemble(&self, draft: &Draft) -> Result<NaiveTime, Refusal> {
        let [Some(hour), Some(minute), period] = draft.values else {
            return Err(Refusal::Impossible);
        };
        if !self.segment(TimeField::Hour).contains(hour) {
            return Err(Refusal::Impossible);
        }
        let hour = match self.cycle {
            HourCycle::H11 | HourCycle::H12 => hour % 12 + period.ok_or(Refusal::Impossible)? * 12,
            HourCycle::H23 => hour,
            HourCycle::H24 => hour % 24,
        };
        NaiveTime::from_hms_opt(hour as u32, minute as u32, 0).ok_or(Refusal::Impossible)
    }

    fn check(&self, candidate: NaiveTime) -> Result<(), Refusal> {
        self.props.constraints.check(candidate, self.week)
    }

    fn problem(&self) -> Option<Refusal> {
        self.props
            .constraints
            .problem(self.week)
            .or_else(|| self.props.value.and_then(|value| self.check(value).err()))
    }

    fn disabled(&self) -> bool {
        self.props.disabled
    }
    fn help(&self) -> Option<&SharedString> {
        self.props.help.as_ref()
    }
    fn digits(&self) -> [char; 10] {
        self.digits
    }

    fn ordered_segments(&self) -> impl Iterator<Item = Segment> + '_ {
        self.parts.iter().filter_map(|part| match part {
            TimeFieldPart::Field(field) => Some(self.segment(*field)),
            TimeFieldPart::Literal(_) => None,
        })
    }

    fn segment_focus(&self, segment: Segment) -> &FocusHandle {
        &self.segment_focus[segment.index()]
    }
    fn rendered(&self) -> &Rc<RefCell<Rendered>> {
        &self.rendered
    }
    fn selector(&self, suffix: &str) -> String {
        format!("{}/{suffix}", self.id)
    }

    fn owned_value(&self) -> Option<NaiveTime> {
        self.props.value
    }
    fn on_change(&self) -> Option<OnChange<NaiveTime>> {
        self.props.on_change.clone()
    }
}

impl RenderOnce for TimePicker {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id;
        let props = self.props;
        let state = window.use_keyed_state(
            ElementId::NamedChild(Arc::new(id.clone()), "time-picker-state".into()),
            cx,
            |window, cx| State::new(id, props.clone(), window, cx),
        );
        let locale = yard_i18n::locale(cx);
        let cycle = yard_i18n::hour_cycle(cx);
        let week = yard_i18n::week_info(cx);
        let parts = yard_i18n::time_field_parts(cx);
        let digits = yard_i18n::locale_digits(cx);
        let periods = has_day_period(cycle).then(|| yard_i18n::day_period_labels(cx));
        state.update(cx, |state, cx| {
            if state.cycle != cycle
                && !has_day_period(cycle)
                && state.segment_focus(PERIOD).is_focused(window)
            {
                let hour = state.segment_focus(state.segment(TimeField::Hour)).clone();
                window.defer(cx, move |window, cx| hour.focus(window, cx));
            }
            if state.locale != locale
                || state.cycle != cycle
                || state.props.value != props.value
                || props.disabled
            {
                state.edit.cancel(window);
            }
            let had_refusal = state.edit_refusal().is_some();
            let clear_removed = state.props.value.is_some() && props.value.is_none();
            state.locale = locale;
            state.cycle = cycle;
            state.parts = parts;
            state.digits = digits;
            state.week = week;
            if let Some(periods) = periods {
                state.periods = periods;
            }
            state.props = props;
            if clear_removed
                && !state.props.disabled
                && state.clear_group.contains_focused(window, cx)
                && let Some(first) = state.ordered_segments().next()
            {
                // Transfer focus before prepaint so the disappearing button never
                // leaves a frame with no mounted focus.
                state.segment_focus(first).focus(window, cx);
            }
            if had_refusal && state.edit_refusal().is_none() {
                state.edit.cancel(window);
            }
        });

        let picker = state.read(cx);
        let problem = picker.message();
        let label = picker.props.label.clone();
        let help = picker.props.help.clone();
        let disabled = picker.disabled();
        let mut node = Node::new(Role::Group);
        node.set_label(label.to_string());
        feedback::decorate(&mut node, Kind::Time, problem, help.as_ref(), cx);
        if disabled {
            node.set_disabled();
        }
        let clear = picker
            .props
            .value
            .map(|_| feedback::clear_button(picker, &state, Some(&picker.clear_group), cx));
        let controls = h_flex()
            .gap(Space::S4.rems(cx))
            .flex_wrap()
            .items_center()
            .child(picker.render_segments(&state, window, cx))
            .children(clear);
        let field = Semantic::new(&picker.rendered, PICKER, PICKER, node)
            .render(named(div(), picker.selector("field")))
            .child(
                TextField::frame(picker.field_focus.contains_focused(window, cx), cx)
                    .child(controls),
            );
        let error = problem.map(|problem| {
            feedback::render_error(
                &picker.rendered,
                picker.selector("error"),
                Kind::Time.translate(cx, problem.key()),
                picker.edit_refusal().is_some(),
            )
        });
        v_flex()
            .items_start()
            .max_w_full()
            .gap(Space::S4.rems(cx))
            .child(compact_label(label))
            .child(field)
            .children(error)
            .when_some(help, |element, help| {
                element.child(
                    named(div(), picker.selector("help"))
                        .child(compact_label(help).color(TextColor::Muted)),
                )
            })
    }
}
