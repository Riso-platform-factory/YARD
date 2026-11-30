use gpui::{App, AppContext, Context, IntoElement, ParentElement, Render, Styled, Window};
use yard_shell::Extension;
use yard_ui::{
    Button, Dropdown, Icon, IconButton, IconId, IconName, Label, ProductIconTheme, Tab, TextColor,
    Toast, ToastKind, h_flex, v_flex,
};

pub fn init(cx: &mut App, ext: &Extension) {
    if std::env::var("ICONS_TOUR").as_deref() != Ok("on") {
        return;
    }
    let _group = tracing::info_span!("icons-tour-init").entered();
    let Ok(beacon) = ext.register_icon(cx, "beacon", include_bytes!("../icons/beacon.svg")) else {
        return;
    };
    let Ok(orbit) = ext.register_icon(cx, "orbit", include_bytes!("../icons/orbit.svg")) else {
        return;
    };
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
    let extension = ext.clone();
    ext.register(cx, "icons_tour.panel", &[], move |_, _, _, cx| {
        cx.new(|_| Panel {
            beacon: beacon.clone(),
            orbit: orbit.clone(),
            extension: extension.clone(),
            show_tab: true,
            selected: 0,
        })
        .into()
    });
    ext.place_root(cx, "icons-tour", "icons_tour.panel");
    tracing::debug!("registered the tour");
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
                .gap_3()
                .child(Icon::new(self.beacon.clone()).color(color))
                .child(Icon::new(self.orbit.clone()).color(color))
                .child(Icon::new(IconName::Plus).color(color))
                .child(Icon::new(IconName::Close).color(color))
        });
        v_flex()
            .p_4()
            .gap_3()
            .child(Label::new("Product icons"))
            .children(samples)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        IconButton::new("toggle-tab", self.orbit.clone())
                            .aria_label(if show_tab {
                                "Hide beacon tab"
                            } else {
                                "Show beacon tab"
                            })
                            .on_click(toggle_tab),
                    )
                    .children(tab),
            )
            .child(
                Dropdown::new(
                    "icon-choice",
                    "Choose an icon",
                    vec!["Beacon".into(), "Orbit".into()],
                    Some(self.selected),
                )
                .on_select(move |selected, _, cx| {
                    let _ = view.update(cx, |panel, cx| {
                        panel.selected = selected;
                        cx.notify();
                    });
                }),
            )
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
                            Toast::new(ToastKind::Info, "Product icons are active"),
                            window,
                            cx,
                        );
                    }),
            )
    }
}
