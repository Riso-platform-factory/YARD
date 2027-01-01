use super::segments::Segmented;

use super::{
    DateConstraints, DateRange, PickerKey, State,
    accessibility::{
        APPLY, DIALOG, GRID, HEADER_ROW, HEADING, NEXT, PICKER, PREV, Rendered, STATUS, Semantic,
        blank_id, day_id, header_id, row_id,
    },
    compact_label,
    constraints::{FIRST_DATE, LAST_DATE, Refusal},
    feedback::{self, Kind},
    named,
    range::{self, CellMark},
    segments::localize_digits,
    tr,
};
use crate::{
    Button, ButtonStyle, IconButton, IconName, Label, LabelSize, OverlayCloseReason, Space,
    TextColor, Tooltip, close_window_overlay, h_flex, v_flex,
};
use chrono::{Datelike, Days, Months, NaiveDate, TimeDelta, Weekday};
use gpui::{
    App, AppContext, Context, DismissEvent, ElementId, Entity, EventEmitter, FocusHandle,
    Focusable, InteractiveElement, IntoElement, MouseButton, ParentElement, Pixels, Render,
    ScrollHandle, SharedString, StatefulInteractiveElement, Styled, WeakEntity, Window,
    accesskit::{Action, Live, Node, Role},
    div,
    prelude::FluentBuilder,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use theme::ActiveTheme;
use yard_i18n::{WeekInfo, WeekdayLength, format_full_date, format_weekday, format_year_month};

const COLUMNS: usize = 7;
const ROWS: usize = 6;

pub(super) struct Calendar {
    picker: Owner,
    pub(super) active: NaiveDate,
    pub(super) closed: bool,
    first_hint: bool,
    keyboard_focus: bool,
    refused: Option<NaiveDate>,
    range: Option<range::Draft>,
    apply_focus: Option<FocusHandle>,
    scroll: ScrollHandle,
    reveal: Rc<Cell<Option<usize>>>,
    focuses: [FocusHandle; ROWS * COLUMNS],
}

pub(super) enum Owner {
    Date(WeakEntity<State>),
    Range(WeakEntity<range::State>),
}

enum Picker {
    Date(Entity<State>),
    Range(Entity<range::State>),
}

impl Owner {
    fn upgrade(&self) -> Option<Picker> {
        match self {
            Self::Date(picker) => picker.upgrade().map(Picker::Date),
            Self::Range(picker) => picker.upgrade().map(Picker::Range),
        }
    }

    fn kind(&self) -> Kind {
        match self {
            Self::Date(_) => Kind::Date,
            Self::Range(_) => Kind::Range,
        }
    }
}

struct CalendarView<'a> {
    id: &'a ElementId,
    rendered: &'a Rc<RefCell<Rendered>>,
    constraints: &'a DateConstraints,
    week: Option<WeekInfo>,
    digits: [char; 10],
    today: Option<NaiveDate>,
    first_allowed: Option<NaiveDate>,
    value: Option<NaiveDate>,
}

impl Picker {
    fn view<'a>(&'a self, cx: &'a App) -> CalendarView<'a> {
        match self {
            Self::Date(picker) => {
                let state = picker.read(cx);
                CalendarView {
                    id: &state.id,
                    rendered: &state.rendered,
                    constraints: &state.props.constraints,
                    week: state.week,
                    digits: state.digits,
                    today: state.props.today,
                    first_allowed: state.first_allowed,
                    value: state.props.value,
                }
            }
            Self::Range(picker) => {
                let state = picker.read(cx);
                CalendarView {
                    id: &state.id,
                    rendered: &state.rendered,
                    constraints: &state.props.constraints,
                    week: state.week,
                    digits: state.digits,
                    today: state.props.today,
                    first_allowed: state.first_allowed,
                    value: state.props.value.map(|range| range.start()),
                }
            }
        }
    }

    fn set_calendar(
        &self,
        calendar: Option<WeakEntity<Calendar>>,
        window: &mut Window,
        cx: &mut App,
    ) {
        match self {
            Self::Date(picker) => picker.update(cx, |state, cx| {
                if calendar.is_some() {
                    state.cancel_edit(window, cx);
                }
                state.calendar = calendar;
            }),
            Self::Range(picker) => picker.update(cx, |state, _| state.calendar = calendar),
        }
    }

    fn field_target(&self, cx: &App) -> FocusHandle {
        match self {
            Self::Date(picker) => picker.read(cx).field_target(),
            Self::Range(picker) => picker.read(cx).trigger_focus.clone(),
        }
    }

