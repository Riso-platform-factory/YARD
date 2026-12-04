use crate::{Label, Space, TextColor, h_flex, v_flex};
use gpui::{
    AnyElement, AnyView, App, AvailableSpace, Bounds, Context, Display, Div, Element, ElementId,
    FlexWrap, FocusHandle, GlobalElementId, InspectorElementId, InteractiveElement, IntoElement,
    LayoutId, ListAlignment, ListState, ParentElement, Pixels, Render, RenderOnce, SharedString,
    Size, Style, StyleRefinement, Styled, Window, list, rems, size,
};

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

/// The scrollable region for a card with keyboard focus targets.
pub struct CardScroll {
    card: AnyView,
    scroll: ListState,
    previous_focus: Option<FocusHandle>,
    previous_viewport: Size<Pixels>,
}

impl CardScroll {
    pub fn new(card: impl Into<AnyView>) -> Self {
        Self {
            card: card.into(),
            scroll: ListState::new(1, ListAlignment::Top, Pixels::ZERO),
            previous_focus: None,
            previous_viewport: Size::default(),
        }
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = window.focused(cx);
        let viewport = window.viewport_size();
        // Wheel scrolling can move a focused control out of view until focus changes again.
        let reveal = window.last_input_was_keyboard()
            && (focus != self.previous_focus || viewport != self.previous_viewport);
        self.previous_focus = focus;
        self.previous_viewport = viewport;
        let card = self.card.clone();
        v_flex().relative().size_full().child(
            list(self.scroll.clone(), move |_, _, _| {
                v_flex()
                    .w_full()
                    .child(card.clone())
                    .on_children_prepainted(move |_, window, _| {
                        if !reveal {
                            window.take_autoscroll();
                        }
                    })
                    .into_any_element()
            })
            .absolute()
            .inset_0(),
        )
    }
}

enum Reveal {
    Control,
    Group,
}

struct FocusTarget {
    child: AnyElement,
    kind: Reveal,
}

impl IntoElement for FocusTarget {
    type Element = Self;

    fn into_element(self) -> Self {
        self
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
        if self.child.prepaint(window, cx).is_none() {
            return;
        }
        // TODO(card-scroll-a11y): a focus reveal prepaints the card twice in one frame, and GPUI does not roll back accessibility nodes (YARD#32). Fix in GPUI transact or resolve the offset first.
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

impl IntoElement for ActionLayout {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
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
pub struct StatusLine(Label);

impl StatusLine {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self(Label::caption(text))
    }

    pub fn color(mut self, color: TextColor) -> Self {
        self.0 = self.0.color(color);
        self
    }
}

impl RenderOnce for StatusLine {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        tracing::trace!("rendering status line");
        self.0
    }
}
