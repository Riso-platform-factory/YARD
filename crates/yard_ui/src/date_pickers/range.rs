#[cfg(any(test, feature = "test-support"))]
use super::accessibility::PickerRegistry;
use super::{
    DateConstraints, Refusal, State as DateState, Trigger,
    accessibility::{PICKER, Rendered, Semantic},
    calendar::{Calendar, Owner},
    compact_label, feedback,
    feedback::Kind,
    named,
    segments::OnChange,
    tr,
};
use crate::{Label, OverlayCloseReason, Popover, Space, TextColor, TextField, h_flex, v_flex};
use chrono::NaiveDate;
use gpui::{
    App, Context, ElementId, Entity, FocusHandle, IntoElement, ParentElement, RenderOnce,
    SharedString, Styled, WeakEntity, Window,
    accesskit::{HasPopup, Node, Role},
    div,
    prelude::FluentBuilder,
};
#[cfg(any(test, feature = "test-support"))]
use gpui::{
    Subscription,
    accesskit::{Action, ActionData, NodeId, TreeUpdate},
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};
use yard_i18n::{DateLength, WeekInfo, format_date, t_with};

/// An inclusive pair of civil dates. A picker reports reversed dates as invalid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DateRange {
    start: NaiveDate,
    end: NaiveDate,
}

impl DateRange {
    pub fn new(start: NaiveDate, end: NaiveDate) -> Self {
        Self { start, end }
    }

    pub fn start(&self) -> NaiveDate {
        self.start
    }

    pub fn end(&self) -> NaiveDate {
        self.end
    }

    fn format(self, cx: &App) -> SharedString {
        let start = format_date(cx, self.start, DateLength::Short);
        let end = format_date(cx, self.end, DateLength::Short);
        t_with(
            cx,
            "yard_ui.date_picker_range_value",
            &[("start", &start), ("end", &end)],
        )
    }
}

/// A controlled date range field. Apply proposes a range and Clear proposes no value.
#[derive(IntoElement)]
pub struct DateRangePicker {
    id: ElementId,
    props: Props,
}

#[derive(Clone)]
pub(super) struct Props {
    label: SharedString,
    pub(super) value: Option<DateRange>,
    pub(super) today: Option<NaiveDate>,
    pub(super) constraints: DateConstraints,
    pub(super) disabled: bool,
    help: Option<SharedString>,
    pub(super) on_change: Option<OnChange<DateRange>>,
}

