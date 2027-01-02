mod matching;

use crate::{
    Divider, Label, List, ListBoxState, ListItem, ListItemSpacing, ScrollList, Space, TextField,
    TextInput, TextInputEvent, h_flex, v_flex,
};
use gpui::{
    Action, AnyElement, App, AppContext, AvailableSpace, Context, Entity, EventEmitter,
    FocusHandle, Focusable, InteractiveElement, IntoElement, ParentElement, Pixels, Render, Role,
    ScrollStrategy, SharedString, StatefulInteractiveElement, Styled, Subscription, Task,
    UniformListScrollHandle, Window, div, relative, size,
};
use matching::{Items, Match, query_words};
use std::{ops::Range, rc::Rc, sync::Arc};
use yard_keymap::{BindingSource, BindingSpec};

gpui::actions!(yard_picker, [SelectNext, SelectPrevious, PageDown, PageUp]);

const KEY_CONTEXT: &str = "YardPicker";

pub(crate) fn bind_keys(cx: &mut App) {
    let binding = |key, action: Box<dyn Action>| {
        BindingSpec::new(key, action, Some(KEY_CONTEXT), BindingSource::Ui)
    };
    yard_keymap::register_bindings(
        cx,
        vec![
            binding("up", Box::new(SelectPrevious)),
            binding("down", Box::new(SelectNext)),
            binding("ctrl-p", Box::new(SelectPrevious)),
            binding("ctrl-n", Box::new(SelectNext)),
            binding("pageup", Box::new(PageUp)),
            binding("pagedown", Box::new(PageDown)),
        ],
    );
}

/// One item shown and searched by a [`Picker`].
pub struct PickerItem {
    label: SharedString,
    detail: Option<SharedString>,
    alias: Option<SharedString>,
}

impl PickerItem {
    /// Creates an item with the visible text searched first.
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            detail: None,
            alias: None,
        }
    }

    /// A second text, small and muted, at the end of the row, that tells equal
    /// labels apart. It is read with the label and is not searched; what should
    /// be found goes in [`Self::alias`].
    pub fn detail(mut self, text: impl Into<SharedString>) -> Self {
        self.detail = Some(text.into());
        self
    }

    /// A second name the item is found by. It is not drawn.
    /// It is found by runs, not by scattered letters.
    pub fn alias(mut self, alias: impl Into<SharedString>) -> Self {
        self.alias = Some(alias.into());
        self
    }

    fn accessible_name(&self) -> SharedString {
        match &self.detail {
            Some(detail) => format!("{}, {detail}", self.label).into(),
            None => self.label.clone(),
        }
    }
}

/// What a [`Picker`] tells its host.
pub enum PickerEvent {
    /// The index in the items the host gave.
    Confirmed(usize),
}

type Trailing = Rc<dyn Fn(usize, &mut Window, &mut App) -> AnyElement>;
type OnSelected = Rc<dyn Fn(Option<usize>, &mut App)>;

/// A searchable list that lets the user choose one item.
pub struct Picker {
    input: Entity<TextInput>,
    label: Option<SharedString>,
    initial_placeholder: Option<SharedString>,
    empty_message: SharedString,
    trailing: Option<Trailing>,
    on_selected: Option<OnSelected>,
    max_height: Option<Pixels>,
    items: Arc<Items>,
    shown: Arc<Items>,
    matches: Rc<Vec<Match>>,
    empty_selected: Option<usize>,
    selected: usize,
    last_selected: Option<usize>,
    listbox: ListBoxState,
    scroll: UniformListScrollHandle,
    pending: Option<Task<()>>,
    confirm_on_update: bool,
    _subscription: Subscription,
}

