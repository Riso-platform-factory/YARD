//! A controlled Gregorian date field and a non-modal month calendar.

mod accessibility;
mod calendar;
mod constraints;
mod feedback;
mod range;
mod segments;
mod time;

pub use constraints::DateConstraints;
pub use range::{DateRange, DateRangePicker};
pub use time::{TimeConstraints, TimePicker};

#[cfg(any(test, feature = "test-support"))]
use self::accessibility::PickerRegistry;
use self::accessibility::{PICKER, Rendered, Semantic, TRIGGER};
use self::{
    calendar::Calendar,
    constraints::Refusal,
    feedback::Kind,
    segments::{Draft, EditState, OnChange, Segment, Segmented},
};
use crate::{
    Icon, IconName, Label, LabelSize, OverlayCloseReason, Popover, PopoverTrigger, Space,
    TextColor, TextField, Tooltip, h_flex, v_flex,
};
use chrono::{Datelike, NaiveDate};
use gpui::{
    App, Context, Div, ElementId, Entity, FocusHandle, InteractiveElement, IntoElement,
    ParentElement, RenderOnce, SharedString, StatefulInteractiveElement, Styled, Subscription,
    WeakEntity, Window,
    accesskit::{Action, HasPopup, Node, Role},
    div,
    prelude::FluentBuilder,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use theme::ActiveTheme;
use yard_i18n::{DateField, DateFieldPart, DateLength, WeekInfo};

/// A segmented date field. The application supplies the current value and receives proposed changes.
/// Enter or leaving the segments commits a valid draft. Escape or opening the calendar discards it.
#[derive(IntoElement)]
pub struct DatePicker {
    id: ElementId,
    props: Props,
}

#[derive(Clone)]
struct Props {
    label: SharedString,
    value: Option<NaiveDate>,
    today: Option<NaiveDate>,
    constraints: DateConstraints,
    disabled: bool,
    help: Option<SharedString>,
    on_change: Option<OnChange<NaiveDate>>,
}

impl DatePicker {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        value: Option<NaiveDate>,
        constraints: DateConstraints,
    ) -> Self {
        Self {
            id: id.into(),
            props: Props {
                label: label.into(),
                value,
                today: None,
                constraints,
                disabled: false,
                help: None,
                on_change: None,
            },
        }
    }

    pub fn today(mut self, today: NaiveDate) -> Self {
        self.props.today = Some(today);
        self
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
        on_change: impl Fn(Option<NaiveDate>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.props.on_change = Some(Rc::new(on_change));
        self
    }
}

struct State {
    id: ElementId,
    props: Props,
    locale: SharedString,
    first_allowed: Option<NaiveDate>,
    week: Option<WeekInfo>,
    digits: [char; 10],
    parts: Vec<DateFieldPart>,
    field_focus: FocusHandle,
    trigger_focus: FocusHandle,
    segment_focus: [FocusHandle; 3],
    edit: EditState<NaiveDate>,
    rendered: Rc<RefCell<Rendered>>,
    tab_exit: Rc<Cell<Option<bool>>>,
    clear_group: FocusHandle,
    calendar: Option<WeakEntity<Calendar>>,
    #[cfg(any(test, feature = "test-support"))]
    _registry: Subscription,
    _blur: Subscription,
}

impl State {
    fn new(id: ElementId, props: Props, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field_focus = cx.focus_handle();
        let trigger_focus = cx.focus_handle();
        #[cfg(any(test, feature = "test-support"))]
        let registry = PickerRegistry::register(id.clone(), window, cx);
        let blur = cx.on_focus_out(&field_focus, window, Self::commit_on_blur);
        Self {
            id,
            props,
            field_focus,
            trigger_focus,
            locale: "".into(),
            first_allowed: None,
            week: None,
            digits: ['0'; 10],
            parts: Vec::new(),
            segment_focus: std::array::from_fn(|_| cx.focus_handle()),
            edit: EditState::default(),
            rendered: Rc::default(),
            tab_exit: Rc::default(),
            clear_group: cx.focus_handle(),
            calendar: None,
            #[cfg(any(test, feature = "test-support"))]
            _registry: registry,
            _blur: blur,
        }
    }

    fn calendar(&self, cx: &App) -> Option<Entity<Calendar>> {
        self.calendar
            .as_ref()?
            .upgrade()
            .filter(|calendar| !calendar.read(cx).closed)
    }

    fn cancel_edit(&mut self, window: &mut Window, _: &mut Context<Self>) {
        self.edit.cancel(window);
    }

    fn finish_tab_exit(
        forward: bool,
        trigger: FocusHandle,
        first: FocusHandle,
        clear: FocusHandle,
        window: &mut Window,
        cx: &mut App,
    ) {
        let origin = if forward { trigger } else { first };
        if !origin.is_focused(window) {
            return;
        }
        if forward {
            window.focus_next(cx);
            if clear.contains_focused(window, cx) {
                window.focus_next(cx);
            }
        } else {
            window.focus_prev(cx);
        }
    }

    fn field_target(&self) -> FocusHandle {
        self.ordered_segments()
            .next()
            .map_or(&self.trigger_focus, |segment| {
                &self.segment_focus[segment.index()]
            })
            .clone()
    }
}

impl Segmented for State {
    type Value = NaiveDate;
    const KIND: Kind = Kind::Date;

    fn editor(&self) -> &EditState<NaiveDate> {
        &self.edit
    }
    fn editor_mut(&mut self) -> &mut EditState<NaiveDate> {
        &mut self.edit
    }

    fn owned_parts(&self) -> [Option<i32>; 3] {
        self.props.value.map_or([None; 3], |date| {
            [
                Some(date.year()),
                Some(date.month() as i32),
                Some(date.day() as i32),
            ]
        })
    }

    fn assemble(&self, draft: &Draft) -> Result<NaiveDate, Refusal> {
        let [Some(year), Some(month), Some(day)] = draft.values else {
            return Err(Refusal::Impossible);
        };
        NaiveDate::from_ymd_opt(year, month as u32, day as u32).ok_or(Refusal::Impossible)
    }

    fn check(&self, candidate: NaiveDate) -> Result<(), Refusal> {
        self.props.constraints.check(candidate, self.week)
    }

    fn problem(&self) -> Option<Refusal> {
        self.props
            .constraints
            .problem(self.week)
            .or_else(|| self.props.value.and_then(|value| self.check(value).err()))
            .or_else(|| self.first_allowed.is_none().then_some(Refusal::Empty))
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
            DateFieldPart::Field(field) => Some(date_segment(*field)),
            DateFieldPart::Literal(_) => None,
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

    fn owned_value(&self) -> Option<NaiveDate> {
        self.props.value
    }
    fn on_change(&self) -> Option<OnChange<NaiveDate>> {
        self.props.on_change.clone()
    }
}

fn date_segment(field: DateField) -> Segment {
    match field {
        DateField::Year => Segment::new(0, "year", 1, 9999, 4),
        DateField::Month => Segment::new(1, "month", 1, 12, 2),
        DateField::Day => Segment::new(2, "day", 1, 31, 2),
    }
}

pub fn init(cx: &mut App) {
    crate::theming::init(cx);
    let mut bindings = Vec::new();
    for (context, keys) in [
        (
            "YardDateSegments",
            &["left", "right", "up", "down", "enter", "escape"][..],
        ),
        (
            "YardTimeSegments",
            &["left", "right", "up", "down", "enter", "escape"][..],
        ),
        ("YardDateTrigger", &["enter", "space", "down"][..]),
        (
            "YardDateCalendar",
            &[
                "left",
                "right",
                "up",
                "down",
                "home",
                "end",
                "pageup",
                "pagedown",
                "shift-pageup",
                "shift-pagedown",
                "enter",
                "space",
                "escape",
                "tab",
                "shift-tab",
            ][..],
        ),
    ] {
        bindings.extend(keys.iter().map(|&key| {
            yard_keymap::BindingSpec::new(
                key,
                Box::new(PickerKey(key)),
                Some(context),
                yard_keymap::BindingSource::Ui,
            )
        }));
    }
    yard_keymap::register_bindings(cx, bindings);
}

#[derive(Clone, PartialEq, Default, gpui::Action)]
#[action(namespace = yard_date_picker, no_json, no_register)]
struct PickerKey(&'static str);

fn tr(cx: &App, key: &str) -> SharedString {
    yard_i18n::t(cx, &format!("yard_ui.date_picker_{key}"))
}

fn named(element: Div, selector: String) -> gpui::Stateful<Div> {
    element
        .id(selector.clone())
        .debug_selector(move || selector)
}

fn compact_label(text: SharedString) -> Label {
    Label::new(text).size(LabelSize::Small)
}

impl RenderOnce for DatePicker {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id;
        let props = self.props;
        let state = window.use_keyed_state(
            ElementId::NamedChild(std::sync::Arc::new(id.clone()), "date-picker-state".into()),
            cx,
            |window, cx| State::new(id.clone(), props.clone(), window, cx),
        );
        let locale = yard_i18n::locale(cx);
        let week = yard_i18n::week_info(cx);
        let parts = yard_i18n::date_field_parts(cx);
        let digits = yard_i18n::locale_digits(cx);
        let first_allowed = props.constraints.first_allowed(week);
        state.update(cx, |state, cx| {
            let locale_changed = state.locale != locale;
            if locale_changed || state.props.value != props.value || props.disabled {
                state.cancel_edit(window, cx);
            }
            if let Some(calendar) = state.calendar(cx)
                && (locale_changed || props.disabled)
            {
                let reason = if props.disabled {
                    OverlayCloseReason::Disabled
                } else {
                    OverlayCloseReason::LocaleChanged
                };
                window.defer(cx, move |window, cx| {
                    calendar.update(cx, |calendar, cx| {
                        calendar.dismiss(reason, false, window, cx)
                    });
                });
            }
            state.locale = locale;
            state.parts = parts;
            state.digits = digits;
            state.first_allowed = first_allowed;
            state.week = week;
            state.props = props;
            if state.edit_refusal().is_none() {
                state.edit.clear_refusal();
            }
        });

        let picker = state.read(cx);
        let field_focused = picker.field_focus.contains_focused(window, cx);
        let problem = picker.message();
        let trigger = Trigger::Date(state.clone());
        let popover = Popover::new(("date-calendar", state.entity_id()), trigger, {
            let state = state.downgrade();
            move |window, cx| Calendar::open(calendar::Owner::Date(state.clone()), window, cx)
        })
        .with_scroll_body(Calendar::minimum_height(window, cx));
        let clear = picker
            .props
            .value
            .map(|_| feedback::clear_button(picker, &state, Some(&picker.clear_group), cx));
        let label = picker.props.label.clone();
        let help = picker.props.help.clone();
        let field = h_flex()
            .gap(Space::S4.rems(cx))
            .flex_wrap()
            .items_center()
            .child(picker.render_segments(&state, window, cx))
            .child(popover)
            .children(clear);
        let frame = TextField::frame(field_focused || picker.trigger_focus.is_focused(window), cx)
            .child(field);
        let mut node = Node::new(Role::Group);
        node.set_label(label.to_string());
        feedback::decorate(&mut node, State::KIND, problem, help.as_ref(), cx);
        // The prepaint callback runs once the calendar is absent from the next
        // frame. Defer traversal until that frame's tab order is installed.
        let tab_exit = picker.tab_exit.clone();
        let trigger = picker.trigger_focus.clone();
        let first = picker.field_target();
        let clear = picker.clear_group.clone();
        let field = Semantic::new(&picker.rendered, PICKER, PICKER, node)
            .render(named(
                div().on_children_prepainted(move |_, window, cx| {
                    if let Some(forward) = tab_exit.take() {
                        let (trigger, first, clear) =
                            (trigger.clone(), first.clone(), clear.clone());
                        window.defer(cx, move |window, cx| {
                            State::finish_tab_exit(forward, trigger, first, clear, window, cx);
                        });
                    }
                }),
                picker.selector("field"),
            ))
            .child(frame);
        let error = problem.map(|problem| {
            feedback::render_error(
                &picker.rendered,
                picker.selector("error"),
                problem.message(cx),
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

enum Trigger {
    Date(Entity<State>),
    Range(Entity<range::State>),
}

impl IntoElement for Trigger {
    type Element = Div;

    fn into_element(self) -> Div {
        div()
    }
}

impl PopoverTrigger for Trigger {
    fn popover_label(&self) -> SharedString {
        "Calendar".into()
    }

    fn popover_focus(&self, _: &mut Window, cx: &mut App) -> FocusHandle {
        match self {
            Self::Date(state) => state.read(cx).trigger_focus.clone(),
            Self::Range(state) => state.read(cx).trigger_focus.clone(),
        }
    }

    fn render_popover_trigger(
        self,
        expanded: bool,
        open: impl Fn(&mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        let (focus, rendered, selector, node) = match &self {
            Self::Date(state) => {
                let picker = state.read(cx);
                (
                    &picker.trigger_focus,
                    &picker.rendered,
                    picker.selector("trigger"),
                    picker.trigger_node(expanded, cx),
                )
            }
            Self::Range(state) => {
                let picker = state.read(cx);
                (
                    &picker.trigger_focus,
                    &picker.rendered,
                    picker.selector("trigger"),
                    picker.trigger_node(expanded, cx),
                )
            }
        };
        let disabled = node.is_disabled();
        let tooltip = tr(cx, "calendar");
        let colors = cx.theme().colors();
        let open = Rc::new(open);
        let mut semantic = Semantic::new(rendered, TRIGGER, PICKER, node).focus(focus);
        if !disabled {
            let open = open.clone();
            semantic = semantic.on_action(Action::Click, move |_, window, cx| open(window, cx));
        }
        let button = semantic
            .render(named(h_flex(), selector))
            .track_focus(&focus.clone().tab_stop(!disabled))
            .key_context("YardDateTrigger")
            .rounded_sm()
            .px(Space::S4.rems(cx))
            .py(Space::S4.rems(cx))
            .tooltip(Tooltip::text_with_private_selector(
                tooltip,
                Some("date-picker-trigger-tooltip"),
            ))
            .child(Icon::new(IconName::Calendar).color(if disabled {
                TextColor::Disabled
            } else {
                TextColor::Default
            }))
            .when(!disabled, |button| {
                button
                    // Keep focus in the segments until opening the calendar discards the draft.
                    .when(matches!(self, Self::Date(_)), |button| {
                        button.on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                            window.prevent_default()
                        })
                    })
                    .hover(|style| style.bg(colors.ghost_element_hover))
                    .active(|style| style.bg(colors.ghost_element_active))
                    .on_click({
                        let open = open.clone();
                        move |_, window, cx| open(window, cx)
                    })
                    .on_action(move |_: &PickerKey, window, cx| open(window, cx))
            });
        crate::button::with_focus_ring(button, focus, window, cx)
    }
}

impl State {
    fn trigger_node(&self, expanded: bool, cx: &App) -> Node {
        let mut node = Node::new(Role::Button);
        node.set_label(self.props.label.to_string());
        node.set_has_popup(HasPopup::Dialog);
        node.set_expanded(expanded);
        if let Some(value) = self.props.value {
            node.set_value(yard_i18n::format_date(cx, value, DateLength::Short).to_string());
        }
        if self.props.disabled {
            node.set_disabled();
        }
        node
    }

    fn render_segments(
        &self,
        state: &Entity<State>,
        window: &Window,
        cx: &App,
    ) -> impl IntoElement {
        let first = self.ordered_segments().next();
        h_flex()
            .id("date-segments")
            .track_focus(&self.field_focus)
            .tab_stop(false)
            .key_context("YardDateSegments")
            .children(self.parts.iter().enumerate().map(|(index, part)| {
                match part {
                    DateFieldPart::Literal(literal) => {
                        named(div(), self.selector(&format!("literal/{index}")))
                            .child(Label::new(literal.clone()))
                            .into_any_element()
                    }
                    DateFieldPart::Field(field) => {
                        let segment = date_segment(*field);
                        self.render_segment(state, segment, Some(segment) == first, window, cx)
                            .into_any_element()
                    }
                }
            }))
    }
}
