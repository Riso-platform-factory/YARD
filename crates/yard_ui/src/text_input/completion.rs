//! Triggered plain-text suggestions shared by both text controls.
//! Like Zed completions, the field owns requests and selection, retains previous
//! results while a request runs, and cancels superseded work.

mod list;
use super::editing::Editing;
use crate::IconId;
use gpui::prelude::*;
use gpui::{
    accesskit::{Node, NodeId},
    *,
};
pub(crate) use list::{contains_point, popup};
use std::{cell::Cell, ops::Range, rc::Rc};

/// The trigger and the text between it and the caret, excluding the trigger.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletionQuery {
    pub trigger: char,
    pub text: String,
}

/// A suggestion with application-owned identity and optional row metadata.
#[derive(Clone, Debug)]
pub struct CompletionItem {
    pub id: SharedString,
    pub label: SharedString,
    pub detail: Option<SharedString>,
    pub icon: Option<IconId>,
    /// None inserts the trigger followed by the label.
    pub insert: Option<SharedString>,
}
impl CompletionItem {
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            detail: None,
            icon: None,
            insert: None,
        }
    }
    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }
    pub fn icon(mut self, icon: impl Into<IconId>) -> Self {
        self.icon = Some(icon.into());
        self
    }
    pub fn insert(mut self, text: impl Into<SharedString>) -> Self {
        self.insert = Some(text.into());
        self
    }
}
/// Immediate items or a cancellable asynchronous lookup.
pub enum CompletionResult {
    Ready(Vec<CompletionItem>),
    Pending(Task<Vec<CompletionItem>>),
}
/// Supplies ordered suggestions; callbacks never receive focus from the field.
pub trait CompletionProvider {
    fn triggers(&self) -> &[char];
    fn complete(&self, query: &CompletionQuery, cx: &mut App) -> CompletionResult;
    /// Called after the selected item was inserted successfully.
    fn accepted(&self, _: &CompletionItem, _: &mut App) {}
    /// Called on opening, count changes, and closing (None).
    fn shown(&self, _: Option<usize>, _: &mut App) {}
}
/// Case-insensitive substring matching, with prefix matches ordered first.
pub struct StaticCompletions {
    triggers: [char; 1],
    items: Vec<CompletionItem>,
}
impl StaticCompletions {
    pub fn new(trigger: char, items: Vec<CompletionItem>) -> Self {
        Self {
            triggers: [trigger],
            items,
        }
    }
}
impl CompletionProvider for StaticCompletions {
    fn triggers(&self) -> &[char] {
        &self.triggers
    }
    fn complete(&self, query: &CompletionQuery, _: &mut App) -> CompletionResult {
        let needle = query.text.to_lowercase();
        let mut items: Vec<_> = self
            .items
            .iter()
            .filter(|i| i.label.to_lowercase().contains(&needle))
            .cloned()
            .collect();
        items.sort_by_key(|i| !i.label.to_lowercase().starts_with(&needle));
        CompletionResult::Ready(items)
    }
}

actions!(text_completion, [Previous, Next, Accept, Complete, Close]);
pub(crate) fn bind_keys(cx: &mut App) {
    let bindings: [(&str, Box<dyn Action>); 5] = [
        ("up", Box::new(Previous)),
        ("down", Box::new(Next)),
        ("enter", Box::new(Accept)),
        ("tab", Box::new(Complete)),
        ("escape", Box::new(Close)),
    ];
    yard_keymap::register_bindings(
        cx,
        bindings
            .into_iter()
            .chain(
                cfg!(target_os = "macos")
                    .then(|| -> [(&str, Box<dyn Action>); 2] {
                        [("ctrl-p", Box::new(Previous)), ("ctrl-n", Box::new(Next))]
                    })
                    .into_iter()
                    .flatten(),
            )
            .map(|(key, action)| {
                yard_keymap::BindingSpec::new(
                    key,
                    action,
                    Some("TextCompletion"),
                    yard_keymap::BindingSource::Ui,
                )
            })
            .collect(),
    );
    yard_keymap::register_bindings(
        cx,
        vec![yard_keymap::BindingSpec::new(
            "escape",
            Box::new(Close),
            Some("TextCompletionPending"),
            yard_keymap::BindingSource::Ui,
        )],
    );
}

