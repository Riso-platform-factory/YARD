//! Wraps Zed's `ui` and `theme` crates at revision
//! ddb90e5e89d346f21847281727e1644b8bb2cc37, licensed GPL-3.0-or-later.
//! Copyright Zed Industries, Inc.

use gpui::{
    App, HighlightStyle, Hsla, IntoElement, ParentElement, Pixels, Rems, RenderOnce, SharedString,
    Styled, StyledText, UnderlineStyle, Window, px, rems,
};
use std::ops::Range;
use theme::ActiveTheme;
use ui::LabelCommon;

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
    truncate: bool,
    underline: Option<Range<usize>>,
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
            truncate: false,
            underline: None,
        }
    }

    pub(crate) fn truncate(mut self) -> Self {
        self.truncate = true;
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
    // TODO(accessibility): Expose plain text to screen readers. Give labels stable ids that do not collide in loops.
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        tracing::trace!(size = ?self.size, color = ?self.color, "rendering label");
        if let Some(range) = self.underline {
            let underline = UnderlineStyle {
                color: Some(self.color.hsla(cx)),
                thickness: px(1.), // ui-rules: 1 px text underline
                wavy: false,
            };
            let mut label = ui::LabelLike::new()
                .size(self.size.zed())
                .color(self.color.zed());
            if self.truncate {
                label = label.single_line().truncate();
            }
            label
                .child(StyledText::new(self.text).with_highlights([(
                    range,
                    HighlightStyle {
                        underline: Some(underline),
                        ..Default::default()
                    },
                )]))
                .into_any_element()
        } else {
            let mut label = ui::Label::new(self.text)
                .size(self.size.zed())
                .color(self.color.zed());
            if self.truncate {
                label = label.single_line().truncate();
            }
            label.into_any_element()
        }
    }
}

/// A heading in Zed's headline sizes and the theme's text color.
#[derive(IntoElement)]
pub struct Headline {
    inner: ui::Headline,
    size: HeadlineSize,
}

impl Headline {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            inner: ui::Headline::new(text),
            size: HeadlineSize::default(),
        }
    }

    pub fn size(mut self, size: HeadlineSize) -> Self {
        self.size = size;
        self.inner = self.inner.size(size.zed());
        self
    }
}

impl RenderOnce for Headline {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        tracing::trace!(size = ?self.size, "rendering headline");
        self.inner
    }
}

#[cfg(test)]
mod tests;
