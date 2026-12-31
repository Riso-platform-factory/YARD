use crate::{Label, Space, TextColor, h_flex, v_flex};
use gpui::StatefulInteractiveElement;
use gpui::{
    AnyElement, AnyView, App, AvailableSpace, Bounds, Context, Display, Div, Element, ElementId,
    FlexWrap, FocusHandle, GlobalElementId, InspectorElementId, InteractiveElement, IntoElement,
    LayoutId, ParentElement, Pixels, Render, RenderOnce, ScrollHandle, SharedString, Size,
    Stateful, Style, StyleRefinement, Styled, Window, rems, size,
};
use std::{cell::RefCell, rc::Rc};

/// A bounded, start-aligned column for related content.
#[derive(IntoElement)]
pub struct Card(Div);

impl Card {
    pub fn new() -> Self {
        Self(v_flex().self_start().w_full().max_w(rems(36.)))
    }

    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.0.interactivity().element_id = Some(id.into());
        self
    }

    pub fn debug_selector(mut self, selector: impl FnOnce() -> String) -> Self {
        self.0 = self.0.debug_selector(selector);
        self
    }
}

impl Default for Card {
    fn default() -> Self {
        Self::new()
    }
}

impl ParentElement for Card {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.0.extend(elements);
    }
}

impl Styled for Card {
    fn style(&mut self) -> &mut StyleRefinement {
        self.0.style()
    }
}

impl RenderOnce for Card {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        tracing::trace!("rendering card");
        self.0.p(Space::S16.rems(cx)).gap(Space::S12.rems(cx))
    }
}

type CardTitle = Rc<dyn Fn(&App) -> SharedString>;

/// The scrollable region for a card with keyboard focus targets.
pub struct CardScroll {
    card: AnyView,
    title: Option<CardTitle>,
    reveal: ScrollReveal,
}

impl CardScroll {
    pub fn new(card: impl Into<AnyView>) -> Self {
        Self {
            card: card.into(),
            title: None,
            reveal: ScrollReveal::default(),
        }
    }

    /// Supply the title of the card for its shell landmark and tabs.
    pub fn with_title(mut self, title: impl Fn(&App) -> SharedString + 'static) -> Self {
        self.title = Some(Rc::new(title));
        self
    }

    pub fn title(&self, cx: &App) -> SharedString {
        self.title
            .as_ref()
            .map(|title| title(cx))
            .unwrap_or_default()
    }

    /// Mark the bounds to reveal when keyboard focus enters this control.
    pub fn focus_target(control: impl IntoElement) -> impl IntoElement {
        FocusTarget {
            child: control.into_any_element(),
            kind: Reveal::Control,
        }
    }

    /// Reveal the whole group if it fits, otherwise reveal its focused control.
    pub fn reveal_group(group: impl IntoElement) -> impl IntoElement {
        FocusTarget {
            child: group.into_any_element(),
            kind: Reveal::Group,
        }
    }
}

impl Render for CardScroll {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.reveal.scroll_region(
            v_flex()
                .id("card-scroll")
                .size_full()
                .child(v_flex().w_full().flex_none().child(self.card.clone())),
            RevealPolicy::Keyboard,
            window,
        )
    }
}

pub(crate) enum RevealPolicy {
    Keyboard,
    Modal,
}

#[derive(Clone, Default)]
pub(crate) struct ScrollReveal {
    scroll: ScrollHandle,
    state: Rc<RefCell<RevealState>>,
}

impl ui::ScrollableHandle for ScrollReveal {
    fn max_offset(&self) -> gpui::Point<Pixels> {
        self.scroll.max_offset()
    }

    fn offset(&self) -> gpui::Point<Pixels> {
        self.scroll.offset()
    }

    fn viewport(&self) -> Bounds<Pixels> {
        self.scroll.bounds()
    }

    fn set_offset(&self, offset: gpui::Point<Pixels>) {
        self.state.borrow_mut().manual_scroll();
        self.scroll.set_offset(offset);
    }

