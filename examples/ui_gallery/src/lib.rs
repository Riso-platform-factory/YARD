mod components;
mod key_hint;
mod scroll;
mod text_input;
mod tooltip;
mod window_controls;

use gpui::{
    App, AppContext, Context, Div, InteractiveElement, IntoElement, ParentElement, Render, Role,
    StatefulInteractiveElement, Styled, Window, div, rems,
};
use yard_ui::{
    Button, ButtonSize, ButtonStyle, Divider, DividerColor, ElevationIndex, Headline, HeadlineSize,
    Icon, IconButton, IconButtonShape, IconName, IconSize, Label, LabelSize, List, ListHeader,
    ListItem, ListItemSpacing, ListSeparator, Modal, ModalFooter, ModalHeader, Section,
    SectionHeader, Space, TextColor, TintColor, h_flex, v_flex,
};

const HEADLINE_SIZES: [(&str, HeadlineSize); 5] = [
    ("XLarge", HeadlineSize::XLarge),
    ("Large", HeadlineSize::Large),
    ("Medium", HeadlineSize::Medium),
    ("Small", HeadlineSize::Small),
    ("XSmall", HeadlineSize::XSmall),
];

const LABEL_SIZES: [(&str, LabelSize); 4] = [
    ("Large", LabelSize::Large),
    ("Default", LabelSize::Default),
    ("Small", LabelSize::Small),
    ("XSmall", LabelSize::XSmall),
];

const TEXT_COLORS: [(&str, TextColor); 8] = [
    ("Default", TextColor::Default),
    ("Muted", TextColor::Muted),
    ("Accent", TextColor::Accent),
    ("Disabled", TextColor::Disabled),
    ("Placeholder", TextColor::Placeholder),
    ("Error", TextColor::Error),
    ("Warning", TextColor::Warning),
    ("Success", TextColor::Success),
];

const ICON_SIZES: [IconSize; 5] = [
    IconSize::Indicator,
    IconSize::XSmall,
    IconSize::Small,
    IconSize::Medium,
    IconSize::XLarge,
];

const SHOWCASE_ICONS: [IconName; 20] = [
    IconName::ArrowDown,
    IconName::Check,
    IconName::ChevronRight,
    IconName::Close,
    IconName::Ellipsis,
    IconName::Info,
    IconName::Menu,
    IconName::Plus,
    IconName::ThreadsSidebarLeftOpen,
    IconName::Warning,
    IconName::AlarmClock,
    IconName::BadgePlus,
    IconName::Bell,
    IconName::BrainCircuit,
    IconName::Calendar,
    IconName::Database,
    IconName::Inbox,
    IconName::Search,
    IconName::Settings,
    IconName::Star,
];

const DIVIDER_COLORS: [DividerColor; 3] = [
    DividerColor::Border,
    DividerColor::BorderFaded,
    DividerColor::BorderVariant,
];

const PAGES: &str = include_str!("../pages.txt");
const OPEN_SURFACES: &str = include_str!("../open-surfaces.txt");

