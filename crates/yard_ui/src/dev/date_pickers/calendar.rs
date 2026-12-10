use super::segments::Segmented;

use super::{
    PickerKey, State,
    accessibility::{
        DIALOG, GRID, HEADER_ROW, HEADING, NEXT, PICKER, PREV, STATUS, Semantic, blank_id, day_id,
        header_id, row_id,
    },
    compact_label,
    constraints::{FIRST_DATE, LAST_DATE, Refusal},
    named,
    segments::localize_digits,
    tr,
};
use crate::{
    ButtonStyle, IconButton, IconName, Label, Space, TextColor, Tooltip, close_window_overlay,
    h_flex, v_flex,
};
use chrono::{Datelike, Days, Months, NaiveDate, TimeDelta, Weekday};
use gpui::{
    App, AppContext, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, MouseButton, ParentElement, Render, ScrollHandle,
    SharedString, StatefulInteractiveElement, Styled, WeakEntity, Window,
    accesskit::{Action, Live, Node, Role},
    div,
    prelude::FluentBuilder,
};
use std::{cell::Cell, rc::Rc};
use theme::ActiveTheme;
use yard_i18n::{WeekdayLength, format_full_date, format_weekday, format_year_month};

const COLUMNS: usize = 7;
const ROWS: usize = 6;
// The non-layout accessibility probe and weekday row precede the week rows.
const WEEK_ROW_START: usize = 2;

pub(super) struct Calendar {
    picker: WeakEntity<State>,
    pub(super) active: NaiveDate,
    pub(super) closed: bool,
    first_hint: bool,
    keyboard_focus: bool,
    refused: Option<NaiveDate>,
    scroll: ScrollHandle,
    reveal: Rc<Cell<Option<usize>>>,
    focuses: [FocusHandle; ROWS * COLUMNS],
}

impl EventEmitter<DismissEvent> for Calendar {}

impl Focusable for Calendar {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        let first_weekday = self
            .picker
            .upgrade()
            .map_or(Weekday::Mon, |picker| picker.read(cx).first_weekday());
        self.focuses[grid_index(self.active, first_weekday)].clone()
    }
}

impl Calendar {
    pub(super) fn minimum_height(window: &Window, cx: &App) -> gpui::Pixels {
        // Reserve space for the header, status and at least one row. If neither
        // side fits, Popover uses the available viewport and may overlap the anchor.
        Space::S48.px(window, cx) + Space::S40.px(window, cx) + Space::S32.px(window, cx)
    }

    pub(super) fn open(
        picker: WeakEntity<State>,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let _span = tracing::info_span!("picker-open", kind = "date").entered();
        let entity = picker
            .upgrade()
            .expect("a trigger keeps its picker mounted");
        let state = entity.read(cx);
        let active = state
            .props
            .value
            .filter(|date| (FIRST_DATE..=LAST_DATE).contains(date))
            .or_else(|| {
                state
                    .props
                    .today
                    .filter(|&date| state.props.constraints.check(date, state.week).is_ok())
            })
            .or(state.first_allowed)
            .unwrap_or_else(|| {
                state
                    .props
                    .constraints
                    .limits()
                    .0
                    .clamp(FIRST_DATE, LAST_DATE)
            });
        let active_row = grid_index(active, state.first_weekday()) / COLUMNS;
        let calendar = cx.new(|cx| Self {
            picker,
            active,
            closed: false,
            first_hint: true,
            keyboard_focus: window.last_input_was_keyboard(),
            refused: None,
            scroll: ScrollHandle::new(),
            reveal: Rc::new(Cell::new(Some(active_row))),
            focuses: std::array::from_fn(|_| cx.focus_handle()),
        });
        entity.update(cx, |state, cx| {
            state.cancel_edit(window, cx);
            state.calendar = Some(calendar.downgrade());
        });
        tracing::debug!("opened date calendar");
        calendar
    }

    pub(super) fn dismiss(
        &mut self,
        reason: &'static str,
        restore: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.closed {
            return;
        }
        let _span = tracing::info_span!("picker-dismiss", kind = "date", reason).entered();
        self.close(restore, reason, window, cx);
        tracing::debug!("dismissed date calendar");
    }