    fn exit_target(&self, forward: bool, cx: &App) -> FocusHandle {
        match self {
            Self::Date(picker) => {
                let state = picker.read(cx);
                state.tab_exit.set(Some(forward));
                if forward {
                    state.trigger_focus.clone()
                } else {
                    state.field_target()
                }
            }
            Self::Range(picker) => {
                let state = picker.read(cx);
                state.tab_exit.set(Some(forward));
                state.trigger_focus.clone()
            }
        }
    }
}

impl EventEmitter<DismissEvent> for Calendar {}

impl Focusable for Calendar {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        let first_weekday = self
            .picker
            .upgrade()
            .map_or(Weekday::Mon, |picker| picker.view(cx).first_weekday());
        self.focuses[grid_index(self.active, first_weekday)].clone()
    }
}

impl Calendar {
    pub(super) fn minimum_height(window: &Window, cx: &App) -> gpui::Pixels {
        // Reserve space for the month and weekday headers, status and a day row.
        // Popover can overlap the anchor when neither side has enough room.
        Space::S48.px(window, cx)
            + Space::S40.px(window, cx)
            + Space::S32.px(window, cx)
            + Space::S24.px(window, cx)
    }

    pub(super) fn open(picker: Owner, window: &mut Window, cx: &mut App) -> Entity<Self> {
        let kind = picker.kind().as_str();
        let _span = tracing::info_span!("picker-open", kind).entered();
        let entity = picker
            .upgrade()
            .expect("a trigger keeps its picker mounted");
        let state = entity.view(cx);
        let active = state
            .value
            .filter(|date| (FIRST_DATE..=LAST_DATE).contains(date))
            .or_else(|| {
                state
                    .today
                    .filter(|&date| state.constraints.check(date, state.week).is_ok())
            })
            .or(state.first_allowed)
            .unwrap_or_else(|| state.constraints.limits().0.clamp(FIRST_DATE, LAST_DATE));
        let range = match &entity {
            Picker::Date(_) => None,
            Picker::Range(picker) => Some(range::Draft::new(picker.read(cx).props.value)),
        };
        let active_row = grid_index(active, state.first_weekday()) / COLUMNS;
        let calendar = cx.new(|cx| Self {
            picker,
            active,
            closed: false,
            first_hint: true,
            keyboard_focus: window.last_input_was_keyboard(),
            refused: None,
            range,
            apply_focus: None,
            scroll: ScrollHandle::new(),
            reveal: Rc::new(Cell::new(Some(active_row))),
            focuses: std::array::from_fn(|_| cx.focus_handle()),
        });
        entity.set_calendar(Some(calendar.downgrade()), window, cx);
        tracing::debug!("opened calendar");
        calendar
    }

    pub(super) fn dismiss(
        &mut self,
        reason: OverlayCloseReason,
        restore: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.closed {
            return;
        }
        let _span = tracing::info_span!(
            "picker-dismiss",
            kind = self.picker.kind().as_str(),
            reason = reason.as_str()
        )
        .entered();
        self.close(restore, reason, window, cx);
        tracing::debug!("dismissed calendar");
    }

    fn close(
        &mut self,
        restore: bool,
        reason: OverlayCloseReason,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.closed = true;
        if let Some(picker) = self.picker.upgrade() {
            picker.set_calendar(None, window, cx);
            close_window_overlay(window, cx, reason);
            if restore {
                picker.field_target(cx).focus(window, cx);
            }
        }
    }

    pub(super) fn choose(
        &mut self,
        date: NaiveDate,
        via: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.closed {
            return;
        }
        match self.picker.upgrade() {
            Some(Picker::Date(picker)) => {
                let accepted = picker.update(cx, |state, cx| {
                    state.submit(Ok(Some(date)), via, window, cx)
                });
                if accepted {
                    self.close(true, OverlayCloseReason::Commit, window, cx);
                } else {
                    self.refused = Some(date);
                    self.keyboard_focus = via != "calendar-pointer";
                    self.focus_handle(cx).focus(window, cx);
                    window.refresh();
                }
            }
            Some(Picker::Range(picker)) => {
                let state = picker.read(cx);
                if state.props.disabled {
                    return;
                }
                let draft = self.range.as_mut().expect("range calendar has a draft");
                draft.sync(state.props.value, &state.props.constraints, state.week);
                draft.choose(date, &state.props.constraints, state.week);
                self.move_to(date, window, cx);
            }
            None => {}
        }
    }