pub fn init(cx: &mut App, ext: &yard_shell::Extension) {
    let case = std::env::var("UI_GALLERY").unwrap_or_default();
    if case.is_empty() {
        return;
    }
    if case == "all" {
        let pages = PAGES.lines().count();
        let _group = tracing::info_span!("gallery-build", pages).entered();
        ext.place_root(cx, "root", "yard.tabs");
        for page in PAGES.lines() {
            let component = register_page(cx, ext, page);
            ext.place(cx, page, &component, "root", "children");
            tracing::debug!(page, "page placed");
        }
    } else if let Some(page) = PAGES
        .lines()
        .chain(OPEN_SURFACES.lines())
        .find(|page| *page == case)
    {
        let _group = tracing::info_span!("gallery-build", pages = 1).entered();
        let component = register_page(cx, ext, page);
        ext.place_root(cx, "root", &component);
        tracing::debug!(page, "page placed");
    } else {
        log::warn!(
            "unknown UI_GALLERY case {case:?}; known cases: all, {}",
            PAGES
                .lines()
                .chain(OPEN_SURFACES.lines())
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
}

fn register_page(cx: &mut App, ext: &yard_shell::Extension, page: &'static str) -> String {
    let component = format!("ui_gallery.{}", page.replace('-', "_"));
    match page {
        "text" => ext.register(cx, &component, &[], |_, _, _, cx| {
            cx.new(|_| TextPage).into()
        }),
        "icon" => ext.register(cx, &component, &[], |_, _, _, cx| {
            cx.new(|_| IconPage).into()
        }),
        "button" => ext.register(cx, &component, &[], |_, _, _, cx| {
            cx.new(|_| ButtonPage {
                clicks: 0,
                toggled: false,
            })
            .into()
        }),
        "divider" => ext.register(cx, &component, &[], |_, _, _, cx| {
            cx.new(|_| DividerPage).into()
        }),
        "modal" => ext.register(cx, &component, &[], |_, _, _, cx| {
            cx.new(|_| ModalPage { dismissals: 0 }).into()
        }),
        "list" => ext.register(cx, &component, &[], |_, _, _, cx| {
            cx.new(|_| ListPage::new()).into()
        }),
        "text-input" => text_input::register(cx, ext),
        "scroll" => scroll::register(cx, ext),
        "key-hint" => key_hint::register(cx, ext),
        "tooltip" => tooltip::register(cx, ext),
        "window-controls" => window_controls::register(cx, ext),
        _ => components::register(cx, ext, &component, page),
    }
    component
}

struct TextPage;

struct IconPage;

fn group(title: &str, content: impl IntoElement) -> Div {
    v_flex()
        .gap(rems(0.25))
        .child(
            h_flex()
                .gap(rems(0.75))
                .child(
                    Label::new(title.to_uppercase())
                        .size(LabelSize::XSmall)
                        .color(TextColor::Muted),
                )
                .child(
                    div()
                        .flex_1()
                        .child(Divider::horizontal().color(DividerColor::Border)),
                ),
        )
        .child(content)
}

impl Render for TextPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tracing::trace!(page = "text", "rendering page");
        let palette = yard_ui::palette(cx);
        v_flex()
            .size_full()
            .p(rems(1.))
            .gap(rems(0.75))
            .bg(palette.background)
            .child(group(
                "Headline",
                v_flex().gap(rems(0.25)).children(
                    HEADLINE_SIZES
                        .into_iter()
                        .map(|(name, size)| Headline::new(name).id(name).size(size)),
                ),
            ))
            .child(group(
                "Label size",
                v_flex().gap(rems(0.25)).children(
                    LABEL_SIZES
                        .into_iter()
                        .map(|(name, size)| Label::new(name).size(size)),
                ),
            ))
            .child(group(
                "Label color",
                v_flex().gap(rems(0.25)).children(
                    TEXT_COLORS
                        .into_iter()
                        .map(|(name, color)| Label::new(name).color(color)),
                ),
            ))
            .child(group(
                "Row",
                h_flex()
                    .gap(rems(0.75))
                    .children(["one", "two", "three"].map(Label::new)),
            ))
            .child(group(
                "Column",
                v_flex()
                    .gap(rems(0.25))
                    .children(["one", "two", "three"].map(Label::new)),
            ))
    }
}

