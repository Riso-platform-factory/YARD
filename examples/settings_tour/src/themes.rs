use gpui::{
    App, AppContext, Context, InteractiveElement, IntoElement, ParentElement, Render, Role, Styled,
    Window, div,
};
use yard_ui::{
    Card, CardScroll, Headline, HeadlineSize, Label, LabelSize, List, ListItem, SectionHeader,
    Space, StatusLine, TextColor, ThemeAppearance, choose_theme, theme_picker_list, v_flex,
};

pub fn init(cx: &mut App, ext: &yard_shell::Extension) {
    let case = std::env::var("SETTINGS_TOUR").unwrap_or_default();
    if case != "themes" {
        crate::tour::init(cx, ext);
        return;
    }
    let _group = tracing::info_span!("settings-tour", case).entered();
    ext.register(cx, "settings_tour.themes", &[], |_, _, _, cx| {
        let card = cx.new(|_| Themes);
        cx.new(|_| CardScroll::new(card).with_title(|_| "Settings".into()))
            .into()
    });
    ext.register_title::<CardScroll>(cx, "settings_tour.themes");
    ext.place_root(cx, "root", "settings_tour.themes");
}

struct Themes;

impl Render for Themes {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tracing::trace!("rendering themes card");
        let active = yard_ui::active_theme(cx);
        let list =
            List::new()
                .id("settings-tour-themes")
                .children(theme_picker_list(cx).into_iter().map(|entry| {
                    let appearance = match entry.appearance {
                        ThemeAppearance::Light => "light",
                        ThemeAppearance::Dark => "dark",
                    };
                    let label = entry.label(cx);
                    let name = entry.name;
                    let item = ListItem::new(name.clone())
                        .aria_role(Role::ListBoxOption)
                        .aria_label(label.clone())
                        .aria_selected(name.as_ref() == active)
                        .child(Label::new(label))
                        .end_slot(
                            Label::new(appearance)
                                .size(LabelSize::Small)
                                .color(TextColor::Muted),
                        );
                    CardScroll::focus_target(if entry.missing {
                        item
                    } else {
                        item.on_click(move |_, cx| choose_theme(cx, &name))
                    })
                }));
        Card::new()
            .debug_selector(|| "settings-tour-card".into())
            .child(
                div()
                    .debug_selector(|| "settings-tour-title".into())
                    .child(Headline::new("Settings").size(HeadlineSize::Small)),
            )
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "settings-tour-group-0".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("Themes")
                            .debug_selector("settings-tour-group-0-heading"),
                    )
                    .child(list)
                    .child(
                        div()
                            .debug_selector(|| "settings-tour-group-0-status".into())
                            .child(StatusLine::new(active)),
                    ),
            ))
    }
}