    fn applicable(&self, state: &range::State) -> Option<DateRange> {
        if state.props.disabled {
            return None;
        }
        self.range
            .as_ref()?
            .applicable(&state.props.constraints, state.week)
    }

    fn apply(&mut self, via: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        if self.closed {
            return;
        }
        let Some(Picker::Range(picker)) = self.picker.upgrade() else {
            return;
        };
        let state = picker.read(cx);
        self.range
            .as_mut()
            .expect("range calendar has a draft")
            .sync(state.props.value, &state.props.constraints, state.week);
        let Some(value) = self.applicable(state) else {
            return;
        };
        let on_change = state.props.on_change.clone();
        feedback::submit(Kind::Range, Ok(Some(value)), via, |value| {
            self.close(true, OverlayCloseReason::Commit, window, cx);
            if let Some(on_change) = on_change {
                on_change(value, window, cx);
            }
        });
    }

    fn hover(&mut self, date: NaiveDate, entered: bool, window: &mut Window) {
        if let Some(draft) = &mut self.range
            && draft.can_preview()
        {
            let next = if entered {
                Some(date)
            } else if draft.hover == Some(date) {
                None
            } else {
                return;
            };
            if draft.hover != next {
                tracing::trace!("previewed date range");
                draft.hover = next;
                window.refresh();
            }
        }
    }

    fn move_to(&mut self, target: NaiveDate, window: &mut Window, cx: &mut Context<Self>) {
        tracing::trace!("navigated calendar");
        if let Some(draft) = &mut self.range {
            draft.hover = None;
        }
        self.refused = None;
        self.keyboard_focus = window.last_input_was_keyboard();
        if self.range.is_some() || month_start(self.active) != month_start(target) {
            self.first_hint = false;
        }
        self.active = target.clamp(FIRST_DATE, LAST_DATE);
        if let Some(picker) = self.picker.upgrade() {
            let row = grid_index(self.active, picker.view(cx).first_weekday()) / COLUMNS;
            self.reveal.set(Some(row));
        }
        self.focus_handle(cx).focus(window, cx);
        cx.notify();
        window.refresh();
    }

    fn month_target(&self, picker: &CalendarView<'_>, shift: i32) -> Option<NaiveDate> {
        let target = shift_months(self.active, shift)?;
        if !(FIRST_DATE..=LAST_DATE).contains(&target) {
            return None;
        }
        let (min, max) = picker.constraints.limits();
        if min > max {
            return None;
        }
        let target_month = month_start(target);
        let (first, last) = (month_start(min), month_start(max));
        if (shift < 0 && target_month < first) || (shift > 0 && target_month > last) {
            None
        } else {
            Some(target)
        }
    }

    pub(super) fn move_month(&mut self, shift: i32, window: &mut Window, cx: &mut Context<Self>) {
        if self.closed {
            return;
        }
        if let Some(picker) = self.picker.upgrade()
            && let Some(target) = self.month_target(&picker.view(cx), shift)
        {
            self.move_to(target, window, cx);
        }
    }