#[derive(Default)]
pub(crate) struct State {
    pub provider: Option<Rc<dyn CompletionProvider>>,
    query: Option<(usize, CompletionQuery)>,
    suppressed: Option<(usize, char)>,
    pub scroll: ScrollHandle,
    pub width_cache: std::cell::RefCell<Option<(Pixels, theme::UiDensity, Font, Pixels)>>,
    accepting: bool,
    pub whitespace_input: bool,
    window_id: Option<WindowId>,
    lifecycle: Vec<Subscription>,
    pub surface_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub items: Vec<CompletionItem>,
    selected: usize,
    pending: Option<Task<()>>,
    generation: u64,
    span: Option<tracing::Span>,
    pub anchor: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub visible: Rc<Cell<bool>>,
    warned_limit: bool,
    #[cfg(any(test, feature = "test-support"))]
    pub chars_scanned: usize,
}

pub(crate) trait Host: Sized + 'static {
    fn completion(&mut self) -> &mut State;
    fn completion_state(&self) -> &State;
    fn completion_editing(&self) -> &Editing;
    fn completion_enabled(&self) -> bool;
    fn completion_fallback(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>);
    fn completion_insert(
        &mut self,
        range: Range<usize>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool;
}

impl State {
    pub fn new(window_id: WindowId) -> Self {
        Self {
            window_id: Some(window_id),
            ..Default::default()
        }
    }
    pub fn subscribe<H: Host>(host: &mut H, cx: &mut Context<H>) {
        let state = host.completion();
        if state.provider.is_none() {
            state.lifecycle.clear();
            return;
        }
        if !state.lifecycle.is_empty() {
            return;
        }
        let window_id = state.window_id.unwrap();
        let view = cx.weak_entity();
        let closed = cx.on_window_closed(move |cx, id| {
            if id == window_id {
                // Fails only when the view or window has gone.
                view.update(cx, |this, cx| this.completion().close("blur", cx))
                    .ok();
            }
        });
        let release = cx.on_release(|this, cx| this.completion().close("blur", cx));
        host.completion().lifecycle = vec![closed, release];
    }
    pub fn composition_replaces(&mut self, range: &Range<usize>) {
        if self
            .suppressed
            .is_some_and(|(start, _)| range.contains(&start))
        {
            self.suppressed = None;
        }
    }
    pub fn open(&self) -> bool {
        !self.items.is_empty()
    }
    pub fn pending(&self) -> bool {
        self.pending.is_some()
    }
    pub fn interactive(&self) -> bool {
        self.open() && self.visible.get() && self.surface_bounds.get().is_some()
    }
    pub fn start(&self) -> Option<usize> {
        self.query.as_ref().map(|q| q.0)
    }
    fn cancel_pending(&mut self, reason: &'static str) {
        let span = self.span.clone();
        let _entered = span.as_ref().map(|s| s.enter());
        if self.pending.take().is_some() {
            tracing::debug!(reason, "text-completion stale pending dropped");
        }
        self.generation += 1;
    }
    pub fn close(&mut self, reason: &'static str, cx: &mut App) {
        let span = self.span.take();
        let _entered = span.as_ref().map(|s| s.enter());
        self.surface_bounds.set(None);
        self.visible.set(false);
        self.anchor.set(None);
        self.cancel_pending(reason);
        if span.is_some() {
            tracing::debug!(reason, "text-completion-close");
        }
        if self.open() {
            self.items.clear();
            if let Some(provider) = &self.provider {
                provider.shown(None, cx);
            }
        }
        self.query = None;
    }
    pub fn reset(&mut self, cx: &mut App) {
        self.close("set-text", cx);
        self.suppressed = None;
    }
    pub fn clear_suppression(&mut self) {
        self.suppressed = None;
    }
    pub fn dismiss(&mut self, reason: &'static str, cx: &mut App) {
        self.suppressed = self
            .query
            .as_ref()
            .map(|(start, query)| (*start, query.trigger));
        self.close(reason, cx);
    }
    fn receive(&mut self, items: Vec<CompletionItem>, cx: &mut App) {
        if items.is_empty() {
            tracing::trace!(count = 0, "text-completion query");
            self.close("empty", cx);
            return;
        }
        if self.span.is_none() {
            let trigger = self.query.as_ref().unwrap().1.trigger.to_string();
            self.span = Some(tracing::info_span!(
                parent: None, "text-completion",
                trigger = trigger.as_str()
            ));
        }
        let _entered = self.span.as_ref().unwrap().enter();
        tracing::debug!(count = items.len(), "text-completion-items");
        tracing::trace!(count = items.len(), "text-completion query");
        if self.items.len() != items.len() {
            self.provider.as_ref().unwrap().shown(Some(items.len()), cx);
        }
        *self.width_cache.borrow_mut() = None;
        self.scroll.set_offset(Point::default());
        self.items = items;
        self.selected = 0;
    }
    pub fn sync<H: Host>(host: &mut H, edited: bool, cx: &mut Context<H>) {
        if host.completion_state().provider.is_none() {
            return;
        }
        State::subscribe(host, cx);
        if host.completion_state().accepting {
            return;
        }
        let editing = host.completion_editing();
        let composing = editing.marked().is_some();
        let selection = editing.selection();
        let cursor = editing.cursor();
        let text = editing.text();
        let state = host.completion_state();
        let Some(provider) = state.provider.clone() else {
            return;
        };
        let mut candidate = None;
        let mut unchecked_trigger = None;
        #[cfg(any(test, feature = "test-support"))]
        let mut scanned = 0;
        let mut long = false;
        let mut whitespace = false;
        for (count, (offset, ch)) in text[..cursor].char_indices().rev().enumerate() {
            #[cfg(any(test, feature = "test-support"))]
            {
                scanned += 1;
            }
            // The next backward step validates the preceding trigger without
            // reading its look-behind twice. Step 258 is only that look-behind.
            if let Some(trigger) = unchecked_trigger.take()
                && (ch.is_whitespace() || "([{".contains(ch))
            {
                candidate = Some(trigger);
                break;
            }
            if count > 256 {
                long = true;
                break;
            }
            if ch.is_whitespace() {
                whitespace = true;
                break;
            }
            if provider.triggers().contains(&ch) {
                let trigger = (offset, ch, offset + ch.len_utf8());
                if offset == 0 {
                    candidate = Some(trigger);
                    break;
                }
                unchecked_trigger = Some(trigger);
            }
            if count == 256 && unchecked_trigger.is_none() {
                long = true;
                break;
            }
        }
        let suppressed = state.suppressed.filter(|(start, trigger)| {
            candidate.is_some_and(|(offset, ch, _)| offset == *start && ch == *trigger)
        });
        let same = candidate.is_some_and(|(offset, trigger, start)| {
            state.query.as_ref().is_some_and(|(old, q)| {
                *old == offset && q.trigger == trigger && q.text == text[start..cursor]
            })
        });
        let reason = if composing {
            "composition"
        } else if !host.completion_enabled() {
            "blur"
        } else if !selection.is_empty() {
            "left"
        } else if long {
            "long"
        } else if edited && state.whitespace_input && whitespace && state.query.is_some() {
            "whitespace"
        } else {
            "left"
        };
        let candidate = candidate
            .filter(|_| {
                selection.is_empty()
                    && !composing
                    && host.completion_enabled()
                    && (edited || state.query.is_some())
            })
            .map(|(offset, trigger, start)| {
                (
                    offset,
                    CompletionQuery {
                        trigger,
                        text: if same {
                            String::new()
                        } else {
                            text[start..cursor].to_owned()
                        },
                    },
                )
            });
        let state = host.completion();
        #[cfg(any(test, feature = "test-support"))]
        {
            state.chars_scanned = state.chars_scanned.saturating_add(scanned);
        }
        state.whitespace_input = false;
        state.suppressed = suppressed;
        if candidate.is_none() {
            state.close(reason, cx);
            return;
        }
        let candidate = candidate.unwrap();
        if state.suppressed == Some((candidate.0, candidate.1.trigger)) || same {
            return;
        }
        if state
            .query
            .as_ref()
            .is_some_and(|(start, q)| *start != candidate.0 || q.trigger != candidate.1.trigger)
        {
            state.close("left", cx);
        }
        state.cancel_pending("query");
        state.query = Some(candidate);
        let generation = state.generation;
        let result = provider.complete(&state.query.as_ref().unwrap().1, cx);
        match result {
            CompletionResult::Ready(items) => host.completion().receive(items, cx),
            CompletionResult::Pending(task) => {
                {
                    let span = host.completion_state().span.clone();
                    let _entered = span.as_ref().map(|s| s.enter());
                    tracing::trace!(
                        count = host.completion_state().items.len(),
                        "text-completion query"
                    );
                }
                let span = host
                    .completion_state()
                    .span
                    .clone()
                    .unwrap_or_else(tracing::Span::none);
                use tracing::Instrument;
                let task = cx.spawn(async move |this, cx| {
                    async move {
                        let result = task.fallible().await;
                        // Fails only when the view or window has gone.
                        this.update(cx, |this, cx| {
                            let reason = if this.completion_editing().marked().is_some() {
                                Some("composition")
                            } else if !this.completion_editing().selection().is_empty() {
                                Some("left")
                            } else if !this.completion_enabled() {
                                Some("blur")
                            } else {
                                None
                            };
                            let state = this.completion();
                            if state.generation != generation || reason.is_some() {
                                tracing::debug!(
                                    reason = reason.unwrap_or("query"),
                                    "text-completion stale pending dropped"
                                );
                                if state.generation == generation {
                                    state.pending = None;
                                }
                                return;
                            }
                            state.pending = None;
                            let items = result.unwrap_or_else(|| {
                                tracing::warn!("text-completion pending task failed");
                                log::warn!("text-completion pending task failed");
                                Vec::new()
                            });
                            state.receive(items, cx);
                            cx.notify();
                        })
                        .ok();
                    }
                    .instrument(span)
                    .await
                });
                // The task stays owned by the field, so a new query cancels it.
                host.completion().pending = Some(task);
            }
        }
    }
    pub fn navigate<H: Host>(host: &mut H, delta: isize, cx: &mut Context<H>) {
        if !host.completion_enabled() || host.completion_editing().marked().is_some() {
            return;
        }
        let state = host.completion();
        if !state.interactive() {
            return;
        }
        state.selected =
            (state.selected as isize + delta).rem_euclid(state.items.len() as isize) as usize;
        state.scroll.scroll_to_item(state.selected);
        cx.notify();
    }
    pub fn accept<H: Host>(
        host: &mut H,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<H>,
    ) {
        if !host.completion_enabled()
            || host.completion_editing().marked().is_some()
            || !host.completion_editing().selection().is_empty()
            || !host.completion_state().interactive()
        {
            return;
        }
        let state = host.completion();
        let index = index.unwrap_or(state.selected);
        let Some(item) = state.items.get(index).cloned() else {
            return;
        };
        let (start, query) = state.query.clone().unwrap();
        let provider = state.provider.clone().unwrap();
        let span = state.span.clone();
        let cursor = host.completion_editing().cursor();
        let mut insert = item
            .insert
            .as_ref()
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("{}{}", query.trigger, item.label));
        if !host.completion_editing().text()[cursor..]
            .chars()
            .next()
            .is_some_and(char::is_whitespace)
        {
            insert.push(' ');
        }
        host.completion().accepting = true;
        let inserted = host.completion_insert(start..cursor, &insert, window, cx);
        host.completion().accepting = false;
        if inserted {
            {
                let _entered = span.as_ref().map(|s| s.enter());
                tracing::debug!(index, "text-completion-accept");
            }
            host.completion().close("accept", cx);
            State::sync(host, false, cx);
            provider.accepted(&item, cx);
        } else {
            let _entered = span.as_ref().map(|s| s.enter());
            tracing::warn!("text-completion insertion exceeds maximum length");
            if !host.completion().warned_limit {
                log::warn!("text-completion insertion exceeds maximum length");
                host.completion().warned_limit = true;
            }
        }
        cx.notify();
    }
    /// Emit the controlled list and options in this very update. The controls
    /// relation must never point at a node absent from the update.
    pub fn accessibility(&self, id: NodeId, node: &mut Node) -> Vec<(NodeId, Node)> {
        if !self.open() || !self.visible.get() {
            return Vec::new();
        }
        let list_id = crate::a11y_producer::synthetic(id, "completion-list");
        let mut list = Node::new(Role::ListBox);
        list.set_size_of_set(self.items.len());
        let mut nodes = Vec::new();
        let mut children = Vec::new();
        for (index, item) in self.items.iter().enumerate() {
            let option_id = crate::a11y_producer::synthetic(list_id, (index, item.id.as_str()));
            let mut option = Node::new(Role::ListBoxOption);
            option.set_label(item.label.as_str());
            if let Some(detail) = &item.detail {
                option.set_description(detail.as_str());
            }
            option.set_position_in_set(index);
            option.set_size_of_set(self.items.len());
            option.set_selected(index == self.selected);
            if index == self.selected {
                node.set_active_descendant(option_id);
            }
            children.push(option_id);
            nodes.push((option_id, option));
        }
        list.set_children(children);
        node.set_controls(vec![list_id]);
        node.set_expanded(true);
        // Keep the list reachable from the field without placing options in
        // the field's text-run children.
        let mut children = node.children().to_vec();
        children.push(list_id);
        node.set_children(children);
        nodes.push((list_id, list));
        nodes
    }
}

