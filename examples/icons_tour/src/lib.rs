#![cfg(feature = "dev")]

use gpui::{
    App, AppContext, Context, InteractiveElement, IntoElement, ParentElement, Render, Styled,
    Window, div,
};
use yard_shell::Extension;
use yard_ui::{
    ActionRow, Button, Card as TourCard, CardScroll, Dropdown, Headline, HeadlineSize, Icon,
    IconButton, IconId, IconName, ProductIconTheme, SectionHeader, Space, Tab, TextColor, Toast,
    ToastKind, Tooltip, h_flex, v_flex,
};

pub fn init(cx: &mut App, ext: &Extension) {
    let beacon = ext
        .register_icon(cx, "beacon", include_bytes!("../icons/beacon.svg"))
        .ok();
    let orbit = ext
        .register_icon(cx, "orbit", include_bytes!("../icons/orbit.svg"))
        .ok();
    ext.register_product_icon_theme(
        cx,
        ProductIconTheme::new("Tour Outline")
            .icon(
                "icons_tour.beacon",
                include_bytes!("../icons/beacon_outline.svg"),
            )
            .icon("yard.close", include_bytes!("../icons/close_outline.svg"))
            .icon("yard.plus", include_bytes!("../icons/plus_outline.svg")),
    );
    let owner = ext.clone();
    crate::tour_page::register(
        cx,
        ext,
        "icons_tour",
        "Product icons",
        "ICONS_TOUR",
        &["on"],
        move |_selected_case, _window, cx| {
            let ext = &owner;

            let _group = tracing::info_span!("icons-tour-init").entered();
            let (Some(beacon), Some(orbit)) = (beacon.clone(), orbit.clone()) else {
                return None;
            };
            let extension = ext.clone();
            let view: gpui::AnyView = {
                let card = cx.new(|_| Panel {
                    beacon: beacon.clone(),
                    orbit: orbit.clone(),
                    extension: extension.clone(),
                    show_tab: true,
                    selected: 0,
                });
                cx.new(|_| CardScroll::new(card).with_title(|_| "Product icons".into()))
                    .into()
            };

            tracing::debug!("registered the tour");
            Some(view)
        },
    );
}

struct Panel {
    beacon: IconId,
    orbit: IconId,
    extension: Extension,
    show_tab: bool,
    selected: usize,
}

impl Render for Panel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let extension = self.extension.clone();
        let view = cx.weak_entity();
        let show_tab = self.show_tab;
        let toggle_tab = {
            let view = view.clone();
            move |_: &mut Window, cx: &mut App| {
                let _ = view.update(cx, |panel, cx| {
                    panel.show_tab = !panel.show_tab;
                    cx.notify();
                });
            }
        };
        let tab = self.show_tab.then(|| {
            let view = view.clone();
            Tab::new("beacon", "Beacon")
                .icon(self.beacon.clone())
                .selected(true)
                .on_close(move |_, cx| {
                    let _ = view.update(cx, |panel, cx| {
                        panel.show_tab = false;
                        cx.notify();
                    });
                })
        });
        let colors = [
            TextColor::Default,
            TextColor::Muted,
            TextColor::Accent,
            TextColor::Success,
        ];
        let samples = colors.map(|color| {
            h_flex()
                .gap(Space::S8.rems(cx))
                .child(Icon::new(self.beacon.clone()).color(color))
                .child(Icon::new(self.orbit.clone()).color(color))
                .child(Icon::new(IconName::Plus).color(color))
                .child(Icon::new(IconName::Close).color(color))
        });
        TourCard::new()
            .debug_selector(|| "icons-tour-card".into())
            .child(
                div()
                    .debug_selector(|| "icons-tour-title".into())
                    .child(Headline::new("Product icons").size(HeadlineSize::Small)),
            )
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "icons-tour-group-0".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("Color samples")
                            .debug_selector("icons-tour-group-0-heading"),
                    )
                    .children(samples),
            ))
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "icons-tour-group-1".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("Tab visibility")
                            .debug_selector("icons-tour-group-1-heading"),
                    )
                    .child(
                        ActionRow::new()
                            .child(CardScroll::focus_target(
                                gpui::div()
                                    .flex()
                                    .self_start()
                                    .debug_selector(|| "toggle-tab".to_string())
                                    .child(
                                        IconButton::new("toggle-tab", self.orbit.clone())
                                            .aria_label(if show_tab {
                                                "Hide beacon tab"
                                            } else {
                                                "Show beacon tab"
                                            })
                                            .tooltip(Tooltip::text(if show_tab {
                                                "Hide beacon tab"
                                            } else {
                                                "Show beacon tab"
                                            }))
                                            .on_click(toggle_tab),
                                    )
                                    .into_any_element(),
                            ))
                            .children(tab.map(CardScroll::focus_target)),
                    ),
            ))
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "icons-tour-group-2".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("Toast icon")
                            .debug_selector("icons-tour-group-2-heading"),
                    )
                    .child(
                        ActionRow::new()
                            .child(CardScroll::focus_target(
                                Dropdown::new(
                                    "icon-choice",
                                    "Choose an icon",
                                    vec!["Beacon".into(), "Orbit".into()],
                                    Some(self.selected),
                                )
                                .on_select(
                                    move |selected, _, cx| {
                                        let _ = view.update(cx, |panel, cx| {
                                            panel.selected = selected;
                                            cx.notify();
                                        });
                                    },
                                ),
                            ))
                            .child(CardScroll::focus_target(
                                gpui::div()
                                    .flex()
                                    .self_start()
                                    .debug_selector(|| "show-toast".to_string())
                                    .child(
                                        Button::new("show-toast", "Show toast")
                                            .start_icon(IconName::Plus)
                                            .end_icon(if self.selected == 0 {
                                                self.beacon.clone()
                                            } else {
                                                self.orbit.clone()
                                            })
                                            .on_click(move |window, cx| {
                                                extension.show_toast(
                                                    Toast::new(
                                                        ToastKind::Info,
                                                        "Product icons are active",
                                                    ),
                                                    window,
                                                    cx,
                                                );
                                            }),
                                    )
                                    .into_any_element(),
                            )),
                    ),
            ))
    }
}

#[path = "../../tour_page.rs"]
mod tour_page;