    fn drag_started(&self) {
        self.state.borrow_mut().manual_scroll();
    }
}

impl ScrollReveal {
    pub(crate) fn scroll_region(
        &self,
        content: Stateful<Div>,
        policy: RevealPolicy,
        window: &Window,
    ) -> impl IntoElement + use<> {
        let view = window.current_view();
        let state = self.state.clone();
        let mut content = content
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .on_scroll(move |_, window, cx| {
                // GPUI retains keyboard modality even for a wheel at a limit.
                let mut state = state.borrow_mut();
                state.pending_reveal = None;
                state.manual_focus = window.focused(cx);
                cx.notify(view);
            });
        content.style().restrict_scroll_to_axis = Some(true);
        RevealViewport {
            child: content.into_any_element(),
            scroll: self.scroll.clone(),
            state: self.state.clone(),
            policy,
        }
    }
}

#[derive(Default)]
struct RevealState {
    previous_focus: Option<FocusHandle>,
    previous_viewport: Size<Pixels>,
    pending_reveal: Option<PendingReveal>,
    manual_focus: Option<FocusHandle>,
}

impl RevealState {
    fn manual_scroll(&mut self) {
        self.pending_reveal = None;
        self.manual_focus = self.previous_focus.clone();
    }

    fn should_reveal(
        &mut self,
        policy: &RevealPolicy,
        bounds: Bounds<Pixels>,
        window: &Window,
        cx: &App,
    ) -> bool {
        let focus = window.focused(cx);
        let viewport = match policy {
            RevealPolicy::Keyboard => window.viewport_size(),
            RevealPolicy::Modal => bounds.size,
        };
        let retry = self
            .pending_reveal
            .as_ref()
            .is_some_and(|pending| pending.keyboard_only);
        if self.manual_focus != focus {
            self.manual_focus = None;
        }
        let resized = viewport != self.previous_viewport;
        // A modal can open with a field already focused, even from a click.
        let reveal = self.manual_focus.is_none()
            && ((window.last_input_was_keyboard()
                && (retry || focus != self.previous_focus || resized))
                || (matches!(policy, RevealPolicy::Modal) && resized));
        self.previous_focus = focus;
        self.previous_viewport = viewport;
        reveal
    }
}

#[derive(Clone, Copy)]
enum Reveal {
    Control,
    Group,
}

struct FocusTarget {
    child: AnyElement,
    kind: Reveal,
}

struct RevealTarget {
    bounds: Bounds<Pixels>,
    focus: FocusHandle,
    kind: Reveal,
}

struct PendingReveal {
    keyboard_only: bool,
    focus: FocusHandle,
    offset: gpui::Point<Pixels>,
}

type RevealTargets = Rc<RefCell<Vec<RevealTarget>>>;

#[derive(Default)]
struct RevealScope(Rc<RefCell<Option<RevealTargets>>>);
impl gpui::Global for RevealScope {}

struct RevealScopeGuard {
    scope: Rc<RefCell<Option<RevealTargets>>>,
    previous: Option<RevealTargets>,
}

impl RevealScopeGuard {
    fn enter(targets: RevealTargets, cx: &mut App) -> Self {
        let scope = cx.default_global::<RevealScope>().0.clone();
        let previous = scope.replace(Some(targets));
        Self { scope, previous }
    }
}

impl Drop for RevealScopeGuard {
    fn drop(&mut self) {
        self.scope.replace(self.previous.take());
    }
}

struct RevealViewport {
    child: AnyElement,
    scroll: ScrollHandle,
    policy: RevealPolicy,
    state: Rc<RefCell<RevealState>>,
}

impl Element for RevealViewport {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let layout = self.child.request_layout(window, cx);
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let reveal = self
            .state
            .borrow_mut()
            .should_reveal(&self.policy, bounds, window, cx);
        // Apply only a request validated against the real focused descendant in
        // the previous frame, before any content emits accessibility nodes.
        if let Some(pending) = self.state.borrow_mut().pending_reveal.take()
            && pending.focus.is_focused(window)
            && (!pending.keyboard_only || window.last_input_was_keyboard())
        {
            self.scroll.set_offset(pending.offset);
        }

