#![cfg(feature = "dev")]

use gpui::{
    App, AppContext, Context, InteractiveElement, IntoElement, ParentElement, Render, Styled,
    Window, div, rgb,
};
use yard_shell::Extension;
use yard_ui::{
    Card, CardScroll, ColorDefinition, FormRow, Headline, HeadlineSize, SectionHeader, Space,
    ThemeAsset, color, v_flex,
};

const SWATCH: &str = "themes_tour.swatch";

pub fn init(cx: &mut App, ext: &Extension) {
    if std::env::var("THEMES_TOUR").as_deref() != Ok("on") {
        return;
    }
    let _group = tracing::info_span!("themes-tour-init").entered();
    ext.register_colors(
        cx,
        &[ColorDefinition::new("swatch", "The themes tour swatch")
            .light(rgb(0x888888)) // ui-rules: fixture registers colors
            .dark(rgb(0x444444))], // ui-rules: fixture registers colors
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
        let card = cx.new(|_| TourPage);
        cx.new(|_| CardScroll::new(card).with_title(|_| "Registered themes".into()))
            .into()
    });
    ext.register_title::<CardScroll>(cx, "themes_tour.page");
    ext.place_root(cx, "themes-tour", "themes_tour.page");
    tracing::debug!("registered the themes and swatch");
}

struct TourPage;

impl Render for TourPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tracing::trace!("rendering the themes tour swatch");
        let swatch = div()
            .w(Space::S32.rems(cx))
            .h(Space::S24.rems(cx))
            .rounded_md()
            .border_1()
            .border_color(yard_ui::palette(cx).border);
        let swatch = match color(SWATCH, cx) {
            Some(color) => swatch.bg(color),
            None => swatch,
        };
        Card::new()
            .debug_selector(|| "themes-tour-card".into())
            .child(
                div()
                    .debug_selector(|| "themes-tour-title".into())
                    .child(Headline::new("Registered themes").size(HeadlineSize::Small)),
            )
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "themes-tour-group-0".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("Color override")
                            .debug_selector("themes-tour-group-0-heading"),
                    )
                    .child(FormRow::new(SWATCH, swatch)),
            ))
    }
}