impl Render for IconPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tracing::trace!(page = "icon", "rendering page");
        let palette = yard_ui::palette(cx);
        let icon_gap = Space::S8.rems(cx);
        v_flex()
            .id("gallery-icon")
            .size_full()
            .overflow_y_scroll()
            .p(rems(1.))
            .gap(rems(0.75))
            .bg(palette.background)
            .child(group(
                "Size",
                v_flex()
                    .gap(rems(0.25))
                    .children(ICON_SIZES.into_iter().map(|size| {
                        h_flex().w_full().flex_wrap().gap(icon_gap).children(
                            SHOWCASE_ICONS
                                .into_iter()
                                .map(|name| Icon::new(name).size(size)),
                        )
                    })),
            ))
            .child(group(
                "Color",
                h_flex().w_full().flex_wrap().gap(icon_gap).children(
                    TEXT_COLORS
                        .into_iter()
                        .map(|(_, color)| Icon::new(IconName::Check).color(color)),
                ),
            ))
            .child(group(
                "Name",
                v_flex()
                    .gap(rems(0.25))
                    .children(SHOWCASE_ICONS.into_iter().map(|name| {
                        h_flex()
                            .gap(rems(0.5))
                            .child(Icon::new(name))
                            .child(Label::new(format!("{name:?}")))
                    })),
            ))
    }
}

struct ButtonPage {
    clicks: usize,
    toggled: bool,
}

impl Render for ButtonPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tracing::trace!(page = "button", "rendering page");
        let palette = yard_ui::palette(cx);
        let counter = cx.weak_entity();
        let toggle = cx.weak_entity();
        v_flex()
            .size_full()
            .p(rems(1.))
            .gap(rems(0.75))
            .bg(palette.background)
            .child(group(
                "Style",
                h_flex().flex_wrap().gap(rems(0.5)).children(
                    [
                        ButtonStyle::Filled,
                        ButtonStyle::Tinted(TintColor::Accent),
                        ButtonStyle::Tinted(TintColor::Error),
                        ButtonStyle::Tinted(TintColor::Warning),
                        ButtonStyle::Tinted(TintColor::Success),
                        ButtonStyle::Outlined,
                        ButtonStyle::Subtle,
                        ButtonStyle::Transparent,
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(index, style)| {
                        Button::new(("style", index), format!("{style:?}")).style(style)
                    }),
                ),
            ))
            .child(group(
                "Size",
                h_flex().flex_wrap().gap(rems(0.5)).children(
                    [
                        ButtonSize::Large,
                        ButtonSize::Medium,
                        ButtonSize::Default,
                        ButtonSize::Compact,
                        ButtonSize::None,
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(index, size)| {
                        Button::new(("size", index), format!("{size:?}")).size(size)
                    }),
                ),
            ))
            .child(group(
                "Icon",
                h_flex()
                    .flex_wrap()
                    .gap(rems(0.5))
                    .child(Button::new("start", "Start icon").start_icon(IconName::Check))
                    .child(Button::new("end", "End icon").end_icon(IconName::ChevronDown))
                    .child(
                        Button::new("both", "Both icons")
                            .start_icon(IconName::Check)
                            .end_icon(IconName::ChevronDown),
                    )
                    .child(
                        IconButton::new("square", IconName::Plus)
                            .aria_label("Square plus")
                            .shape(IconButtonShape::Square),
                    )
                    .child(
                        IconButton::new("wide", IconName::Plus)
                            .aria_label("Wide plus")
                            .shape(IconButtonShape::Wide),
                    ),
            ))
            .child(group(
                "State",
                h_flex()
                    .flex_wrap()
                    .gap(rems(0.5))
                    .child(Button::new("disabled", "Disabled").disabled(true))
                    .child(
                        IconButton::new("disabled-icon", IconName::Close)
                            .aria_label("Close")
                            .disabled(true),
                    )
                    .child(Button::new("toggled", "Toggled").toggle_state(true))
                    .child(
                        IconButton::new("toggled-icon", IconName::Check)
                            .aria_label("Checkmark sample")
                            .toggle_state(true),
                    ),
            ))
            .child(group(
                "Click",
                h_flex()
                    .gap(rems(0.5))
                    .child(
                        Button::new("count-clicks", format!("clicked {} times", self.clicks))
                            .on_click(move |_, cx| {
                                let _ = counter.update(cx, |this, cx| {
                                    this.clicks += 1;
                                    tracing::info!(count = this.clicks, "button clicked");
                                    cx.notify();
                                });
                            }),
                    )
                    .child(
                        IconButton::new("toggle-clicks", IconName::Check)
                            .aria_label("Toggle checkmark")
                            .toggle_state(self.toggled)
                            .on_click(move |_, cx| {
                                let _ = toggle.update(cx, |this, cx| {
                                    this.toggled = !this.toggled;
                                    tracing::info!(state = this.toggled, "icon button toggled");
                                    cx.notify();
                                });
                            }),
                    ),
            ))
    }
}