pub(crate) fn listeners<H: Host>(element: Stateful<Div>, cx: &mut Context<H>) -> Stateful<Div> {
    element
        .on_action(cx.listener(|this, _: &Next, window, cx| {
            if this.completion_state().interactive() && this.completion_editing().marked().is_none()
            {
                State::navigate(this, 1, cx);
            } else {
                this.completion_fallback("down", window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &Previous, window, cx| {
            if this.completion_state().interactive() && this.completion_editing().marked().is_none()
            {
                State::navigate(this, -1, cx);
            } else {
                this.completion_fallback("up", window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &Accept, window, cx| {
            if this.completion_state().interactive() && this.completion_editing().marked().is_none()
            {
                State::accept(this, None, window, cx);
            } else {
                this.completion_fallback("enter", window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &Complete, window, cx| {
            if this.completion_state().interactive() && this.completion_editing().marked().is_none()
            {
                State::accept(this, None, window, cx);
            } else {
                window.focus_next(cx);
            }
        }))
        .on_action(cx.listener(|this, _: &Close, _, cx| {
            if this.completion_state().interactive() && this.completion_editing().marked().is_none()
            {
                this.completion().dismiss("escape", cx);
                cx.notify();
            } else {
                if this.completion_state().pending() && this.completion_editing().marked().is_none()
                {
                    this.completion().dismiss("escape", cx);
                    cx.notify();
                }
                cx.propagate();
            }
        }))
}

/// The editing context remains available below rebindable completion actions.
/// Keep the unwrapped element when no provider is installed, including its
/// accessibility metadata and identity.
pub enum FieldContext<E> {
    Plain(E),
    Nested(Div),
}
pub enum FieldContextState<A, B> {
    Plain(A),
    Nested(B),
}
pub(crate) fn field_context<E: IntoElement>(
    element: E,
    context: &'static str,
    enabled: bool,
) -> FieldContext<E::Element> {
    if enabled {
        FieldContext::Nested(div().w_full().key_context(context).child(element))
    } else {
        FieldContext::Plain(element.into_element())
    }
}
impl<E: Element> Element for FieldContext<E> {
    type RequestLayoutState =
        FieldContextState<E::RequestLayoutState, <Div as Element>::RequestLayoutState>;
    type PrepaintState = FieldContextState<E::PrepaintState, <Div as Element>::PrepaintState>;
    fn id(&self) -> Option<ElementId> {
        match self {
            Self::Plain(element) => element.id(),
            Self::Nested(element) => element.id(),
        }
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        match self {
            Self::Plain(element) => element.source_location(),
            Self::Nested(element) => element.source_location(),
        }
    }
    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        match self {
            Self::Plain(element) => {
                let (id, state) = element.request_layout(id, inspector, window, cx);
                (id, FieldContextState::Plain(state))
            }
            Self::Nested(element) => {
                let (id, state) = element.request_layout(id, inspector, window, cx);
                (id, FieldContextState::Nested(state))
            }
        }
    }
    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        match (self, layout) {
            (Self::Plain(element), FieldContextState::Plain(layout)) => FieldContextState::Plain(
                element.prepaint(id, inspector, bounds, layout, window, cx),
            ),
            (Self::Nested(element), FieldContextState::Nested(layout)) => {
                FieldContextState::Nested(
                    element.prepaint(id, inspector, bounds, layout, window, cx),
                )
            }
            _ => unreachable!("field context layout variant"),
        }
    }
    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        state: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        match (self, layout, state) {
            (
                Self::Plain(element),
                FieldContextState::Plain(layout),
                FieldContextState::Plain(state),
            ) => element.paint(id, inspector, bounds, layout, state, window, cx),
            (
                Self::Nested(element),
                FieldContextState::Nested(layout),
                FieldContextState::Nested(state),
            ) => element.paint(id, inspector, bounds, layout, state, window, cx),
            _ => unreachable!("field context paint variant"),
        }
    }
    fn a11y_role(&self) -> Option<gpui::accesskit::Role> {
        match self {
            Self::Plain(element) => element.a11y_role(),
            Self::Nested(element) => element.a11y_role(),
        }
    }
    fn write_a11y_info(&self, node: &mut Node) {
        match self {
            Self::Plain(element) => element.write_a11y_info(node),
            Self::Nested(element) => element.write_a11y_info(node),
        }
    }
    fn a11y_synthetic_children(
        &mut self,
        state: &mut Self::PrepaintState,
        builder: &mut A11ySubtreeBuilder,
    ) {
        match (self, state) {
            (Self::Plain(element), FieldContextState::Plain(state)) => {
                element.a11y_synthetic_children(state, builder)
            }
            (Self::Nested(element), FieldContextState::Nested(state)) => {
                element.a11y_synthetic_children(state, builder)
            }
            _ => unreachable!("field context accessibility variant"),
        }
    }
}