    fn key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.closed {
            return;
        }
        let Some(picker) = self.picker.upgrade() else {
            return;
        };
        let first = picker.view(cx).first_weekday();
        let apply_focused = self
            .apply_focus
            .as_ref()
            .is_some_and(|focus| focus.is_focused(window));
        let offset = i64::from(weekday_offset(self.active, first));
        let target = match key {
            "left" => Some(self.active - Days::new(1)),
            "right" => Some(self.active + Days::new(1)),
            "up" => Some(self.active - Days::new(7)),
            "down" => Some(self.active + Days::new(7)),
            "home" => Some(self.active - TimeDelta::days(offset)),
            "end" => Some(self.active + TimeDelta::days(6 - offset)),
            "pageup" => shift_months(self.active, -1),
            "pagedown" => shift_months(self.active, 1),
            "shift-pageup" => shift_months(self.active, -12),
            "shift-pagedown" => shift_months(self.active, 12),
            "enter" | "space" => {
                if apply_focused {
                    self.apply("apply-key", window, cx);
                } else {
                    self.choose(self.active, "calendar-key", window, cx);
                }
                return;
            }
            "escape" => {
                self.dismiss(OverlayCloseReason::Escape, true, window, cx);
                return;
            }
            "tab" | "shift-tab" => {
                let forward = key == "tab";
                if !apply_focused
                    && forward
                    && let Some(focus) = &self.apply_focus
                    && let Picker::Range(picker) = &picker
                    && self.applicable(picker.read(cx)).is_some()
                {
                    focus.focus(window, cx);
                    return;
                }
                if apply_focused && !forward {
                    self.focus_handle(cx).focus(window, cx);
                    return;
                }
                self.dismiss(OverlayCloseReason::Tab, false, window, cx);
                picker.exit_target(forward, cx).focus(window, cx);
                return;
            }
            _ => return,
        };
        if let Some(target) = target.filter(|_| !apply_focused) {
            // At either civil boundary, Page Up/Down stops instead of jumping
            // to the first or last day of the already displayed month.
            if key.ends_with("pageup") || key.ends_with("pagedown") {
                if (FIRST_DATE..=LAST_DATE).contains(&target) {
                    self.move_to(target, window, cx);
                }
            } else {
                self.move_to(target, window, cx);
            }
        }
    }

    pub(super) fn heading(&self, cx: &App) -> SharedString {
        format_year_month(cx, self.active.year(), self.active.month())
    }

    fn status_node(&self, state: &CalendarView<'_>, cx: &App) -> Node {
        let mut node = Node::new(Role::Status);
        let message = if self.first_hint {
            tr(cx, "keys")
        } else {
            self.heading(cx)
        };
        let day_reason = || {
            state
                .constraints
                .check(self.refused.unwrap_or(self.active), state.week)
                .err()
                .map(|reason| reason.message(cx))
        };
        let detail = if let Some(draft) = &self.range {
            draft
                .status(state.constraints, state.week, cx)
                .or_else(|| {
                    state
                        .first_allowed
                        .is_none()
                        .then(|| Refusal::Empty.message(cx))
                })
                .or_else(day_reason)
                .or_else(|| Some(tr(cx, "range_choose_start")))
        } else {
            day_reason()
        };
        let text = detail.map_or_else(
            || message.to_string(),
            |detail| format!("{message} {detail}"),
        );
        node.set_live(Live::Polite);
        node.set_label(text.clone());
        node.set_value(text);
        node
    }

    pub(super) fn dialog_node(&self, cx: &App) -> Node {
        let mut node = Node::new(Role::Dialog);
        node.set_label(tr(cx, "calendar").to_string());
        node
    }

    fn rows(&self, state: &CalendarView<'_>) -> impl Iterator<Item = [Option<NaiveDate>; COLUMNS]> {
        let start = grid_start(self.active, state.first_weekday());
        (0..ROWS).map(move |row| {
            std::array::from_fn(|column| {
                let date = start + Days::new((row * COLUMNS + column) as u64);
                (FIRST_DATE..=LAST_DATE).contains(&date).then_some(date)
            })
        })
    }

    fn day_node(&self, state: &CalendarView<'_>, day: NaiveDate, mark: CellMark, cx: &App) -> Node {
        let mut node = Node::new(Role::GridCell);
        let date = format_full_date(cx, day);
        node.set_label(mark.label_key().map_or_else(
            || date.to_string(),
            |key| format!("{date}, {}", tr(cx, key)),
        ));
        if self.range.is_some() {
            node.set_selected(mark.selected());
            if mark == CellMark::Interior {
                node.set_value(tr(cx, "range_interior").to_string());
            }
        } else {
            node.set_selected(state.value == Some(day));
        }
        if let Err(reason) = state.constraints.check(day, state.week) {
            node.set_disabled();
            node.set_description(reason.message(cx).to_string());
        } else if let Some(reason) = self
            .range
            .as_ref()
            .and_then(|draft| draft.refusal_at(day, state.constraints, state.week))
        {
            node.set_description(reason.message(cx).to_string());
        } else if state.today == Some(day) {
            node.set_description(tr(cx, "today").to_string());
        }
        node
    }

    fn arrow_node(&self, state: &CalendarView<'_>, shift: i32, cx: &App) -> Node {
        let mut node = Node::new(Role::Button);
        node.set_label(tr(cx, arrow_key(shift)).to_string());
        if self.month_target(state, shift).is_none() {
            node.set_disabled();
        }
        node
    }

    pub(super) fn header_node(day: Weekday, cx: &App) -> Node {
        let mut node = Node::new(Role::ColumnHeader);
        node.set_label(format_weekday(cx, day, WeekdayLength::Long).to_string());
        node
    }

    fn weekday_labels(
        weekdays: [Weekday; COLUMNS],
        cell_width: Pixels,
        window: &Window,
        cx: &App,
    ) -> [SharedString; COLUMNS] {
        let labels = weekdays.map(|day| format_weekday(cx, day, WeekdayLength::Short));
        let mut style = window.text_style();
        style.font_weight = theme::theme_settings(cx).ui_font(cx).weight;
        style.color = TextColor::Default.hsla(cx);
        let size = LabelSize::Small.rems().to_pixels(window.rem_size());
        let available = cell_width - Space::S2.px(window, cx) * 2.;
        if labels.iter().any(|label| {
            let run = style.to_run(label.len());
            window
                .text_system()
                .shape_line(label.clone(), size, &[run], None)
                .width()
                .ceil()
                > available
        }) {
            weekdays.map(|day| format_weekday(cx, day, WeekdayLength::Compact))
        } else {
            labels
        }
    }

    fn arrow(&self, shift: i32, picker: &CalendarView<'_>, cx: &Context<Self>) -> impl IntoElement {
        let prev = shift < 0;
        let suffix = if prev {
            "calendar/prev-month"
        } else {
            "calendar/next-month"
        };
        let icon = if prev {
            IconName::ChevronLeft
        } else {
            IconName::ChevronRight
        };
        let node = self.arrow_node(picker, shift, cx);
        let label = tr(cx, arrow_key(shift));
        let disabled = node.is_disabled();
        let weak = cx.weak_entity();
        let move_month = move |window: &mut Window, cx: &mut App| {
            // Fails only when the view or window has gone.
            weak.update(cx, |calendar, cx| calendar.move_month(shift, window, cx))
                .ok();
        };
        let mut semantic = Semantic::new(
            picker.rendered,
            if prev { PREV } else { NEXT },
            DIALOG,
            node,
        );
        if !disabled {
            let move_month = move_month.clone();
            semantic =
                semantic.on_action(Action::Click, move |_, window, cx| move_month(window, cx));
        }
        let button = IconButton::new(arrow_key(shift), icon)
            .style(ButtonStyle::Transparent)
            .aria_label(label.clone())
            .tooltip(Tooltip::text_with_private_selector(
                label,
                Some("date-picker-month-tooltip"),
            ))
            .disabled(disabled)
            .with_parent_focus()
            .on_click(move_month);
        semantic
            .record(named(div(), picker.selector(suffix)))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .child(
                div()
                    .debug_selector(move || format!("ICON-{icon:?}"))
                    .child(button),
            )
    }

    fn day(
        &self,
        state: &CalendarView<'_>,
        date: NaiveDate,
        width: gpui::Pixels,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let index = date
            .signed_duration_since(grid_start(self.active, state.first_weekday()))
            .num_days() as usize;
        let focus = &self.focuses[index];
        let colors = cx.theme().colors();
        let mark = self
            .range
            .as_ref()
            .map_or(CellMark::Outside, |draft| draft.cell(date, self.active));
        let mut node = self.day_node(state, date, mark, cx);
        node.set_row_index(index / COLUMNS + 1);
        node.set_column_index(index % COLUMNS);
        let description = node.description().map(str::to_owned);
        let disabled = node.is_disabled();
        let interior = mark == CellMark::Interior;
        let preview_interior = mark == CellMark::PreviewInterior;
        let preview_end = mark == CellMark::PreviewEnd;
        let selected = node.is_selected() == Some(true) && !interior;
        let today = state.today == Some(date);
        let outside = date.month() != self.active.month();
        let fill = if disabled {
            colors.ghost_element_disabled
        } else if mark == CellMark::Start {
            colors.ghost_element_selected
        } else if selected {
            colors.element_selected
        } else if interior {
            colors.ghost_element_selected.opacity(0.5)
        } else if preview_end {
            colors.ghost_element_selected.opacity(0.7)
        } else if preview_interior {
            colors.ghost_element_selected.opacity(0.25)
        } else if today {
            colors.element_background
        } else {
            colors.ghost_element_background
        };
        let color = if disabled {
            TextColor::Disabled
        } else if today {
            TextColor::Accent
        } else if outside {
            TextColor::Muted
        } else {
            TextColor::Default
        };
        let click = cx.weak_entity();
        let mut semantic =
            Semantic::new(state.rendered, day_id(date), row_id(index / COLUMNS), node).focus(focus);
        if !disabled {
            let click = click.clone();
            semantic = semantic.on_action(Action::Click, move |_, window, cx| {
                // Fails only when the view or window has gone.
                click
                    .update(cx, |calendar, cx| {
                        calendar.choose(date, "calendar-accessibility", window, cx)
                    })
                    .ok();
            });
        }
        let control = semantic
            .render(named(
                h_flex(),
                state.selector(&format!("calendar/day/{date}")),
            ))
            .track_focus(&focus.clone().tab_stop(date == self.active))
            .w(width)
            .h(Space::S32.rems(cx))
            .justify_center()
            .rounded_sm()
            .bg(fill)
            .when(selected || today, |cell| {
                let border = if mark == CellMark::Start {
                    colors.border_selected.opacity(0.75)
                } else if selected {
                    colors.border_selected
                } else {
                    colors.border_variant
                };
                cell.border_1().border_color(border)
            })
            .when(interior && !today, |cell| {
                cell.border_b_1()
                    .border_color(colors.border_selected.opacity(0.5))
            })
            .when(preview_end, |cell| {
                cell.border_1().border_color(colors.border_variant)
            })
            .when(preview_interior, |cell| {
                cell.border_b_1().border_color(colors.border_variant)
            })
            .when_some(description, |cell, text| {
                cell.tooltip(Tooltip::text_with_private_selector(
                    text,
                    Some("date-picker-day-tooltip"),
                ))
            })
            .when(!disabled, |cell| {
                cell.hover(|style| style.bg(colors.ghost_element_hover))
                    .active(|style| style.bg(colors.ghost_element_active))
            })
            .when(self.range.is_some(), |cell| {
                let calendar = click.clone();
                cell.on_hover(move |&over, window, cx| {
                    // Fails only when the view or window has gone.
                    calendar
                        .update(cx, |calendar, _| calendar.hover(date, over, window))
                        .ok();
                })
            })
            .on_mouse_down(MouseButton::Left, {
                let calendar = click.clone();
                move |_, window, cx| {
                    // Fails only when the view or window has gone.
                    calendar
                        .update(cx, |calendar, _| {
                            calendar.keyboard_focus = false;
                            window.refresh();
                        })
                        .ok();
                }
            })
            .on_click(move |_, window, cx| {
                // Fails only when the view or window has gone.
                click
                    .update(cx, |calendar, cx| {
                        calendar.choose(date, "calendar-pointer", window, cx)
                    })
                    .ok();
            })
            .child(Label::new(localize_digits(&date.day().to_string(), state.digits)).color(color));
        // Pointer movement can highlight a second cell while the keyboard focus
        // remains on the active date. Only an activation changes its modality.
        div().relative().flex_none().child(control).when(
            focus.is_focused(window) && (self.keyboard_focus || window.last_input_was_keyboard()),
            |cell| cell.child(crate::focus_ring(cx)),
        )
    }
    fn apply_button(
        &mut self,
        picker: &Entity<range::State>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let picker = picker.read(cx);
        let enabled = self.applicable(picker).is_some();
        let rendered = picker.rendered.clone();
        let selector = picker.selector("calendar/apply");
        let label = tr(cx, "range_apply");
        let button = Button::new("range-apply", label.clone())
            .style(ButtonStyle::Filled)
            .disabled(!enabled)
            .on_click({
                let weak = cx.weak_entity();
                move |window, cx| {
                    // Fails only when the view or window has gone.
                    weak.update(cx, |calendar, cx| {
                        calendar.apply("apply-pointer", window, cx)
                    })
                    .ok();
                }
            });
        let focus = button.control_focus(window, cx);
        self.apply_focus = Some(focus.clone());
        let mut node = Node::new(Role::Button);
        node.set_label(label.to_string());
        if !enabled {
            node.set_disabled();
        }
        let weak = cx.weak_entity();
        let activate = move |window: &mut Window, cx: &mut App| {
            // Fails only when the view or window has gone.
            weak.update(cx, |calendar, cx| {
                calendar.apply("apply-accessibility", window, cx);
            })
            .ok();
        };
        let mut semantic = Semantic::new(&rendered, APPLY, DIALOG, node).focus(&focus);
        if enabled {
            let activate = activate.clone();
            semantic = semantic.on_action(Action::Click, move |_, window, cx| activate(window, cx));
        }
        let button = button.render_control(window, cx, move |button, _, _| {
            if enabled {
                button.on_a11y_action(Action::Click, move |_, window, cx| activate(window, cx))
            } else {
                button
            }
        });
        semantic
            .record(named(h_flex(), selector))
            .when(!enabled, |element| {
                element.capture_any_mouse_down(|_, window, _| window.prevent_default())
            })
            .self_end()
            .flex_none()
            .child(button)
    }
}