struct DividerPage;

impl Render for DividerPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tracing::trace!(page = "divider", "rendering page");
        let palette = yard_ui::palette(cx);
        v_flex()
            .size_full()
            .p(rems(1.))
            .gap(rems(0.75))
            .bg(palette.background)
            .child(group(
                "Horizontal",
                v_flex()
                    .gap(rems(0.75))
                    .children(DIVIDER_COLORS.into_iter().map(|color| {
                        v_flex()
                            .gap(rems(0.25))
                            .child(Label::new(format!("{color:?} — solid")))
                            .child(Divider::horizontal().color(color))
                            .child(Label::new(format!("{color:?} — dashed")))
                            .child(Divider::horizontal_dashed().color(color))
                            .child(Label::new(format!("{color:?} — inset")))
                            .child(Divider::horizontal().inset().color(color))
                            .child(Label::new(format!("{color:?}")))
                    })),
            ))
            .child(group(
                "Vertical",
                h_flex()
                    .h(rems(1.5))
                    .gap(rems(0.75))
                    .child(Label::new("Border"))
                    .child(Divider::vertical().color(DividerColor::Border))
                    .child(Label::new("Dashed"))
                    .child(Divider::vertical_dashed().color(DividerColor::Border))
                    .child(Label::new("BorderFaded"))
                    .child(Divider::vertical().color(DividerColor::BorderFaded))
                    .child(Label::new("Dashed"))
                    .child(Divider::vertical_dashed().color(DividerColor::BorderFaded))
                    .child(Label::new("BorderVariant"))
                    .child(Divider::vertical().color(DividerColor::BorderVariant))
                    .child(Label::new("Dashed"))
                    .child(Divider::vertical_dashed().color(DividerColor::BorderVariant))
                    .child(Label::new("End")),
            ))
    }
}

struct ModalPage {
    dismissals: usize,
}

impl ModalPage {
    fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.dismissals += 1;
        tracing::info!(count = self.dismissals, "modal dismissed");
        cx.notify();
    }
}

