use gpui::{
    App, AppContext, Context, IntoElement, ParentElement, Render, Styled, Window, div, rgb,
};
use yard_shell::Extension;
use yard_ui::{ColorDefinition, Label, ThemeAsset, color, h_flex};

const SWATCH: &str = "themes_tour.swatch";

pub fn init(cx: &mut App, ext: &Extension) {
    if std::env::var("THEMES_TOUR").as_deref() != Ok("on") {
        return;
    }
    let _group = tracing::info_span!("themes-tour-init").entered();
    ext.register_colors(
        cx,
        &[ColorDefinition::new("swatch", "The themes tour swatch")
            .light(rgb(0x888888))
            .dark(rgb(0x444444))],
    );
    ext.register_theme(
        cx,
        ThemeAsset::vscode(
            "Themes Tour VS Code",
            include_bytes!("../themes/vscode.json"),
        )
        .include("base.json", include_bytes!("../themes/base.json")),
    );
    ext.register_theme(cx, ThemeAsset::zed(include_bytes!("../themes/zed.json")));
    ext.register(cx, "themes_tour.page", &[], |_, _, _, cx| {
        cx.new(|_| TourPage).into()
    });
    ext.place_root(cx, "themes-tour", "themes_tour.page");
    tracing::debug!("registered the themes and swatch");
}

struct TourPage;

impl Render for TourPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tracing::trace!("rendering the themes tour swatch");
        let swatch = div()
            .w_16()
            .h_8()
            .rounded_md()
            .border_1()
            .border_color(yard_ui::palette(cx).border);
        let swatch = match color(SWATCH, cx) {
            Some(color) => swatch.bg(color),
            None => swatch,
        };
        h_flex()
            .items_center()
            .p_4()
            .gap_3()
            .child(swatch)
            .child(Label::new(SWATCH))
    }
}