impl Render for Calendar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(picker) = self.picker.upgrade() else {
            return div().into_any_element();
        };
        let range_picker = match &picker {
            Picker::Date(_) => None,
            Picker::Range(picker) => Some(picker),
        };
        if let Some(picker) = range_picker
            && let Some(draft) = &mut self.range
        {
            let state = picker.read(cx);
            draft.sync(state.props.value, &state.props.constraints, state.week);
        }
        let apply = range_picker.map(|picker| self.apply_button(picker, window, cx));
        let state = &picker.view(cx);
        let edge = Space::S8.px(window, cx);
        let width = Space::S32
            .px(window, cx)
            .min((window.viewport_size().width - edge * 4.) / COLUMNS as f32)
            .max(gpui::Pixels::ZERO);
        let heading = self.heading(cx);
        let mut heading_node = Node::new(Role::Heading);
        heading_node.set_level(2);
        heading_node.set_label(heading.to_string());
        let header = h_flex()
            .justify_between()
            .gap(Space::S4.rems(cx))
            .child(self.arrow(-1, state, cx))
            .child(
                Semantic::new(state.rendered, HEADING, DIALOG, heading_node)
                    .render(named(div(), state.selector("calendar/heading")))
                    .child(Label::new(heading)),
            )
            .child(self.arrow(1, state, cx));
        let mut row = Node::new(Role::Row);
        row.set_row_index(0);
        let weekdays = state.weekdays();
        let labels = Self::weekday_labels(weekdays, width, window, cx);
        let heading_row = Semantic::new(state.rendered, HEADER_ROW, GRID, row)
            .render(h_flex().id("date-weekdays"))
            .flex_none()
            .children(weekdays.into_iter().zip(labels).enumerate().map(
                |(index, (weekday, label))| {
                    let mut node = Self::header_node(weekday, cx);
                    node.set_column_index(index);
                    node.set_row_index(0);
                    Semantic::new(state.rendered, header_id(index), HEADER_ROW, node)
                        .render(named(
                            h_flex(),
                            state.selector(&format!("calendar/weekday/{index}")),
                        ))
                        .w(width)
                        .h(Space::S24.rems(cx))
                        .justify_center()
                        .overflow_hidden()
                        .child(compact_label(label))
                },
            ));
        let weeks = self.rows(state).enumerate().map(|(row, dates)| {
            let mut node = Node::new(Role::Row);
            node.set_row_index(row + 1);
            Semantic::new(state.rendered, row_id(row), GRID, node)
                .render(h_flex().id(("date-week", row)))
                .flex_none()
                .children(dates.into_iter().enumerate().map(|(column, date)| {
                    if let Some(date) = date {
                        self.day(state, date, width, window, cx).into_any_element()
                    } else {
                        let mut node = Node::new(Role::GridCell);
                        node.set_row_index(row + 1);
                        node.set_column_index(column);
                        node.set_disabled();
                        Semantic::new(
                            state.rendered,
                            blank_id(row * COLUMNS + column),
                            row_id(row),
                            node,
                        )
                        .render(div().id(("date-grid-blank", column)))
                        .w(width)
                        .h(Space::S32.rems(cx))
                        .into_any_element()
                    }
                }))
        });
        let grid_body = v_flex().on_children_prepainted({
            let scroll = self.scroll.clone();
            let reveal = self.reveal.clone();
            move |_, window, _| {
                if let Some(row) = reveal.take() {
                    let viewport = scroll.bounds();
                    let Some(row) = scroll.bounds_for_item(row) else {
                        return;
                    };
                    let mut offset = scroll.offset();
                    let next_offset = if row.size.height > viewport.size.height
                        || row.top() + offset.y < viewport.top()
                    {
                        viewport.top() - row.top()
                    } else {
                        offset.y.min(viewport.bottom() - row.bottom())
                    };
                    let next_offset = next_offset.clamp(-scroll.max_offset().y, gpui::Pixels::ZERO);
                    if offset.y != next_offset {
                        offset.y = next_offset;
                        scroll.set_offset(offset);
                        window.refresh();
                    }
                }
            }
        });
        let mut grid = Node::new(Role::Grid);
        grid.set_column_count(COLUMNS);
        grid.set_row_count(ROWS + 1);
        let status = self.status_node(state, cx);
        // Reserve a day row, the month header and enough room for a stacked
        // status and action. In a shorter viewport the action shares the footer.
        let stacked_height = Self::minimum_height(window, cx)
            + Space::S48.px(window, cx)
            + Space::S40.px(window, cx)
            + edge * 4.;
        let compact_footer = apply.is_some() && window.viewport_size().height <= stacked_height;
        let status_text: SharedString = status.label().unwrap_or_default().to_owned().into();
        let empty = state.first_allowed.is_none();
        let status = Semantic::new(state.rendered, STATUS, DIALOG, status)
            .render(named(div(), state.selector("calendar/status")))
            .child(
                compact_label(status_text)
                    .color(TextColor::Muted)
                    .when(compact_footer, |label| label.truncate()),
            );
        let footer = if compact_footer {
            h_flex()
                .flex_none()
                .gap(Space::S4.rems(cx))
                .child(status.flex_1().min_w_0().overflow_hidden())
                .children(apply)
                .into_any_element()
        } else {
            v_flex()
                .flex_none()
                .gap(Space::S4.rems(cx))
                .child(status)
                .children(apply)
                .into_any_element()
        };
        Semantic::new(state.rendered, DIALOG, PICKER, self.dialog_node(cx))
            .render(named(v_flex(), state.selector("calendar")))
            .key_context("YardDateCalendar")
            .on_action(
                cx.listener(|calendar, key: &PickerKey, window, cx| {
                    calendar.key(key.0, window, cx)
                }),
            )
            .p(Space::S8.rems(cx))
            .gap(Space::S4.rems(cx))
            .w(width * COLUMNS as f32 + edge * 2.)
            .min_h_0()
            .child(header.flex_none())
            .child(
                Semantic::new(state.rendered, GRID, DIALOG, grid)
                    .render(named(v_flex(), state.selector("calendar/grid")))
                    .min_h_0()
                    .child(heading_row)
                    .child(
                        grid_body
                            .id("date-weeks")
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .children(weeks),
                    ),
            )
            .when(empty && !compact_footer, |element| {
                element.child(
                    named(div(), state.selector("calendar/empty"))
                        .flex_none()
                        .child(compact_label(Refusal::Empty.message(cx)).color(TextColor::Muted)),
                )
            })
            .child(footer)
            .into_any_element()
    }
}