impl Render for ModalPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tracing::trace!(page = "modal", "rendering page");
        let palette = yard_ui::palette(cx);
        let close = cx.weak_entity();
        let cancel = cx.weak_entity();
        v_flex()
            .size_full()
            .p(rems(1.))
            .gap(rems(0.75))
            .bg(palette.background)
            .child(group(
                "Header",
                h_flex()
                    .items_start()
                    .flex_wrap()
                    .gap(rems(0.75))
                    .child(
                        Modal::new("headline-only").header(ModalHeader::new().headline("Headline")),
                    )
                    .child(
                        Modal::new("with-description").header(
                            ModalHeader::new()
                                .headline("Headline")
                                .description("A description"),
                        ),
                    )
                    .child(
                        Modal::new("with-close").header(
                            ModalHeader::new()
                                .headline("Headline")
                                .description("A description")
                                .on_dismiss(|_, _| tracing::info!("header modal dismissed")),
                        ),
                    ),
            ))
            .child(group(
                "Sections",
                Modal::new("sections")
                    .aria_label("Sections")
                    .section(Section::new().child(Label::new("A section without a header")))
                    .section(
                        Section::new()
                            .header(SectionHeader::new("First section"))
                            .child(Label::new("First section text")),
                    )
                    .section(
                        Section::new()
                            .header(SectionHeader::new("Second section"))
                            .child(Label::new("Second section text")),
                    ),
            ))
            .child(group(
                "Footer",
                h_flex()
                    .items_start()
                    .flex_wrap()
                    .gap(rems(0.75))
                    .child(
                        Modal::new("end-only")
                            .aria_label("Footer with actions")
                            .footer(
                                ModalFooter::new().end_slot(
                                    h_flex()
                                        .gap(rems(0.5))
                                        .child(Button::new("end-cancel", "Cancel"))
                                        .child(
                                            Button::new("end-confirm", "Confirm")
                                                .style(ButtonStyle::Filled)
                                                .layer(ElevationIndex::ModalSurface),
                                        ),
                                ),
                            ),
                    )
                    .child(
                        Modal::new("both-slots")
                            .aria_label("Footer with additional information")
                            .footer(
                                ModalFooter::new()
                                    .start_slot(
                                        Label::new("Additional information")
                                            .color(TextColor::Muted),
                                    )
                                    .end_slot(
                                        h_flex()
                                            .gap(rems(0.5))
                                            .child(Button::new("both-cancel", "Cancel"))
                                            .child(
                                                Button::new("both-confirm", "Confirm")
                                                    .style(ButtonStyle::Filled)
                                                    .layer(ElevationIndex::ModalSurface),
                                            ),
                                    ),
                            ),
                    ),
            ))
            .child(group(
                "Dismiss",
                Modal::new("dismiss-counter")
                    .header(
                        ModalHeader::new()
                            .headline("Dismiss")
                            .description("The owner counts dismissals")
                            .on_dismiss(move |_, cx| {
                                let _ = close.update(cx, |this, cx| this.dismiss(cx));
                            }),
                    )
                    .section(
                        Section::new()
                            .header(SectionHeader::new("Dismissals"))
                            .child(Label::new(format!("dismissed {} times", self.dismissals))),
                    )
                    .footer(
                        ModalFooter::new().end_slot(
                            h_flex()
                                .gap(rems(0.5))
                                .child(Button::new("dismiss-cancel", "Cancel").on_click(
                                    move |_, cx| {
                                        let _ = cancel.update(cx, |this, cx| this.dismiss(cx));
                                    },
                                ))
                                .child(
                                    Button::new("dismiss-confirm", "Confirm")
                                        .style(ButtonStyle::Filled)
                                        .layer(ElevationIndex::ModalSurface),
                                ),
                        ),
                    ),
            ))
    }
}

struct ThemeRow {
    id: &'static str,
    label: &'static str,
    icon: IconName,
    disabled: bool,
    shortcut: Option<&'static str>,
}

const THEME_ROWS: [ThemeRow; 5] = [
    ThemeRow {
        id: "one-dark",
        label: "One Dark",
        icon: IconName::Check,
        disabled: false,
        shortcut: None,
    },
    ThemeRow {
        id: "one-light",
        label: "One Light",
        icon: IconName::Info,
        disabled: false,
        shortcut: None,
    },
    ThemeRow {
        id: "ayu-dark",
        label: "Ayu Dark",
        icon: IconName::Plus,
        disabled: false,
        shortcut: None,
    },
    ThemeRow {
        id: "ayu-mirage",
        label: "Ayu Mirage",
        icon: IconName::Warning,
        disabled: true,
        shortcut: None,
    },
    ThemeRow {
        id: "gruvbox-dark",
        label: "Gruvbox Dark",
        icon: IconName::ChevronRight,
        disabled: false,
        shortcut: Some("cmd-k cmd-t"),
    },
];

const SPARSE_ROWS: [(&str, &str); 3] = [
    ("sparse-one-dark", "One Dark"),
    ("sparse-one-light", "One Light"),
    ("sparse-ayu-dark", "Ayu Dark"),
];

