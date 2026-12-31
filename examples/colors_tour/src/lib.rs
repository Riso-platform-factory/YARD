#![cfg(feature = "dev")]

use gpui::{
    App, AppContext, Context, InteractiveElement, IntoElement, ParentElement, Render, Styled,
    Window, div, rgb,
};
use yard_shell::Extension;
use yard_ui::{
    Card as TourCard, CardScroll, Color, ColorDefinition, FormRow, Headline, HeadlineSize,
    SectionHeader, Space, accent_color, color, v_flex,
};

pub fn init(cx: &mut App, ext: &Extension) {
    ext.register_colors(
        cx,
        &[
            ColorDefinition::new("accent", "The tour accent color")
                .light(rgb(0x2563eb)) // ui-rules: fixture registers colors
                .dark(Color::Token("border_focused"))
                .high_contrast_dark(rgb(0xffffff)), // ui-rules: fixture registers colors
            ColorDefinition::new("badge", "The tour badge background")
                .light(rgb(0xdbeafe)) // ui-rules: fixture registers colors
                .dark(rgb(0x1e3a8a)), // ui-rules: fixture registers colors
        ],
    );
    crate::tour_page::register(
        cx,
        ext,
        "colors_tour",
        "Colors",
        "COLORS_TOUR",
        &["on"],
        move |_selected_case, _window, cx| {
            let _group = tracing::info_span!("colors-tour-init").entered();
            let view: gpui::AnyView = {
                let card = cx.new(|_| ColorsPage);
                cx.new(|_| CardScroll::new(card).with_title(|_| "Colors".into()))
                    .into()
            };

            tracing::debug!("registered the color swatches");
            Some(view)
        },
    );
}

struct ColorsPage;

const STATUS_KEYS: [&str; 12] = [
    "error",
    "error_background",
    "error_border",
    "warning",
    "warning_background",
    "warning_border",
    "success",
    "success_background",
    "success_border",
    "info",
    "info_background",
    "info_border",
];
const ACCENT_COUNT: usize = 6;

impl Render for ColorsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tracing::trace!("rendering color swatches");
        let border = yard_ui::palette(cx).border;
        let swatch = |fill| {
            let swatch = div()
                .w(Space::S32.rems(cx))
                .h(Space::S24.rems(cx))
                .rounded_md()
                .border_1()
                .border_color(border);
            match fill {
                Some(color) => swatch.bg(color),
                None => swatch,
            }
        };
        TourCard::new()
            .debug_selector(|| "colors-tour-card".into())
            .child(
                div()
                    .debug_selector(|| "colors-tour-title".into())
                    .child(Headline::new("Colors").size(HeadlineSize::Small)),
            )
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "colors-tour-group-0".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("Registered colors")
                            .debug_selector("colors-tour-group-0-heading"),
                    )
                    .children(
                        ["colors_tour.accent", "colors_tour.badge", "border_focused"]
                            .map(|id| FormRow::new(id, swatch(color(id, cx)))),
                    ),
            ))
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "colors-tour-group-1".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("Status and accent colors")
                            .debug_selector("colors-tour-group-1-heading"),
                    )
                    .children(STATUS_KEYS.map(|id| FormRow::new(id, swatch(color(id, cx)))))
                    .children((0..ACCENT_COUNT).map(|index| {
                        FormRow::new(
                            format!("accent {index}"),
                            swatch(Some(accent_color(index, cx))),
                        )
                    })),
            ))
    }
}

#[path = "../../tour_page.rs"]
mod tour_page;