impl Picker {
    /// Creates a picker showing `items` in the given order.
    pub fn new(items: Vec<PickerItem>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let listbox = ListBoxState::default();
        let input = cx.new(|cx| {
            let mut input = TextInput::new(window, cx);
            input.set_accessible_listbox(listbox.clone());
            input
        });
        let subscription = cx.subscribe(&input, |this, _, event, cx| match event {
            TextInputEvent::Changed => this.search(cx),
            TextInputEvent::Confirmed if this.pending.is_some() => this.confirm_on_update = true,
            TextInputEvent::Confirmed => this.confirm(cx),
        });
        // Apply the builder's texts after the host has finished constructing the picker.
        cx.defer_in(window, |this, _, cx| {
            this.input.update(cx, |input, cx| {
                if let Some(label) = this.label.clone() {
                    input.set_label(label, cx);
                }
                if let Some(placeholder) = this.initial_placeholder.take() {
                    input.set_placeholder(placeholder, cx);
                }
            });
            this.update_status(cx);
        });
        let items = Arc::new(Items::new(items));
        let matches = items.all();
        let last_selected = matches.first().map(|row| row.index);
        Self {
            input,
            label: None,
            initial_placeholder: None,
            empty_message: yard_i18n::t(cx, "yard_ui.no_items"),
            trailing: None,
            on_selected: None,
            max_height: None,
            matches: Rc::new(matches),
            shown: items.clone(),
            items,
            empty_selected: None,
            selected: 0,
            last_selected,
            listbox,
            scroll: UniformListScrollHandle::new(),
            pending: None,
            confirm_on_update: false,
            _subscription: subscription,
        }
    }

    /// Sets the query field's accessible name.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Sets the query field's placeholder text.
    pub fn placeholder(mut self, text: impl Into<SharedString>) -> Self {
        self.initial_placeholder = Some(text.into());
        self
    }

    /// Sets the message drawn and announced when nothing matches.
    pub fn empty_message(mut self, message: impl Into<SharedString>) -> Self {
        self.empty_message = message.into();
        self
    }

    /// What a row shows at its end, by the item's index.
    pub fn trailing(
        mut self,
        render: impl Fn(usize, &mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        self.trailing = Some(Rc::new(render));
        self
    }

    /// Selects and reveals `index` while the query is empty.
    /// An index out of range is ignored.
    pub fn selected(mut self, index: usize) -> Self {
        if index < self.items.entries.len() {
            self.empty_selected = Some(index);
            self.selected = index;
            self.last_selected = Some(index);
            self.scroll.scroll_to_item(index, ScrollStrategy::Center);
        } else {
            self.empty_selected = None;
        }
        self
    }

    /// Replaces the default maximum height of the results list.
    pub fn max_height(mut self, height: Pixels) -> Self {
        self.max_height = Some(height);
        self
    }

    pub(crate) fn on_selected(
        mut self,
        callback: impl Fn(Option<usize>, &mut App) + 'static,
    ) -> Self {
        self.on_selected = Some(Rc::new(callback));
        self
    }

    /// Replaces the items while keeping the query and searching again.
    pub fn set_items(&mut self, items: Vec<PickerItem>, cx: &mut Context<Self>) {
        self.items = Arc::new(Items::new(items));
        self.search(cx);
    }

    /// Updates the query field's accessible name.
    pub fn set_label(&mut self, label: impl Into<SharedString>, cx: &mut Context<Self>) {
        let label = label.into();
        if self.label.as_ref() == Some(&label) {
            return;
        }
        self.label = Some(label.clone());
        self.input
            .update(cx, |input, cx| input.set_label(label, cx));
        cx.notify();
    }

    /// Updates the query field's placeholder text.
    pub fn set_placeholder(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.initial_placeholder = None;
        self.input
            .update(cx, |input, cx| input.set_placeholder(text, cx));
    }

    /// Updates the message drawn and announced when nothing matches.
    pub fn set_empty_message(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.empty_message = message.into();
        self.update_status(cx);
        cx.notify();
    }

    fn update_status(&self, cx: &mut Context<Self>) {
        let status = (self.matches.is_empty() && !self.empty_message.is_empty())
            .then(|| self.empty_message.clone());
        self.input.update(cx, |input, cx| {
            input.set_accessible_status(status);
            cx.notify();
        });
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        self.pending = None;
        self.confirm_on_update = false;
        let query = self.input.read(cx).text();
        let query_length = query.len();
        let words = query_words(query);
        if words.is_empty() {
            let index = self
                .empty_selected
                .filter(|&i| i < self.items.entries.len())
                .unwrap_or(0);
            self.show(self.items.all(), index, ScrollStrategy::Center, cx);
            return;
        }
        let items = self.items.clone();
        self.pending = Some(cx.spawn(async move |this, cx| {
            let matches = cx
                .background_spawn(async move { items.search(&words) })
                .await;
            // The host may have closed while the search ran.
            this.update(cx, |this, cx| {
                this.pending = None;
                tracing::trace!(query_length, count = matches.len(), "items matched");
                this.show(matches, 0, ScrollStrategy::Nearest, cx);
                if std::mem::take(&mut this.confirm_on_update) {
                    this.confirm(cx);
                }
            })
            .ok();
        }));
    }

    fn show(
        &mut self,
        matches: Vec<Match>,
        selected: usize,
        strategy: ScrollStrategy,
        cx: &mut Context<Self>,
    ) {
        self.shown = self.items.clone();
        self.matches = Rc::new(matches);
        self.update_status(cx);
        self.select_with(selected, strategy, cx);
    }

    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        self.select_with(index, ScrollStrategy::Nearest, cx);
    }

