#![cfg(feature = "dev")]

use gpui::{
    App, AppContext, Context, InteractiveElement, IntoElement, ParentElement, Render, Styled,
    Window, div, rgb,
};
use yard_shell::Extension;
use yard_ui::{
    Card as TourCard, CardScroll, Color, ColorDefinition, FormRow, Headline, HeadlineSize,
    SectionHeader, Space, color, v_flex,
};

pub fn init(cx: &mut App, ext: &Extension) {
    if std::env::var("COLORS_TOUR").as_deref() != Ok("on") {
        return;
    }
    let _group = tracing::info_span!("colors-tour-init").entered();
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
    ext.register(cx, "colors_tour.page", &[], |_, _, _, cx| {
        let card = cx.new(|_| ColorsPage);
        cx.new(|_| CardScroll::new(card).with_title(|_| "Colors".into()))
            .into()
    });
    ext.register_title::<CardScroll>(cx, "colors_tour.page");
    ext.place_root(cx, "colors-tour", "colors_tour.page");
    tracing::debug!("registered the color swatches");
}

struct ColorsPage;

impl Render for ColorsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tracing::trace!("rendering color swatches");
        let border = yard_ui::palette(cx).border;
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
                        ["colors_tour.accent", "colors_tour.badge", "border_focused"].map(|id| {
                            let swatch = div()
                                .w(Space::S32.rems(cx))
                                .h(Space::S24.rems(cx))
                                .rounded_md()
                                .border_1()
                                .border_color(border);
                            let swatch = match color(id, cx) {
                                Some(color) => swatch.bg(color),
                                None => swatch,
                            };
                            FormRow::new(id, swatch)
                        }),
                    ),
            ))
    }
}