impl DateRangePicker {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        value: Option<DateRange>,
        constraints: DateConstraints,
    ) -> Self {
        Self {
            id: id.into(),
            props: Props {
                label: label.into(),
                value,
                constraints,
                today: None,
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
        on_change: impl Fn(Option<DateRange>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.props.on_change = Some(Rc::new(on_change));
        self
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn debug_a11y_snapshot(
        id: impl Into<ElementId>,
        window: &Window,
        cx: &App,
    ) -> Option<TreeUpdate> {
        let picker = PickerRegistry::<State>::get(id.into(), window, cx)?;
        Some(picker.read(cx).rendered.borrow().snapshot(window))
    }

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
        let Some(picker) = PickerRegistry::<State>::get(id.into(), window, cx) else {
            return false;
        };
        let rendered = picker.read(cx).rendered.clone();
        Rendered::dispatch(&rendered, node, action, data, window, cx)
    }
}

pub(super) struct State {
    pub(super) id: ElementId,
    pub(super) props: Props,
    pub(super) week: Option<WeekInfo>,
    pub(super) digits: [char; 10],
    pub(super) first_allowed: Option<NaiveDate>,
    pub(super) trigger_focus: FocusHandle,
    pub(super) rendered: Rc<RefCell<Rendered>>,
    pub(super) tab_exit: Rc<Cell<Option<bool>>>,
    pub(super) calendar: Option<WeakEntity<Calendar>>,
    locale: SharedString,
    clear_group: FocusHandle,
    #[cfg(any(test, feature = "test-support"))]
    _registry: Subscription,
}

impl State {
    fn new(id: ElementId, props: Props, _window: &Window, cx: &mut Context<Self>) -> Self {
        #[cfg(any(test, feature = "test-support"))]
        let registry = PickerRegistry::register(id.clone(), _window, cx);
        Self {
            id,
            props,
            week: None,
            digits: ['0'; 10],
            first_allowed: None,
            trigger_focus: cx.focus_handle(),
            rendered: Rc::default(),
            tab_exit: Rc::default(),
            calendar: None,
            locale: "".into(),
            clear_group: cx.focus_handle(),
            #[cfg(any(test, feature = "test-support"))]
            _registry: registry,
        }
    }

    pub(super) fn selector(&self, suffix: &str) -> String {
        format!("{}/{suffix}", self.id)
    }

    fn calendar(&self, cx: &App) -> Option<Entity<Calendar>> {
        self.calendar
            .as_ref()?
            .upgrade()
            .filter(|calendar| !calendar.read(cx).closed)
    }

    fn problem(&self) -> Option<Refusal> {
        let constraints = &self.props.constraints;
        constraints
            .problem(self.week)
            .or_else(|| {
                self.props
                    .value
                    .and_then(|value| constraints.range_refusal(value, self.week))
            })
            .or_else(|| self.first_allowed.is_none().then_some(Refusal::Empty))
    }

    pub(super) fn display_value(&self, cx: &App) -> SharedString {
        self.props
            .value
            .map_or_else(|| tr(cx, "range_placeholder"), |value| value.format(cx))
    }

    pub(super) fn trigger_node(&self, expanded: bool, cx: &App) -> Node {
        let mut node = Node::new(Role::Button);
        node.set_label(self.props.label.to_string());
        node.set_has_popup(HasPopup::Dialog);
        node.set_expanded(expanded);
        if let Some(value) = self.props.value {
            node.set_value(value.format(cx).to_string());
        }
        if self.props.disabled {
            node.set_disabled();
        }
        node
    }
}

impl RenderOnce for DateRangePicker {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { id, props } = self;
        let state = window.use_keyed_state(
            ElementId::NamedChild(Arc::new(id.clone()), "date-range-picker-state".into()),
            cx,
            |window, cx| State::new(id, props.clone(), window, cx),
        );
        let locale = yard_i18n::locale(cx);
        let week = yard_i18n::week_info(cx);
        let digits = yard_i18n::locale_digits(cx);
        let first_allowed = props.constraints.first_allowed(week);
        state.update(cx, |state, cx| {
            if let Some(calendar) = state.calendar(cx)
                && (state.locale != locale || props.disabled)
            {
                let reason = if props.disabled {
                    OverlayCloseReason::Disabled
                } else {
                    OverlayCloseReason::LocaleChanged
                };
                window.defer(cx, move |window, cx| {
                    calendar.update(cx, |calendar, cx| {
                        calendar.dismiss(reason, false, window, cx);
                    });
                });
            }
            state.locale = locale;
            state.week = week;
            state.digits = digits;
            state.first_allowed = first_allowed;
            state.props = props;
        });

        let picker = state.read(cx);
        let trigger = Trigger::Range(state.clone());
        let focus = picker.trigger_focus.clone();
        let popover = Popover::new(("range-calendar", state.entity_id()), trigger, {
            let state = state.downgrade();
            move |window, cx| Calendar::open(Owner::Range(state.clone()), window, cx)
        })
        .with_scroll_body(Calendar::minimum_height(window, cx) + Space::S48.px(window, cx));
        let clear = picker.props.value.map(|_| {
            let weak = state.downgrade();
            feedback::render_clear(
                &picker.rendered,
                picker.selector("clear"),
                Kind::Range,
                picker.props.disabled,
                Some(&picker.clear_group),
                move |window, cx| {
                    let Some(state) = weak.upgrade() else { return };
                    let props = &state.read(cx).props;
                    if props.disabled || props.value.is_none() {
                        return;
                    }
                    let on_change = props.on_change.clone();
                    feedback::submit(Kind::Range, Ok(None), "clear", |value| {
                        if let Some(on_change) = on_change {
                            on_change(value, window, cx);
                        }
                    });
                },
                cx,
            )
        });
        let label = picker.props.label.clone();
        let help = picker.props.help.clone();
        let problem = picker.problem();
        let mut node = Node::new(Role::Group);
        node.set_label(label.to_string());
        feedback::decorate(&mut node, Kind::Range, problem, help.as_ref(), cx);

        let tab_exit = picker.tab_exit.clone();
        let clear_group = picker.clear_group.clone();
        let frame = TextField::frame(focus.is_focused(window), cx).child(
            h_flex()
                .gap(Space::S4.rems(cx))
                .flex_wrap()
                .items_center()
                .child(
                    div()
                        .min_w_0()
                        .child(Label::new(picker.display_value(cx)).color(
                            if picker.props.disabled {
                                TextColor::Disabled
                            } else if picker.props.value.is_none() {
                                TextColor::Placeholder
                            } else {
                                TextColor::Default
                            },
                        )),
                )
                .child(popover)
                .children(clear),
        );
        let field = Semantic::new(&picker.rendered, PICKER, PICKER, node)
            .render(named(
                div()
                    .max_w_full()
                    .on_children_prepainted(move |_, window, cx| {
                        if let Some(forward) = tab_exit.take() {
                            let focus = focus.clone();
                            let clear = clear_group.clone();
                            window.defer(cx, move |window, cx| {
                                DateState::finish_tab_exit(
                                    forward,
                                    focus.clone(),
                                    focus,
                                    clear,
                                    window,
                                    cx,
                                );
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
                false,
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

#[derive(Clone, Copy)]
enum Selection {
    Empty,
    Start(NaiveDate),
    Complete(DateRange),
}

pub(super) struct Draft {
    owner_value: Option<DateRange>,
    selection: Selection,
    refused: Option<DateRange>,
    pub(super) hover: Option<NaiveDate>,
}

impl Draft {
    pub(super) fn new(value: Option<DateRange>) -> Self {
        Self {
            owner_value: value,
            selection: value.map_or(Selection::Empty, Selection::Complete),
            refused: None,
            hover: None,
        }
    }

    pub(super) fn sync(
        &mut self,
        value: Option<DateRange>,
        constraints: &DateConstraints,
        week: Option<WeekInfo>,
    ) {
        if self.owner_value != value {
            *self = Self::new(value);
        }
        if let Some(candidate) = self.refused
            && constraints.check_range(candidate, week).is_ok()
        {
            self.refused = None;
        }
    }

    pub(super) fn choose(
        &mut self,
        date: NaiveDate,
        constraints: &DateConstraints,
        week: Option<WeekInfo>,
    ) {
        self.hover = None;
        let start = match self.selection {
            Selection::Start(start) if self.refused.is_none() && start <= date => Some(start),
            _ => None,
        };
        let candidate = DateRange::new(start.unwrap_or(date), date);
        match constraints.check_range(candidate, week) {
            Ok(()) => {
                self.refused = None;
                self.selection = if start.is_some() {
                    Selection::Complete(candidate)
                } else {
                    Selection::Start(date)
                };
            }
            Err(reason) => {
                self.refused = Some(candidate);
                feedback::record_refusal(Kind::Range, reason);
            }
        }
    }

    pub(super) fn can_preview(&self) -> bool {
        matches!(self.selection, Selection::Start(_))
    }

    pub(super) fn applicable(
        &self,
        constraints: &DateConstraints,
        week: Option<WeekInfo>,
    ) -> Option<DateRange> {
        if self.refused.is_some() {
            return None;
        }
        match self.selection {
            Selection::Complete(value)
                if self.owner_value != Some(value)
                    && constraints.check_range(value, week).is_ok() =>
            {
                Some(value)
            }
            _ => None,
        }
    }

    pub(super) fn status(
        &self,
        constraints: &DateConstraints,
        week: Option<WeekInfo>,
        cx: &App,
    ) -> Option<SharedString> {
        let refused = self
            .refused
            .and_then(|range| constraints.range_refusal(range, week));
        if let Some(reason) = refused {
            return Some(reason.message(cx));
        }
        match self.selection {
            Selection::Empty => constraints.problem(week).map(|reason| reason.message(cx)),
            Selection::Start(date) => Some(
                constraints
                    .check(date, week)
                    .err()
                    .map_or_else(|| tr(cx, "range_choose_end"), |reason| reason.message(cx)),
            ),
            Selection::Complete(range) => Some(constraints.range_refusal(range, week).map_or_else(
                || {
                    let value = range.format(cx);
                    t_with(cx, "yard_ui.date_picker_range_chosen", &[("range", &value)])
                },
                |reason| reason.message(cx),
            )),
        }
    }

    pub(super) fn refusal_at(
        &self,
        date: NaiveDate,
        constraints: &DateConstraints,
        week: Option<WeekInfo>,
    ) -> Option<Refusal> {
        self.refused
            .filter(|range| range.end() == date)
            .and_then(|range| constraints.range_refusal(range, week))
    }

    pub(super) fn cell(&self, date: NaiveDate, active: NaiveDate) -> CellMark {
        let (start, end, preview) = match self.selection {
            Selection::Empty => return CellMark::Outside,
            Selection::Start(start) => (start, self.hover.unwrap_or(active).max(start), true),
            Selection::Complete(range) => (range.start, range.end, false),
        };
        if date == start && date == end && !preview {
            CellMark::Single
        } else if date == start {
            CellMark::Start
        } else if date == end && start < end {
            if preview {
                CellMark::PreviewEnd
            } else {
                CellMark::End
            }
        } else if start < date && date < end {
            if preview {
                CellMark::PreviewInterior
            } else {
                CellMark::Interior
            }
        } else {
            CellMark::Outside
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CellMark {
    Outside,
    Start,
    End,
    Interior,
    PreviewEnd,
    PreviewInterior,
    Single,
}

impl CellMark {
    pub(super) fn selected(self) -> bool {
        matches!(
            self,
            Self::Start | Self::End | Self::Interior | Self::Single
        )
    }

    pub(super) fn label_key(self) -> Option<&'static str> {
        match self {
            Self::Outside => None,
            Self::Start => Some("range_start"),
            Self::End => Some("range_end"),
            Self::Interior => Some("range_interior"),
            Self::PreviewEnd => Some("range_preview_end"),
            Self::PreviewInterior => Some("range_preview_interior"),
            Self::Single => Some("range_single"),
        }
    }
}