        // Isolate this content's request from an earlier sibling's request,
        // which still belongs to our parent scroll region.
        let previous_autoscroll = window.take_autoscroll();
        let targets = RevealTargets::default();
        let content_focus = {
            let _scope = RevealScopeGuard::enter(targets.clone(), cx);
            self.child.prepaint(window, cx)
        };
        let autoscroll = window.take_autoscroll();
        if let Some(previous) = previous_autoscroll {
            window.request_autoscroll(previous);
        }
        // A descendant's caret request takes precedence even if its target is
        // already visible: revealing a taller focus wrapper would hide it.
        if reveal && autoscroll.is_none() {
            let targets = targets.borrow();
            let mut control = None;
            let mut group = None;
            for target in targets.iter() {
                if target.focus.is_focused(window) {
                    match target.kind {
                        Reveal::Control => control = Some(target),
                        Reveal::Group if target.bounds.size.height <= bounds.size.height => {
                            group = Some(target)
                        }
                        Reveal::Group => {}
                    }
                }
            }
            if let Some(target) = group.or(control) {
                let mut offset = self.scroll.offset();
                if target.bounds.top() < bounds.top()
                    || target.bounds.size.height > bounds.size.height
                {
                    offset.y += bounds.top() - target.bounds.top();
                } else if target.bounds.bottom() > bounds.bottom() {
                    offset.y += bounds.bottom() - target.bounds.bottom();
                }
                // Padding around a target can extend beyond the content. Do
                // not keep scheduling a reveal that the viewport must clamp.
                offset.y = offset.y.clamp(-self.scroll.max_offset().y, Pixels::ZERO);
                // The focus handle belongs to the actual descendant, not a
                // positional wrapper. Insertions and moves cannot alias it.
                // Revalidate after the next single prepaint as layout may have
                // changed again; never retry prepaint within this frame.
                if offset != self.scroll.offset() {
                    self.state.borrow_mut().pending_reveal = Some(PendingReveal {
                        keyboard_only: window.last_input_was_keyboard(),
                        focus: target.focus.clone(),
                        offset,
                    });
                    tracing::trace!(?offset, "scheduled focus reveal");
                    window.on_next_frame(|window, _| window.refresh());
                }
            }
        }
        if let Some(target) = autoscroll
            && let Some(focus) = content_focus
            && focus.is_focused(window)
        {
            let mut offset = self.scroll.offset();
            if target.top() < bounds.top() {
                offset.y += bounds.top() - target.top();
            } else if target.bottom() > bounds.bottom() {
                offset.y += bounds.bottom() - target.bottom();
            }
            offset.y = offset.y.clamp(-self.scroll.max_offset().y, Pixels::ZERO);
            if offset != self.scroll.offset() {
                self.state.borrow_mut().pending_reveal = Some(PendingReveal {
                    keyboard_only: false,
                    focus,
                    offset,
                });
                tracing::trace!(?offset, "scheduled autoscroll");
                window.on_next_frame(|window, _| window.refresh());
            }
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

impl Element for FocusTarget {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(focus) = self.child.prepaint(window, cx) else {
            return;
        };
        let targets = cx
            .try_global::<RevealScope>()
            .and_then(|scope| scope.0.borrow().clone());
        if let Some(targets) = targets {
            targets.borrow_mut().push(RevealTarget {
                bounds: match self.kind {
                    Reveal::Control => bounds.dilate(Space::S2.px(window, cx)),
                    Reveal::Group => bounds,
                },
                focus,
                kind: self.kind,
            });
            return;
        }
        match self.kind {
            Reveal::Control => window.request_autoscroll(bounds.dilate(Space::S2.px(window, cx))),
            // GPUI clips prepaint to the list viewport. Leave the child's request in place
            // when that viewport cannot contain the group.
            Reveal::Group if bounds.size.height <= window.content_mask().bounds.size.height => {
                window.request_autoscroll(bounds);
            }
            Reveal::Group => {}
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

/// A settings row with a label and a trailing control that can wrap.
#[derive(IntoElement)]
pub struct FormRow {
    label: SharedString,
    description: Option<SharedString>,
    control: AnyElement,
}

impl FormRow {
    pub fn new(label: impl Into<SharedString>, control: impl IntoElement) -> Self {
        Self {
            label: label.into(),
            description: None,
            control: control.into_any_element(),
        }
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }
}

impl RenderOnce for FormRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        tracing::trace!("rendering form row");
        h_flex()
            .w_full()
            .flex_wrap()
            .justify_between()
            .gap(Space::S4.rems(cx))
            .child(
                v_flex()
                    .min_w_0()
                    .max_w_full()
                    .gap(Space::S4.rems(cx))
                    .child(
                        h_flex()
                            .min_h(Space::S24.rems(cx))
                            .debug_selector(|| "form-row-label".into())
                            .child(Label::new(self.label)),
                    )
                    .children(self.description.map(Label::caption)),
            )
            .child(self.control)
    }
}

/// An intrinsic, wrapping group of related actions.
#[derive(IntoElement)]
pub struct ActionRow(Vec<AnyElement>);

impl ActionRow {
    pub fn new() -> Self {
        Self(Vec::new())
    }
}

impl Default for ActionRow {
    fn default() -> Self {
        Self::new()
    }
}

impl ParentElement for ActionRow {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.0.extend(elements);
    }
}

impl RenderOnce for ActionRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        tracing::trace!("rendering action row");
        ActionLayout {
            children: self.0,
            gap: Space::S8.rems(cx),
        }
    }
}