    fn select_with(&mut self, index: usize, strategy: ScrollStrategy, cx: &mut Context<Self>) {
        self.selected = index;
        self.scroll.scroll_to_item(index, strategy);
        let item = self.matches.get(index).map(|row| row.index);
        if item != self.last_selected {
            self.last_selected = item;
            if let Some(callback) = &self.on_selected {
                callback(item, cx);
            }
        }
        cx.notify();
    }

    fn confirm(&self, cx: &mut Context<Self>) {
        if let Some(row) = self.matches.get(self.selected) {
            cx.emit(PickerEvent::Confirmed(row.index));
        }
    }

    fn render_rows(&self, window: &mut Window, cx: &mut Context<Self>) -> (AnyElement, usize) {
        let count = self.matches.len();
        let first = &self.matches[0];
        let row_height = row_item(first.index)
            .child(row_content(&self.shown.entries[first.index], first, None))
            .into_any_element()
            .layout_as_root(
                size(AvailableSpace::MaxContent, AvailableSpace::MinContent),
                window,
                cx,
            )
            .height;
        let limit = match self.max_height {
            Some(cap) => cap.max(Pixels::ZERO),
            None => {
                let rem = window.rem_size();
                let max_height =
                    (window.viewport_size().height - rem * 10.).max(Pixels::ZERO) * 0.95;
                ((rem * 24.).min(max_height) - rem * 0.5).max(Pixels::ZERO)
            }
        };
        let height = row_height * count as f32;
        let selected = self.selected;
        let listbox = self.listbox.clone();
        let items = self.shown.clone();
        let matches = self.matches.clone();
        let trailing = self
            .trailing
            .clone()
            .filter(|_| Arc::ptr_eq(&self.items, &items));
        let picker = cx.weak_entity();
        let rows = move |range: Range<usize>, window: &mut Window, cx: &mut App| {
            range
                .map(|position| {
                    let row = &matches[position];
                    let index = row.index;
                    let item = &items.entries[index];
                    let tail = trailing.as_ref().map(|render| render(index, window, cx));
                    let picker = picker.clone();
                    let shown = items.clone();
                    div()
                        .w_full()
                        .debug_selector(move || format!("PICKER-ROW-{position}"))
                        .child(
                            row_item(index)
                                .listbox_option(&listbox, position)
                                .aria_label(item.accessible_name())
                                .aria_selected(position == selected)
                                .on_click(move |_, cx| {
                                    // An old row can outlive its host or refer to replaced items.
                                    picker
                                        .update(cx, |this, cx| {
                                            if Arc::ptr_eq(&this.items, &shown) {
                                                this.confirm_on_update = false;
                                                cx.emit(PickerEvent::Confirmed(index));
                                            }
                                        })
                                        .ok();
                                })
                                .child(row_content(item, row, tail)),
                        )
                        .into_any_element()
                })
                .collect::<Vec<_>>()
        };
        if height <= limit {
            (
                v_flex()
                    .w_full()
                    .children(rows(0..count, window, cx))
                    .into_any_element(),
                count,
            )
        } else {
            let list = ScrollList::new("picker-list", count, &self.scroll, rows)
                .w_full()
                .h(limit)
                .into_any_element();
            (list, ((limit / row_height).floor() as usize).max(1))
        }
    }
}