    fn close(
        &mut self,
        restore: bool,
        reason: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.closed = true;
        if let Some(picker) = self.picker.upgrade() {
            picker.update(cx, |state, _| state.calendar = None);
            close_window_overlay(window, cx, reason);
            if restore {
                picker.read(cx).field_target().focus(window, cx);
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
        if let Some(picker) = self.picker.upgrade() {
            let accepted = picker.update(cx, |state, cx| {
                state.submit(Ok(Some(date)), via, window, cx)
            });
            if accepted {
                self.close(true, "commit", window, cx);
            } else {
                self.refused = Some(date);
                self.keyboard_focus = via != "calendar-pointer";
                self.focus_handle(cx).focus(window, cx);
                window.refresh();
            }
        }
    }

    fn move_to(&mut self, target: NaiveDate, window: &mut Window, cx: &mut Context<Self>) {
        tracing::trace!("navigated date calendar");
        self.refused = None;
        self.keyboard_focus = window.last_input_was_keyboard();
        if month_start(self.active) != month_start(target) {
            self.first_hint = false;
        }
        self.active = target.clamp(FIRST_DATE, LAST_DATE);
        if let Some(picker) = self.picker.upgrade() {
            let row = grid_index(self.active, picker.read(cx).first_weekday()) / COLUMNS;
            self.reveal.set(Some(row));
        }
        self.focus_handle(cx).focus(window, cx);
        cx.notify();
        window.refresh();
    }

    pub(super) fn month_target(&self, picker: &State, shift: i32) -> Option<NaiveDate> {
        let target = shift_months(self.active, shift)?;
        if !(FIRST_DATE..=LAST_DATE).contains(&target) {
            return None;
        }
        let (min, max) = picker.props.constraints.limits();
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
            && let Some(target) = self.month_target(picker.read(cx), shift)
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
        let first = picker.read(cx).first_weekday();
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
                self.choose(self.active, "calendar-key", window, cx);
                return;
            }
            "escape" => {
                self.dismiss("escape", true, window, cx);
                return;
            }
            "tab" | "shift-tab" => {
                self.dismiss("tab", false, window, cx);
                let state = picker.read(cx);
                let forward = key == "tab";
                let anchor = if forward {
                    state.trigger_focus.clone()
                } else {
                    state.field_target()
                };
                state.tab_exit.set(Some(forward));
                anchor.focus(window, cx);
                return;
            }
            _ => return,
        };
        if let Some(target) = target {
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

    pub(super) fn status_node(&self, state: &State, cx: &App) -> Node {
        let mut node = Node::new(Role::Status);
        let message = if self.first_hint {
            tr(cx, "keys")
        } else {
            self.heading(cx)
        };
        let reason = state
            .props
            .constraints
            .check(self.refused.unwrap_or(self.active), state.week)
            .err();
        let text = reason.map_or_else(
            || message.to_string(),
            |reason| format!("{message} {}", reason.message(cx)),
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

    pub(super) fn rows(&self, state: &State) -> impl Iterator<Item = [Option<NaiveDate>; COLUMNS]> {
        let start = grid_start(self.active, state.first_weekday());
        (0..ROWS).map(move |row| {
            std::array::from_fn(|column| {
                let date = start + Days::new((row * COLUMNS + column) as u64);
                (FIRST_DATE..=LAST_DATE).contains(&date).then_some(date)
            })
        })
    }

    pub(super) fn day_node(&self, state: &State, day: NaiveDate, cx: &App) -> Node {
        let mut node = Node::new(Role::GridCell);
        node.set_label(format_full_date(cx, day).to_string());
        node.set_selected(state.props.value == Some(day));
        if let Err(reason) = state.props.constraints.check(day, state.week) {
            node.set_disabled();
            node.set_description(reason.message(cx).to_string());
        } else if state.props.today == Some(day) {
            node.set_description(tr(cx, "today").to_string());
        }
        node
    }

    pub(super) fn arrow_node(&self, state: &State, shift: i32, cx: &App) -> Node {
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

    fn arrow(&self, shift: i32, picker: &State, cx: &Context<Self>) -> impl IntoElement {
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
            let _ = weak.update(cx, |calendar, cx| calendar.move_month(shift, window, cx));
        };
        let mut semantic = Semantic::new(
            &picker.rendered,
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
        state: &State,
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
        let mut node = self.day_node(state, date, cx);
        node.set_row_index(index / COLUMNS + 1);
        node.set_column_index(index % COLUMNS);
        let description = node.description().map(str::to_owned);
        let disabled = node.is_disabled();
        let selected = node.is_selected() == Some(true);
        let today = state.props.today == Some(date);
        let outside = date.month() != self.active.month();
        let fill = if disabled {
            colors.ghost_element_disabled
        } else if selected {
            colors.element_selected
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
            Semantic::new(&state.rendered, day_id(date), row_id(index / COLUMNS), node)
                .focus(focus);
        if !disabled {
            let click = click.clone();
            semantic = semantic.on_action(Action::Click, move |_, window, cx| {
                let _ = click.update(cx, |calendar, cx| {
                    calendar.choose(date, "calendar-accessibility", window, cx)
                });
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
                let border = if selected {
                    colors.border_selected
                } else {
                    colors.border_variant
                };
                cell.border_1().border_color(border)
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
            .on_mouse_down(MouseButton::Left, {
                let calendar = click.clone();
                move |_, window, cx| {
                    let _ = calendar.update(cx, |calendar, _| {
                        calendar.keyboard_focus = false;
                        window.refresh();
                    });
                }
            })
            .on_click(move |_, window, cx| {
                let _ = click.update(cx, |calendar, cx| {
                    calendar.choose(date, "calendar-pointer", window, cx)
                });
            })
            .child(Label::new(localize_digits(&date.day().to_string(), state.digits)).color(color));
        // Pointer movement can highlight a second cell while the keyboard focus
        // remains on the active date. Only an activation changes its modality.
        div().relative().flex_none().child(control).when(
            focus.is_focused(window) && (self.keyboard_focus || window.last_input_was_keyboard()),
            |cell| cell.child(crate::focus_ring(cx)),
        )
    }
}

impl Render for Calendar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(state) = self.picker.upgrade() else {
            return div().into_any_element();
        };
        let state = state.read(cx);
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
                Semantic::new(&state.rendered, HEADING, DIALOG, heading_node)
                    .render(named(div(), state.selector("calendar/heading")))
                    .child(Label::new(heading)),
            )
            .child(self.arrow(1, state, cx));
        let mut row = Node::new(Role::Row);
        row.set_row_index(0);
        let heading_row = Semantic::new(&state.rendered, HEADER_ROW, GRID, row)
            .render(h_flex().id("date-weekdays"))
            .flex_none()
            .children(
                state
                    .weekdays()
                    .into_iter()
                    .enumerate()
                    .map(|(index, weekday)| {
                        let mut node = Self::header_node(weekday, cx);
                        node.set_column_index(index);
                        node.set_row_index(0);
                        Semantic::new(&state.rendered, header_id(index), HEADER_ROW, node)
                            .render(named(
                                h_flex(),
                                state.selector(&format!("calendar/weekday/{index}")),
                            ))
                            .w(width)
                            .h(Space::S24.rems(cx))
                            .justify_center()
                            .overflow_hidden()
                            .child(compact_label(format_weekday(
                                cx,
                                weekday,
                                WeekdayLength::Short,
                            )))
                    }),
            );
        let weeks = self.rows(state).enumerate().map(|(row, dates)| {
            let mut node = Node::new(Role::Row);
            node.set_row_index(row + 1);
            Semantic::new(&state.rendered, row_id(row), GRID, node)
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
                            &state.rendered,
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
                    let Some(row) = scroll.bounds_for_item(row + WEEK_ROW_START) else {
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
        let status_text: SharedString = status.label().unwrap_or_default().to_owned().into();
        let empty = state.first_allowed.is_none();
        Semantic::new(&state.rendered, DIALOG, PICKER, self.dialog_node(cx))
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
                Semantic::new(&state.rendered, GRID, DIALOG, grid)
                    .render(named(grid_body, state.selector("calendar/grid")))
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(heading_row)
                    .children(weeks),
            )
            .when(empty, |element| {
                element.child(
                    named(div(), state.selector("calendar/empty"))
                        .flex_none()
                        .child(compact_label(Refusal::Empty.message(cx)).color(TextColor::Muted)),
                )
            })
            .child(
                Semantic::new(&state.rendered, STATUS, DIALOG, status)
                    .render(named(div(), state.selector("calendar/status")))
                    .flex_none()
                    .child(compact_label(status_text).color(TextColor::Muted)),
            )
            .into_any_element()
    }
}

impl Drop for Calendar {
    fn drop(&mut self) {
        if !self.closed {
            let _span =
                tracing::info_span!("picker-dismiss", kind = "date", reason = "overlay-closed")
                    .entered();
            tracing::debug!("released date calendar");
        }
    }
}

impl State {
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
