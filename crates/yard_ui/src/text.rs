//! Wraps Zed's `ui` and `theme` crates at revision
//! ddb90e5e89d346f21847281727e1644b8bb2cc37, licensed GPL-3.0-or-later.
//! Copyright Zed Industries, Inc.

use gpui::{
    App, Element, HighlightStyle, Hsla, IntoElement, ParentElement, Pixels, Rems, RenderOnce,
    SharedString, Styled, StyledText, TruncateFrom, UnderlineStyle, Window, px, rems,
};
use std::ops::Range;
use theme::ActiveTheme;
use ui::LabelCommon;

mod truncate;

#[cfg(any(debug_assertions, feature = "test-support"))]
mod debug;
#[cfg(any(debug_assertions, feature = "test-support"))]
pub use debug::{DebugTextA11yNode, debug_text_a11y_nodes};

/// Insertion caret stroke width, shared by both editors at every UI font size.
pub(crate) const CARET_WIDTH: Pixels = px(2.); // ui-rules: text caret, 2 px as Zed's editor

pub(crate) fn editor_text<E: Styled>(editor: E, font_size: Pixels, line_height: Pixels) -> E {
    editor
        .text_size(font_size) // ui-rules: editor typography supports the UI role and caller-supplied editor styles
        .line_height(line_height)
}

/// The size of a [`Label`], in rems.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LabelSize {
    Large,
    #[default]
    Default,
    Small,
    XSmall,
}

impl LabelSize {
    pub fn rems(self) -> Rems {
        match self {
            Self::Large => rems(1.),
            Self::Default => rems(0.875),
            Self::Small => rems(0.75),
            Self::XSmall => rems(0.625),
        }
    }

    fn zed(self) -> ui::LabelSize {
        match self {
            Self::Large => ui::LabelSize::Large,
            Self::Default => ui::LabelSize::Default,
            Self::Small => ui::LabelSize::Small,
            Self::XSmall => ui::LabelSize::XSmall,
        }
    }
}

/// The size of a [`Headline`], in rems.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HeadlineSize {
    XSmall,
    Small,
    #[default]
    Medium,
    Large,
    XLarge,
}

impl HeadlineSize {
    pub fn rems(self) -> Rems {
        match self {
            Self::XSmall => rems(0.88),
            Self::Small => rems(1.),
            Self::Medium => rems(1.125),
            Self::Large => rems(1.27),
            Self::XLarge => rems(1.43),
        }
    }

    fn zed(self) -> ui::HeadlineSize {
        match self {
            Self::XSmall => ui::HeadlineSize::XSmall,
            Self::Small => ui::HeadlineSize::Small,
            Self::Medium => ui::HeadlineSize::Medium,
            Self::Large => ui::HeadlineSize::Large,
            Self::XLarge => ui::HeadlineSize::XLarge,
        }
    }
}

/// Semantic text and status colors from the active theme.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextColor {
    #[default]
    Default,
    Muted,
    Accent,
    Disabled,
    Placeholder,
    Error,
    Warning,
    Success,
}

impl TextColor {
    pub fn hsla(self, cx: &App) -> Hsla {
        match self {
            Self::Default => cx.theme().colors().text,
            Self::Muted => cx.theme().colors().text_muted,
            Self::Accent => cx.theme().colors().text_accent,
            Self::Disabled => cx.theme().colors().text_disabled,
            Self::Placeholder => cx.theme().colors().text_placeholder,
            Self::Error => cx.theme().status().error,
            Self::Warning => cx.theme().status().warning,
            Self::Success => cx.theme().status().success,
        }
    }

    fn zed(self) -> ui::Color {
        match self {
            Self::Default => ui::Color::Default,
            Self::Muted => ui::Color::Muted,
            Self::Accent => ui::Color::Accent,
            Self::Disabled => ui::Color::Disabled,
            Self::Placeholder => ui::Color::Placeholder,
            Self::Error => ui::Color::Error,
            Self::Warning => ui::Color::Warning,
            Self::Success => ui::Color::Success,
        }
    }
}

