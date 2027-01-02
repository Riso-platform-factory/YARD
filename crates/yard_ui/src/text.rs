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
    Info,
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
            Self::Info => cx.theme().status().info,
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
            Self::Info => ui::Color::Info,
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
    marks: Vec<Range<usize>>,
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
            marks: Vec::new(),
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

    /// Highlights UTF-8 byte ranges in the accent color, or underlines them in forced colors.
    pub fn highlight_ranges(mut self, mut ranges: Vec<Range<usize>>) -> Self {
        ranges.retain(|range| self.text.get(range.clone()).is_some());
        self.marks = ranges;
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
        let palette = crate::forced_colors::active_palette(cx);
        let color = if let Some(roles) = palette {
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
        let highlights = if self.underline.is_none() && self.marks.is_empty() {
            Vec::new()
        } else {
            let underline = HighlightStyle {
                underline: Some(UnderlineStyle {
                    color: Some(color.color(cx)),
                    thickness: px(1.), // ui-rules: 1 px text underline
                    wavy: false,
                }),
                ..Default::default()
            };
            let mark = if palette.is_some() {
                underline
            } else {
                HighlightStyle {
                    color: Some(TextColor::Accent.hsla(cx)),
                    ..Default::default()
                }
            };
            gpui::combine_highlights(
                self.underline.map(|range| (range, underline)),
                self.marks.into_iter().map(|range| (range, mark)),
            )
            .collect()
        };
        let element = if let Some(mode) = self.truncate {
            ui::LabelLike::new()
                .size(self.size.zed())
                .color(color)
                .single_line()
                .truncate()
                .child(truncate::Line {
                    text: self.text,
                    highlights,
                    mode,
                })
                .into_any_element()
        } else if !highlights.is_empty() {
            ui::LabelLike::new()
                .size(self.size.zed())
                .color(color)
                .child(StyledText::new(self.text).with_highlights(highlights))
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

#[cfg(test)]
mod tests;
