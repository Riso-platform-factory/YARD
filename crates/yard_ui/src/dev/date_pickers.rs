//! A controlled Gregorian date field and a non-modal month calendar.

mod accessibility;
mod calendar;
mod constraints;
mod segments;

pub use constraints::DateConstraints;

use self::accessibility::{CLEAR, EDIT_STATUS, PICKER, Rendered, Semantic, TRIGGER};
use self::{
    calendar::Calendar,
    constraints::Refusal,
    segments::{Draft, Segment},
};
use crate::{
    Icon, IconName, Label, LabelSize, Popover, PopoverTrigger, Space, TextColor, TextField,
    Tooltip, h_flex, v_flex,
};
use chrono::NaiveDate;
use gpui::{
    App, Context, Div, ElementId, Entity, FocusHandle, Global, InteractiveElement, IntoElement,
    ParentElement, RenderOnce, SharedString, StatefulInteractiveElement, Styled, Subscription,
    WeakEntity, Window, WindowId,
    accesskit::{Action, HasPopup, Invalid, Node, Role},
    div,
    prelude::FluentBuilder,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};
use theme::ActiveTheme;
use yard_i18n::{DateFieldPart, DateLength, WeekInfo};

type OnChange = Rc<dyn Fn(Option<NaiveDate>, &mut Window, &mut App)>;

/// A segmented date field. The application supplies the current value and receives proposed changes.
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
    on_change: Option<OnChange>,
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

type PickerRegistry = HashMap<(WindowId, ElementId), WeakEntity<State>>;

#[derive(Default)]
struct Pickers(Rc<RefCell<PickerRegistry>>);

impl Global for Pickers {}

struct RefusedEdit {
    candidate: Option<NaiveDate>,
    segment: Segment,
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
    draft: Option<Draft>,
    refused_edit: Option<RefusedEdit>,
    rendered: Rc<RefCell<Rendered>>,
    tab_exit: Rc<Cell<Option<bool>>>,
    clear_group: FocusHandle,
    calendar: Option<WeakEntity<Calendar>>,
    _subscriptions: [Subscription; 2],
}

impl State {
    fn new(id: ElementId, props: Props, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field_focus = cx.focus_handle();
        let trigger_focus = cx.focus_handle();
        let key = (window.window_handle().window_id(), id.clone());
        let pickers = cx.default_global::<Pickers>().0.clone();
        let weak = cx.weak_entity();
        pickers.borrow_mut().insert(key.clone(), weak.clone());
        let remove = Subscription::new(move || {
            let mut pickers = pickers.borrow_mut();
            if pickers.get(&key) == Some(&weak) {
                pickers.remove(&key);
            }
        });
        let weak = cx.weak_entity();
        let blur = window.on_focus_out(&field_focus, cx, move |_, window, cx| {
            let _ = weak.update(cx, |state, cx| state.cancel_edit(window, cx));
        });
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
            draft: None,
            refused_edit: None,
            rendered: Rc::default(),
            tab_exit: Rc::default(),
            clear_group: cx.focus_handle(),
            calendar: None,
            _subscriptions: [remove, blur],
        }
    }

    fn selector(&self, suffix: &str) -> String {
        format!("{}/{suffix}", self.id)
    }

    fn message(&self) -> Option<Refusal> {
        self.edit_refusal()
            .or_else(|| self.props.constraints.problem(self.week))
            .or_else(|| {
                self.props
                    .value
                    .and_then(|value| self.props.constraints.check(value, self.week).err())
            })
            .or_else(|| self.first_allowed.is_none().then_some(Refusal::Empty))
    }

    fn calendar(&self, cx: &App) -> Option<Entity<Calendar>> {
        self.calendar
            .as_ref()?
            .upgrade()
            .filter(|calendar| !calendar.read(cx).closed)
    }

    fn cancel_edit(&mut self, window: &mut Window, _: &mut Context<Self>) {
        let edited = self.draft.take().is_some();
        let invalid = self.refused_edit.take().is_some();
        if edited || invalid {
            window.refresh();
        }
    }

    fn edit_refusal(&self) -> Option<Refusal> {
        let refusal = self.refused_edit.as_ref()?;
        match refusal.candidate {
            Some(date) => self.props.constraints.check(date, self.week).err(),
            None => Some(Refusal::Impossible),
        }
    }

    fn description(&self, reason: Option<Refusal>, cx: &App) -> Option<String> {
        match (reason, self.props.help.as_ref()) {
            (Some(reason), Some(help)) => Some(format!("{} {help}", reason.message(cx))),
            (Some(reason), None) => Some(reason.message(cx).to_string()),
            (None, Some(help)) => Some(help.to_string()),
            (None, None) => None,
        }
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

    fn submit(
        &mut self,
        value: Result<Option<NaiveDate>, Refusal>,
        via: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.props.disabled {
            return false;
        }
        let value = value.and_then(|value| {
            if let Some(date) = value {
                self.props.constraints.check(date, self.week)?;
            }
            Ok(value)
        });
        match value {
            Ok(value) => {
                let _span = tracing::info_span!("picker-commit", kind = "date", via).entered();
                self.draft = None;
                self.refused_edit = None;
                tracing::debug!("committing date choice");
                if let Some(change) = self.props.on_change.clone() {
                    // Application code may redraw or otherwise interact with the field.
                    change(value, window, cx);
                }
                window.refresh();
                true
            }
            Err(reason) => {
                reason.record();
                false
            }
        }
    }

    fn field_target(&self) -> FocusHandle {
        self.segments()
            .next()
            .map_or(&self.trigger_focus, |segment| {
                &self.segment_focus[segment.index()]
            })
            .clone()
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
                    "disabled"
                } else {
                    "locale-change"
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
                state.refused_edit = None;
            }
        });

        let picker = state.read(cx);
        let field_focused = picker.field_focus.contains_focused(window, cx);
        let problem = picker.message();
        let trigger = Trigger(state.clone());
        let popover = Popover::new(("date-calendar", state.entity_id()), trigger, {
            let state = state.downgrade();
            move |window, cx| Calendar::open(state.clone(), window, cx)
        })
        .with_scroll_body(Calendar::minimum_height(window, cx));
        let clear = picker
            .props
            .value
            .map(|_| picker.clear_button(&state, window, cx));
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
        if problem.is_some() {
            node.set_invalid(Invalid::True);
        }
        if let Some(description) = picker.description(problem, cx) {
            node.set_description(description);
        }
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
            let text = problem.message(cx);
            let node = if picker.edit_refusal().is_some() {
                let mut node = Node::new(Role::Status);
                node.set_live(gpui::accesskit::Live::Polite);
                node.set_label(text.to_string());
                node.set_value(text.to_string());
                Some(node)
            } else {
                None
            };
            let element = named(div(), picker.selector("error"))
                .child(compact_label(text).color(TextColor::Error));
            if let Some(node) = node {
                Semantic::new(&picker.rendered, EDIT_STATUS, PICKER, node).render(element)
            } else {
                element
            }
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