struct ActionLayout {
    children: Vec<AnyElement>,
    gap: gpui::Rems,
}

impl Element for ActionLayout {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let children: Vec<_> = self
            .children
            .iter_mut()
            .map(|child| child.request_layout(window, cx))
            .collect();
        let mut style = Style {
            display: Display::Flex,
            gap: size(self.gap.into(), self.gap.into()),
            align_items: Some(gpui::AlignItems::Center),
            ..Style::default()
        };
        // GPUI's block layout stretches auto-width children. Measure the
        // unwrapped row first so its preferred width is intrinsic in any host.
        let probe = window.request_layout(style.clone(), children.iter().copied(), cx);
        window.compute_layout(
            probe,
            size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
            cx,
        );
        style.size.width = window.layout_bounds(probe).size.width.into();
        style.max_size.width = gpui::relative(1.).into();
        style.flex_wrap = FlexWrap::Wrap;
        (window.request_layout(style, children, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        for child in &mut self.children {
            child.prepaint(window, cx);
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        for child in &mut self.children {
            child.paint(window, cx);
        }
    }
}

/// Inline feedback with quiet text by default and an optional semantic color.
#[derive(IntoElement)]
pub struct StatusLine {
    label: Label,
    text: SharedString,
    id: ElementId,
}

impl StatusLine {
    // Keep a live region at the same call site stable when its text changes.
    #[track_caller]
    pub fn new(text: impl Into<SharedString>) -> Self {
        let text = text.into();
        Self {
            label: Label::caption(text.clone()),
            text,
            id: SharedString::from(format!("status-line:{}", std::panic::Location::caller()))
                .into(),
        }
    }

    /// Give repeated status lines at one call site distinct, stable identities.
    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = id.into();
        self
    }

    pub fn color(mut self, color: TextColor) -> Self {
        self.label = self.label.color(color);
        self
    }
}

impl RenderOnce for StatusLine {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        tracing::trace!("rendering status line");
        crate::text::TextAccessibility {
            element: self.label.render(window, cx).into_element(),
            text: self.text,
            id: self.id,
            role: gpui::accesskit::Role::Status,
        }
    }
}