const INDENT_ROWS: [(usize, &str, &str); 3] = [
    (0, "indent-0", "Level 0"),
    (1, "indent-1", "Level 1"),
    (2, "indent-2", "Level 2"),
];

struct ListPage {
    selected: usize,
    sparse_selected: usize,
    indent_selected: Option<usize>,
}

impl ListPage {
    fn new() -> Self {
        Self {
            selected: 1,
            sparse_selected: 0,
            indent_selected: None,
        }
    }
}

impl Render for ListPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tracing::trace!(page = "list", "rendering page");
        let palette = yard_ui::palette(cx);
        let selected = self.selected;
        let sparse_selected = self.sparse_selected;
        let indent_selected = self.indent_selected;
        let page = cx.weak_entity();
        let sparse_page = cx.weak_entity();
        let indent_page = cx.weak_entity();

        let themes = List::new()
            .id("gallery-themes")
            .header(ListHeader::new("Themes"))
            .children(THEME_ROWS.into_iter().enumerate().map(|(index, row)| {
                let page = page.clone();
                let icon_color = if row.disabled {
                    TextColor::Disabled
                } else {
                    TextColor::Muted
                };
                let label_color = if row.disabled {
                    TextColor::Disabled
                } else {
                    TextColor::Default
                };
                let mut item = ListItem::new(row.id)
                    .aria_role(Role::ListItem)
                    .aria_label(row.label)
                    .aria_selected(selected == index)
                    .disabled(row.disabled)
                    .start_slot(Icon::new(row.icon).size(IconSize::Small).color(icon_color))
                    .child(Label::new(row.label).color(label_color))
                    .on_click(move |_, cx| {
                        let _ = page.update(cx, |this, cx| {
                            this.selected = index;
                            tracing::info!(id = row.id, index, "list item selected");
                            cx.notify();
                        });
                    });
                if let Some(shortcut) = row.shortcut {
                    item = item.end_slot(
                        Label::new(shortcut)
                            .size(LabelSize::Small)
                            .color(TextColor::Muted),
                    );
                }
                item
            }));

        let sparse =
            List::new()
                .id("gallery-sparse")
                .children(
                    SPARSE_ROWS
                        .into_iter()
                        .enumerate()
                        .map(|(index, (id, label))| {
                            let sparse_page = sparse_page.clone();
                            ListItem::new(id)
                                .spacing(ListItemSpacing::Sparse)
                                .inset(true)
                                .aria_role(Role::ListItem)
                                .aria_label(label)
                                .aria_selected(sparse_selected == index)
                                .child(Label::new(label))
                                .on_click(move |_, cx| {
                                    let _ = sparse_page.update(cx, |this, cx| {
                                        this.sparse_selected = index;
                                        tracing::info!(id, index, "sparse list item selected");
                                        cx.notify();
                                    });
                                })
                        }),
                );

        let indented = List::new()
            .id("gallery-indented")
            .children(INDENT_ROWS.into_iter().map(|(level, id, label)| {
                let indent_page = indent_page.clone();
                ListItem::new(id)
                    .indent_level(level)
                    .aria_role(Role::ListItem)
                    .aria_label(label)
                    .aria_selected(indent_selected == Some(level))
                    .child(Label::new(label))
                    .on_click(move |_, cx| {
                        let _ = indent_page.update(cx, |this, cx| {
                            this.indent_selected = Some(level);
                            tracing::info!(id, level, "indented list item selected");
                            cx.notify();
                        });
                    })
            }));

        v_flex()
            .size_full()
            .p(rems(1.))
            .gap(rems(0.75))
            .bg(palette.background)
            .child(group("Items", themes))
            .child(group("Separator", ListSeparator))
            .child(group("Sparse", sparse))
            .child(group("Indent", indented))
            .child(group("Empty", List::new().id("gallery-empty")))
    }
}