struct Trigger(Entity<State>);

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
        self.0.read(cx).trigger_focus.clone()
    }

    fn render_popover_trigger(
        self,
        expanded: bool,
        open: impl Fn(&mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        let picker = self.0.read(cx);
        let focus = picker.trigger_focus.clone();
        let disabled = picker.props.disabled;
        let node = picker.trigger_node(expanded, cx);
        let tooltip = tr(cx, "calendar");
        let colors = cx.theme().colors();
        let open = Rc::new(open);
        let mut semantic = Semantic::new(&picker.rendered, TRIGGER, PICKER, node).focus(&focus);
        if !disabled {
            let open = open.clone();
            semantic = semantic.on_action(Action::Click, move |_, window, cx| open(window, cx));
        }
        let button = semantic
            .render(named(h_flex(), picker.selector("trigger")))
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
                    .hover(|style| style.bg(colors.ghost_element_hover))
                    .active(|style| style.bg(colors.ghost_element_active))
                    .on_click({
                        let open = open.clone();
                        move |_, window, cx| open(window, cx)
                    })
                    .on_action(move |_: &PickerKey, window, cx| open(window, cx))
            });
        crate::button::with_focus_ring(button, &focus, window, cx)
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

    fn clear_button(&self, state: &Entity<State>, _: &Window, cx: &App) -> impl IntoElement {
        let label = tr(cx, "clear");
        let weak = state.downgrade();
        let clear = move |window: &mut Window, cx: &mut App| {
            let _ = weak.update(cx, |picker, cx| {
                if picker.props.value.is_some() {
                    picker.submit(Ok(None), "clear", window, cx);
                }
            });
        };
        let mut node = Node::new(Role::Button);
        node.set_label(label.to_string());
        if self.props.disabled {
            node.set_disabled();
        }
        let mut semantic = Semantic::new(&self.rendered, CLEAR, PICKER, node);
        if !self.props.disabled {
            let clear = clear.clone();
            semantic = semantic.on_action(Action::Click, move |_, window, cx| clear(window, cx));
        }
        semantic
            .record(named(div(), self.selector("clear")))
            .track_focus(&self.clear_group)
            .child(
                crate::Button::new("date-clear", label)
                    .style(crate::ButtonStyle::Transparent)
                    .disabled(self.props.disabled)
                    .on_click(clear),
            )
    }
}