/// A text label in Zed's sizes and colors.
#[derive(IntoElement)]
pub struct Label {
    text: SharedString,
    size: LabelSize,
    color: TextColor,
    truncate: Option<TruncateFrom>,
    underline: Option<Range<usize>>,
    id: Option<gpui::ElementId>,
}

impl Label {
    /// Secondary text at the caption size.
    pub fn caption(text: impl Into<SharedString>) -> Self {
        Self::new(text)
            .size(LabelSize::Small)
            .color(TextColor::Muted)
    }

    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            size: LabelSize::default(),
            color: TextColor::default(),
            truncate: None,
            underline: None,
            id: None,
        }
    }

    pub fn id(mut self, id: impl std::hash::Hash) -> Self {
        use std::hash::Hasher;
        let mut hash = std::hash::DefaultHasher::new();
        id.hash(&mut hash);
        self.id = Some(hash.finish().into());
        self
    }

    /// Cuts the end of an overflowing line. The last truncation method wins.
    pub fn truncate(mut self) -> Self {
        self.truncate = Some(TruncateFrom::End);
        self
    }

    /// Cuts the start of an overflowing line, keeping the end of a path visible.
    pub fn truncate_start(mut self) -> Self {
        self.truncate = Some(TruncateFrom::Start);
        self
    }

    /// Cuts the middle of an overflowing line, keeping both ends visible.
    pub fn truncate_middle(mut self) -> Self {
        self.truncate = Some(TruncateFrom::Middle);
        self
    }

    /// Underlines a UTF-8 range using the label's text color.
    pub fn underline_range(mut self, range: Option<Range<usize>>) -> Self {
        self.underline = range.filter(|range| self.text.get(range.clone()).is_some());
        self
    }

    pub fn size(mut self, size: LabelSize) -> Self {
        self.size = size;
        self
    }

    pub fn color(mut self, color: TextColor) -> Self {
        self.color = color;
        self
    }
}

impl RenderOnce for Label {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = if let Some(roles) = crate::colors::overlay_palette(cx) {
            let roles = crate::forced_colors::SystemPalette::from(roles);
            let inherited = window.text_style().color;
            ui::Color::Custom(if self.color == TextColor::Disabled {
                roles.gray_text.into()
            } else if [
                roles.button_text,
                roles.highlight_text,
                roles.gray_text,
                roles.hotlight,
            ]
            .into_iter()
            .any(|role| inherited == role.into())
            {
                inherited
            } else if self.color == TextColor::Accent {
                roles.hotlight.into()
            } else {
                roles.window_text.into()
            })
        } else {
            self.color.zed()
        };
        tracing::trace!(size = ?self.size, color = ?self.color, "rendering label");
        let text = self.text.clone();
        let underline = self.underline.map(|range| {
            let style = UnderlineStyle {
                color: Some(color.color(cx)),
                thickness: px(1.), // ui-rules: 1 px text underline
                wavy: false,
            };
            (range, style)
        });
        let element = if let Some(mode) = self.truncate {
            ui::LabelLike::new()
                .size(self.size.zed())
                .color(color)
                .single_line()
                .truncate()
                .child(truncate::Line {
                    text: self.text,
                    underline,
                    mode,
                })
                .into_any_element()
        } else if let Some((range, underline)) = underline {
            ui::LabelLike::new()
                .size(self.size.zed())
                .color(color)
                .child(StyledText::new(self.text).with_highlights([(
                    range,
                    HighlightStyle {
                        underline: Some(underline),
                        ..Default::default()
                    },
                )]))
                .into_any_element()
        } else {
            ui::Label::new(self.text)
                .size(self.size.zed())
                .color(color)
                .into_any_element()
        };
        if let Some(id) = self.id {
            crate::a11y_producer::produce(
                TextAccessibility {
                    element,
                    id,
                    text,
                    role: gpui::accesskit::Role::Label,
                },
                |_, _, _, _| Vec::new(),
            )
            .into_any_element()
        } else {
            element
        }
    }
}