fn row_item(index: usize) -> ListItem {
    ListItem::new(("picker-row", index))
        .inset(true)
        .spacing(ListItemSpacing::Sparse)
}

fn row_content(item: &PickerItem, row: &Match, trailing: Option<AnyElement>) -> gpui::Div {
    let label = Label::new(item.label.clone())
        .highlight_ranges(row.marks.clone())
        .truncate();
    let main = match &item.detail {
        Some(detail) => h_flex()
            .flex_1()
            .min_w_0()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .min_w_0()
                    .max_w(relative(0.7))
                    .flex_shrink_0()
                    .child(label),
            )
            .child(
                div()
                    .min_w_0()
                    .child(Label::caption(detail.clone()).truncate_start()),
            ),
        None => div().min_w_0().child(label),
    };
    h_flex()
        .w_full()
        .py_px()
        .justify_between()
        .gap_2()
        .child(main)
        .children(trailing.map(|tail| h_flex().flex_shrink_0().gap_2().child(tail)))
}

impl EventEmitter<PickerEvent> for Picker {}

impl Focusable for Picker {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Render for Picker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.matches.len();
        // Drawn and virtual options register fresh node ids on each prepaint.
        self.listbox.set_options(
            self.matches
                .iter()
                .map(|row| (row.index, self.shown.entries[row.index].accessible_name()))
                .collect(),
            self.matches.get(self.selected).map(|row| row.index),
        );
        let body = div().id("picker-results").role(Role::ListBox).w_full();
        let body = match &self.label {
            Some(label) => body.aria_label(label.clone()),
            None => body,
        };
        let (body, page) = if count == 0 && !self.empty_message.is_empty() {
            (
                body.child(List::new().empty_message(self.empty_message.clone())),
                1,
            )
        } else if count == 0 {
            (body, 1)
        } else {
            let (rows, page) = self.render_rows(window, cx);
            (body.py_1().child(rows), page)
        };
        v_flex()
            .w_full()
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| {
                this.select((this.selected + 1) % this.matches.len().max(1), cx)
            }))
            .on_action(cx.listener(|this, _: &SelectPrevious, _, cx| {
                let last = this.matches.len().saturating_sub(1);
                this.select(this.selected.checked_sub(1).unwrap_or(last), cx)
            }))
            .on_action(cx.listener(move |this, _: &PageDown, _, cx| {
                let last = this.matches.len().saturating_sub(1);
                this.select((this.selected + page).min(last), cx)
            }))
            .on_action(cx.listener(move |this, _: &PageUp, _, cx| {
                this.select(this.selected.saturating_sub(page), cx)
            }))
            // Resolve option identities before the input publishes its reference.
            .with_dynamic_prepaint_order(|_, _| [2, 0, 1].into_iter().collect())
            .child(
                h_flex().flex_none().p(Space::S8.rems(cx)).child(
                    TextField::frame(self.input.focus_handle(cx).is_focused(window), cx)
                        .child(self.input.clone()),
                ),
            )
            .child(Divider::horizontal())
            .child(self.listbox.element(body))
    }
}
