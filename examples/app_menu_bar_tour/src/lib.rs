#![cfg(feature = "dev")]

use gpui::{
    App, AppContext, Context, Entity, Global, InteractiveElement, IntoElement, Menu, MenuItem,
    ParentElement, Render, Styled, Window, div, rems,
};
use yard_i18n::t;
use yard_shell::Extension;
use yard_ui::{
    ActionRow, Button, Card, CardScroll, Headline, HeadlineSize, Label, SectionHeader, Space,
    StatusLine, TextField, v_flex,
};

gpui::actions!(app_menu_bar_tour, [RunSample]);

#[derive(Default)]
struct SampleRuns(usize);

impl Global for SampleRuns {}

pub fn init(cx: &mut App, extension: &Extension) {
    if std::env::var("APP_MENU_BAR_TOUR").as_deref() != Ok("1") {
        return;
    }
    let _group = tracing::info_span!("app-menu-bar-tour-init").entered();
    for (locale, catalog) in [
        ("en", include_str!("../locales/en.json")),
        ("vi", include_str!("../locales/vi.json")),
    ] {
        extension
            .register_strings(cx, locale, catalog)
            .expect("valid app menu bar tour catalog");
    }
    cx.set_global(SampleRuns::default());
    cx.on_action(|_: &RunSample, cx| {
        let _group = tracing::info_span!("app-menu-bar-tour-run").entered();
        cx.global_mut::<SampleRuns>().0 += 1;
    });
    extension.bind_keys(cx, &[("f8", Box::new(RunSample), "Shell")]);
    extension.register(cx, "app_menu_bar_tour.card", &[], |_, _, window, cx| {
        let card = cx.new(|cx| {
            cx.observe_global::<SampleRuns>(|_, cx| cx.notify())
                .detach();
            Tour {
                input: cx.new(|cx| {
                    let mut input = TextField::new(window, cx);
                    input.set_text(t(cx, "app_menu_bar_tour.sample_text").to_string(), cx);
                    input
                }),
            }
        });
        cx.new(|_| CardScroll::new(card).with_title(|cx| t(cx, "app_menu_bar_tour.title")))
            .into()
    });
    extension.register_title::<CardScroll>(cx, "app_menu_bar_tour.card");
    extension.place_root(cx, "app-menu-bar-tour", "app_menu_bar_tour.card");
    tracing::debug!("placed the app menu bar tour card");
}

/// Adds the sample menus whenever startup, a locale change, or a keymap rebuild installs menus.
pub fn append_menus(cx: &App, menus: &mut Vec<Menu>) {
    if !cx.has_global::<SampleRuns>() {
        return;
    }
    menus.extend([
        Menu::new(t(cx, "app_menu_bar_tour.review")).items(vec![
            MenuItem::action(t(cx, "app_menu_bar_tour.run"), RunSample).checked(true),
            MenuItem::action(t(cx, "app_menu_bar_tour.blocked"), RunSample).disabled(true),
            MenuItem::separator(),
            MenuItem::submenu(Menu::new(t(cx, "app_menu_bar_tour.samples")).items(vec![
                MenuItem::action(t(cx, "app_menu_bar_tour.run_nested"), RunSample),
            ])),
        ]),
        Menu::new(t(cx, "app_menu_bar_tour.unavailable"))
            .disabled(true)
            .items(vec![MenuItem::action(
                t(cx, "app_menu_bar_tour.run"),
                RunSample,
            )]),
    ]);
}

struct Tour {
    input: Entity<TextField>,
}

impl Render for Tour {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let runs = cx.global::<SampleRuns>().0.to_string();
        let language = Button::new(
            "app-menu-bar-tour-language",
            t(cx, "app_menu_bar_tour.switch"),
        )
        .on_click(|_, cx| {
            let next = if yard_i18n::locale(cx).as_ref() == "vi" {
                "en"
            } else {
                "vi"
            };
            yard_settings::write_value(
                cx,
                "language",
                "locale",
                serde_json::Value::String(next.into()),
            )
            .detach();
        });
        Card::new()
            .id("app-menu-bar-tour-card")
            .debug_selector(|| "app-menu-bar-tour-card".into())
            .flex_none()
            .child(
                v_flex()
                    .gap(Space::S4.rems(cx))
                    .child(
                        div()
                            .debug_selector(|| "app-menu-bar-tour-title".into())
                            .child(
                                Headline::new(t(cx, "app_menu_bar_tour.title"))
                                    .size(HeadlineSize::Small),
                            ),
                    )
                    .child(Label::caption(t(cx, "app_menu_bar_tour.edit_instructions"))),
            )
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "app-menu-bar-tour-group-0".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new(t(cx, "app_menu_bar_tour.fixtures"))
                            .debug_selector("app-menu-bar-tour-group-0-heading"),
                    )
                    .child(
                        ActionRow::new()
                            .child(
                                div()
                                    .debug_selector(|| "app-menu-bar-tour-row-item-0".into())
                                    .w(rems(15.))
                                    .max_w_full()
                                    .min_w_0()
                                    .child(CardScroll::focus_target(self.input.clone())),
                            )
                            .child(
                                div()
                                    .debug_selector(|| "app-menu-bar-tour-row-item-1".into())
                                    .child(CardScroll::focus_target(language)),
                            ),
                    ),
            ))
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "app-menu-bar-tour-group-1".into())
                    .gap(Space::S4.rems(cx))
                    .child(
                        SectionHeader::new(t(cx, "app_menu_bar_tour.sample_commands"))
                            .debug_selector("app-menu-bar-tour-group-1-heading"),
                    )
                    .child(StatusLine::new(yard_i18n::t_with(
                        cx,
                        "app_menu_bar_tour.runs",
                        &[("count", &runs)],
                    ))),
            ))
    }
}
