use gpui::{
    App, AppContext, Context, IntoElement, ParentElement, Render, Styled, Window, div, rgb,
};
use yard_shell::Extension;
use yard_ui::{Color, ColorDefinition, Label, color, h_flex, v_flex};

pub fn init(cx: &mut App, ext: &Extension) {
    if std::env::var("COLORS_TOUR").as_deref() != Ok("on") {
        return;
    }
    let _group = tracing::info_span!("colors-tour-init").entered();
    ext.register_colors(
        cx,
        &[
            ColorDefinition::new("accent", "The tour accent color")
                .light(rgb(0x2563eb))
                .dark(Color::Token("border_focused"))
                .high_contrast_dark(rgb(0xffffff)),
            ColorDefinition::new("badge", "The tour badge background")
                .light(rgb(0xdbeafe))
                .dark(rgb(0x1e3a8a)),
        ],
    );
    ext.register(cx, "colors_tour.page", &[], |_, _, _, cx| {
        cx.new(|_| ColorsPage).into()
    });
    ext.place_root(cx, "colors-tour", "colors_tour.page");
    tracing::debug!("registered the color swatches");
}

struct ColorsPage;

impl Render for ColorsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tracing::trace!("rendering color swatches");
        let border = yard_ui::palette(cx).border;
        v_flex().size_full().p_4().gap_3().children(
            ["colors_tour.accent", "colors_tour.badge", "border_focused"].map(|id| {
                let swatch = div()
                    .w_16()
                    .h_8()
                    .rounded_md()
                    .border_1()
                    .border_color(border);
                let swatch = match color(id, cx) {
                    Some(color) => swatch.bg(color),
                    None => swatch,
                };
                h_flex()
                    .items_center()
                    .gap_3()
                    .child(swatch)
                    .child(Label::new(id))
            }),
        )
    }
}
