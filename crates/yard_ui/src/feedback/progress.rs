use super::{Semantics, part};
use crate::{Icon, IconName, IconSize, Label, Space, reduced_motion};
use gpui::{
    Animation, AnimationExt, App, ElementId, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, SharedString, Styled, Transformation, Window, accesskit::Role, div, radians,
    relative,
};
use std::time::Duration;
use theme::ActiveTheme;

const CYCLE: Duration = Duration::from_secs(2);
const SEGMENT_WIDTH: f32 = 0.25;

/// The amount of work completed, or a signal that the total is unknown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Progress {
    Determinate { value: f64, max: f64 },
    Indeterminate,
}

impl Progress {
    fn range(self) -> Option<(f64, f64)> {
        match self {
            Self::Determinate { value, max } if max.is_finite() && max > 0. => {
                let value = if value.is_finite() && value > 0. {
                    value.min(max)
                } else {
                    0.
                };
                Some((value, max))
            }
            _ => None,
        }
    }
}

pub(super) fn percentage_text(fraction: f64) -> SharedString {
    format!("{:.0}%", fraction * 100.).into()
}

/// A full-width progress track with an accessible operation name.
#[derive(IntoElement)]
pub struct ProgressBar {
    id: ElementId,
    label: SharedString,
    progress: Progress,
    show_percentage: bool,
}

impl ProgressBar {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        progress: Progress,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            progress,
            show_percentage: false,
        }
    }

    /// Displays a percentage alongside the label when the total is known.
    pub fn show_percentage(mut self, visible: bool) -> Self {
        self.show_percentage = visible;
        self
    }
}

impl RenderOnce for ProgressBar {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = cx.theme().colors();
        let padding = Space::S4.rems(cx);
        let mut semantics = Semantics::new(Role::ProgressIndicator, self.label.clone());
        semantics.range = self.progress.range();
        let mut track = part(&self.id, "track")
            .relative()
            .w_full()
            .h(Space::S8.rems(cx))
            .rounded_full()
            .overflow_hidden()
            .bg(colors.element_background);
        let mut percentage = None;
        if let Some((value, max)) = semantics.range {
            let fraction = value / max;
            if self.show_percentage {
                percentage = Some(percentage_text(fraction));
            }
            if fraction > 0. {
                track = track.child(
                    part(&self.id, "fill")
                        .h_full()
                        .w(relative(fraction as f32))
                        .rounded_full()
                        .bg(colors.text_accent),
                );
            }
        } else {
            let segment = part(&self.id, "segment")
                .absolute()
                .top_0()
                .h_full()
                .w(relative(SEGMENT_WIDTH))
                .rounded_full()
                .bg(colors.text_accent);
            track = if reduced_motion(cx) {
                track.child(segment.left(relative((1. - SEGMENT_WIDTH) / 2.)))
            } else {
                track.child(segment.with_animation(
                    "segment",
                    Animation::new(CYCLE).repeat_synced(),
                    |segment, phase| {
                        let traversal = 1. - (2. * phase - 1.).abs();
                        segment.left(relative(traversal * (1. - SEGMENT_WIDTH)))
                    },
                ))
            };
        }

        let header = div()
            .flex()
            .flex_wrap()
            .justify_between()
            .gap(padding)
            .child(Label::caption(self.label))
            .children(
                percentage.map(|text| part(&self.id, "percentage").child(Label::caption(text))),
            );
        let bar = div()
            .id(self.id)
            .w_full()
            .flex()
            .flex_col()
            .gap(padding)
            .child(header)
            .child(track);
        semantics.attach(bar)
    }
}

/// A loading circle and operation label. The decorative form shows only the circle.
#[derive(IntoElement)]
pub struct Spinner {
    id: ElementId,
    label: SharedString,
    size: IconSize,
    decorative: bool,
}

impl Spinner {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            size: IconSize::Medium,
            decorative: false,
        }
    }

    pub fn small(mut self) -> Self {
        self.size = IconSize::XSmall;
        self
    }

    /// Use when adjacent text already describes the operation.
    pub fn decorative(mut self) -> Self {
        self.decorative = true;
        self
    }
}

impl RenderOnce for Spinner {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let icon = Icon::new(IconName::LoadCircle)
            .size(self.size)
            .tint(cx.theme().colors().icon_muted);
        let icon = if reduced_motion(cx) {
            icon.into_any_element()
        } else {
            icon.with_animation(
                "spin",
                Animation::new(CYCLE).repeat_synced(),
                |icon, phase| {
                    icon.transform(Transformation::rotate(radians(
                        phase * std::f32::consts::TAU,
                    )))
                },
            )
            .into_any_element()
        };
        let spinner = div()
            .id(self.id.clone())
            .flex()
            .items_center()
            .gap(Space::S6.rems(cx))
            .child(part(&self.id, "circle").flex_none().child(icon));
        if self.decorative {
            return spinner;
        }
        let semantics = Semantics::new(Role::ProgressIndicator, self.label.clone());
        let label = part(&self.id, "label").child(Label::caption(self.label));
        semantics.attach(spinner.child(label))
    }
}