/// A heading in Zed's headline sizes and the theme's text color.
#[derive(IntoElement)]
pub struct Headline {
    inner: ui::Headline,
    size: HeadlineSize,
    text: SharedString,
    id: gpui::ElementId,
}

impl Headline {
    /// Identity defaults to the constructor call site, independently of the visible text.
    #[track_caller]
    pub fn new(text: impl Into<SharedString>) -> Self {
        let text = text.into();
        Self {
            inner: ui::Headline::new(text.clone()),
            size: HeadlineSize::default(),
            text,
            id: SharedString::from(format!("headline:{}", std::panic::Location::caller())).into(),
        }
    }

    /// Give repeated headings at one call site distinct, stable identities.
    pub fn id(mut self, id: impl Into<gpui::ElementId>) -> Self {
        self.id = id.into();
        self
    }

    pub fn size(mut self, size: HeadlineSize) -> Self {
        self.size = size;
        self.inner = self.inner.size(size.zed());
        self
    }
}

impl RenderOnce for Headline {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        tracing::trace!(size = ?self.size, "rendering headline");
        crate::a11y_producer::produce(
            TextAccessibility {
                element: self.inner.render(window, cx).into_element(),
                id: self.id,
                text: self.text,
                role: gpui::accesskit::Role::Heading,
            },
            |_, _, _, _| Vec::new(),
        )
    }
}

// Keep the visual element unchanged while publishing native live-region properties.
pub(crate) struct TextAccessibility<E> {
    pub(crate) element: E,
    pub(crate) text: SharedString,
    pub(crate) id: gpui::ElementId,
    pub(crate) role: gpui::accesskit::Role,
}

impl<E: Element> Element for TextAccessibility<E> {
    type RequestLayoutState = E::RequestLayoutState;
    type PrepaintState = E::PrepaintState;

    fn id(&self) -> Option<gpui::ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        self.element.source_location()
    }

    fn request_layout(
        &mut self,
        id: Option<&gpui::GlobalElementId>,
        inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        self.element.request_layout(id, inspector_id, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&gpui::GlobalElementId>,
        inspector_id: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.element
            .prepaint(id, inspector_id, bounds, layout, window, cx)
    }

    fn paint(
        &mut self,
        id: Option<&gpui::GlobalElementId>,
        inspector_id: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.element
            .paint(id, inspector_id, bounds, layout, prepaint, window, cx);
        #[cfg(any(debug_assertions, feature = "test-support"))]
        if let Some(id) = id {
            let mut node = gpui::accesskit::Node::new(self.role);
            self.write_a11y_info(&mut node);
            debug::record(id.clone(), self.text.clone(), &node, window);
        }
    }

    fn a11y_role(&self) -> Option<gpui::accesskit::Role> {
        Some(self.role)
    }

    fn write_a11y_info(&self, node: &mut gpui::accesskit::Node) {
        self.element.write_a11y_info(node);
        node.set_label(self.text.as_str());
        if self.role == gpui::accesskit::Role::Heading {
            node.set_level(1);
        } else if self.role == gpui::accesskit::Role::Status {
            node.set_value(self.text.as_str());
            node.set_live(gpui::accesskit::Live::Polite);
            node.set_live_atomic();
        } else if self.role == gpui::accesskit::Role::Label {
            node.set_value(self.text.as_str());
        }
    }

    fn a11y_synthetic_children(
        &mut self,
        prepaint: &mut Self::PrepaintState,
        builder: &mut gpui::A11ySubtreeBuilder,
    ) {
        self.element.a11y_synthetic_children(prepaint, builder);
    }
}

impl<E: Element> IntoElement for TextAccessibility<E> {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

#[cfg(test)]
mod tests;
