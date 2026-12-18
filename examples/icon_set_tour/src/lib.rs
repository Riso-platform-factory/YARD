//! Compares built-in icon sources and browses the full catalog.
#![cfg(feature = "dev")]

use gpui::{
    App, AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, Styled as _, Window, div,
};
use yard_shell::Extension;
use yard_ui::{
    ActionRow, Card, CardScroll, Headline, HeadlineSize, Icon, IconName, IconSize, Label,
    SectionHeader, Space, TextColor, h_flex, v_flex,
};

mod gallery;
use gallery::Gallery;

const VARIABLE: &str = "ICON_SET_TOUR";
const SIZES: [(IconSize, &str); 3] = [
    (IconSize::XSmall, "12 px"),
    (IconSize::Medium, "16 px"),
    (IconSize::XLarge, "48 px"),
];
const COLORS: [(TextColor, &str); 4] = [
    (TextColor::Default, "Default"),
    (TextColor::Muted, "Muted"),
    (TextColor::Accent, "Accent"),
    (TextColor::Warning, "Warning"),
];

pub fn init(cx: &mut App, extension: &Extension) {
    let owner = extension.clone();
    crate::tour_page::register(
        cx,
        extension,
        "icon_set_tour",
        "Built-in icons",
        "ICON_SET_TOUR",
        &["compare", "gallery"],
        move |_selected_case, _window, cx| {
            let _extension = &owner;

            let value = std::ffi::OsString::from(_selected_case);
            let gallery = match value.to_str() {
                Some("compare") => false,
                Some("gallery") => true,
                _ => {
                    log::warn!("Unknown {VARIABLE} case");
                    tracing::warn!("Unknown {VARIABLE} case");
                    return None;
                }
            };
            let _group = tracing::info_span!("icon-set-tour-init").entered();
            let view: gpui::AnyView = {
                let scroll = if gallery {
                    CardScroll::new(cx.new(|cx| Gallery::new(_window, cx)))
                        .with_title(|_| "Built-in icons".into())
                } else {
                    CardScroll::new(cx.new(|_| Compare)).with_title(|_| "Built-in icons".into())
                };
                cx.new(|_| scroll).into()
            };

            tracing::debug!("placed the icon set tour card");
            Some(view)
        },
    );
}

fn card() -> Card {
    Card::new()
        .id("icon-set-tour-card")
        .debug_selector(|| "icon-set-tour-card".into())
        .child(
            div()
                .debug_selector(|| "icon-set-tour-title".into())
                .child(Headline::new("Built-in icons").size(HeadlineSize::Small)),
        )
}

fn group(index: usize, title: impl Into<SharedString>, cx: &App) -> gpui::Div {
    v_flex()
        .debug_selector(move || format!("icon-set-tour-group-{index}"))
        .gap(Space::S8.rems(cx))
        .child(
            div()
                .debug_selector(move || format!("icon-set-tour-group-{index}-heading"))
                .child(SectionHeader::new(title)),
        )
}

struct Compare;

impl Render for Compare {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pairs = [
            (IconName::Plus, IconName::Calendar),
            (IconName::Check, IconName::Search),
            (IconName::Close, IconName::Folder),
            (IconName::Info, IconName::Settings),
            (IconName::Warning, IconName::Database),
            (IconName::Person, IconName::Bell),
        ];
        card().children(pairs.into_iter().enumerate().map(|(index, (zed, lucide))| {
            group(index, format!("{zed:?} and {lucide:?}"), cx).children(COLORS.map(
                |(color, label)| {
                    ActionRow::new()
                        .child(
                            div()
                                .w(Space::S48.rems(cx) * 2.)
                                .child(Label::caption(label)),
                        )
                        .children(SIZES.map(|(size, _)| {
                            h_flex().gap(Space::S4.rems(cx)).children(
                                [zed, lucide].map(|name| Icon::new(name).size(size).color(color)),
                            )
                        }))
                },
            ))
        }))
    }
}

#[path = "../../tour_page.rs"]
mod tour_page;