impl Drop for Calendar {
    fn drop(&mut self) {
        if !self.closed {
            let _span = tracing::info_span!(
                "picker-dismiss",
                kind = self.picker.kind().as_str(),
                reason = "overlay-closed"
            )
            .entered();
            tracing::debug!("released calendar");
        }
    }
}

impl CalendarView<'_> {
    fn selector(&self, suffix: &str) -> String {
        format!("{}/{suffix}", self.id)
    }

    fn first_weekday(&self) -> Weekday {
        self.week.map_or(Weekday::Mon, |week| week.first_weekday())
    }

    pub(super) fn weekdays(&self) -> [Weekday; COLUMNS] {
        let mut next = self.first_weekday();
        std::array::from_fn(|_| {
            let day = next;
            next = next.succ();
            day
        })
    }
}

fn arrow_key(shift: i32) -> &'static str {
    if shift < 0 {
        "previous_month"
    } else {
        "next_month"
    }
}

fn month_start(date: NaiveDate) -> NaiveDate {
    date.with_day(1).unwrap()
}

fn shift_months(date: NaiveDate, shift: i32) -> Option<NaiveDate> {
    let months = Months::new(shift.unsigned_abs());
    if shift < 0 {
        date.checked_sub_months(months)
    } else {
        date.checked_add_months(months)
    }
}

fn weekday_offset(date: NaiveDate, first: Weekday) -> u32 {
    (date.weekday().num_days_from_monday() + COLUMNS as u32 - first.num_days_from_monday())
        % COLUMNS as u32
}

fn grid_start(month: NaiveDate, first: Weekday) -> NaiveDate {
    let first_of_month = month_start(month);
    first_of_month - Days::new(u64::from(weekday_offset(first_of_month, first)))
}

fn grid_index(date: NaiveDate, first: Weekday) -> usize {
    let first_visible = grid_start(date, first);
    date.signed_duration_since(first_visible).num_days() as usize
}
