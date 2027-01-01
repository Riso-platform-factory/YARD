//! The developer tour browser.
use super::tours::{Tour, TourKind, catalog};
use gpui::{
    App, AppContext, Context, Entity, FocusHandle, InteractiveElement, IntoElement, ParentElement,
    Render, Role, SharedString, StatefulInteractiveElement, Styled, Subscription, Window, div,
};
use yard_i18n::{t, t_with};
use yard_shell::{Extension, Page, View};
use yard_ui::{
    ActionRow, Button, Card, CardScroll, Headline, HeadlineSize, IconName, Label, ListItem,
    SectionHeader, Space, TextField, TextInputEvent, Toast, ToastKind, v_flex,
};

mod actions;
gpui::actions!(tour_list, [NextTour, PreviousTour, OpenHighlighted]);
const GROUPS: &[&str] = &[
    "window-and-layout",
    "controls",
    "text-and-input",
    "data-and-files",
    "look-and-language",
    "accessibility",
    "system",
];

pub fn init(cx: &mut App, extension: &Extension) {
    for (locale, strings) in [
        ("en", include_str!("tour_list/en.json")),
        ("vi", include_str!("tour_list/vi.json")),
    ] {
        extension
            .register_strings(cx, locale, strings)
            .expect("valid tour list catalog");
    }
    actions::register(cx, extension);
    extension.bind_keys(
        cx,
        &[
            ("down", Box::new(NextTour), "TourList"),
            ("up", Box::new(PreviousTour), "TourList"),
            ("enter", Box::new(OpenHighlighted), "TourList > TextInput"),
            ("enter", Box::new(OpenHighlighted), "TourList"),
        ],
    );
    let variable = catalog()
        .iter()
        .any(|tour| std::env::var_os(tour.variable).is_some());
    if variable {
        for tour in catalog()
            .iter()
            .filter(|tour| tour.kind == TourKind::Page && std::env::var_os(tour.variable).is_some())
        {
            let _group =
                tracing::info_span!("tour-open", tour = tour.name, via = "variable").entered();
            tracing::debug!("queued startup tab");
        }
        yard_shell::set_startup_pages(
            cx,
            catalog()
                .iter()
                .filter(|tour| {
                    tour.kind == TourKind::Page && std::env::var_os(tour.variable).is_some()
                })
                .map(|tour| tour.page_id.to_owned())
                .collect(),
        );
    }
    if catalog()
        .iter()
        .any(|tour| tour.kind == TourKind::OwnWindow && std::env::var_os(tour.variable).is_some())
    {
        return;
    }
    let owner = extension.clone();
    extension.register_view(
        cx,
        View::new("tours")
            .title_key("tour_list.title")
            .icon(IconName::ListTree.into()),
        move |window, cx| {
            let _group = tracing::debug_span!("tour-list-view").entered();
            let view = cx.new(|cx| {
                let search_placeholder = t(cx, "tour_list.search");
                let search =
                    cx.new(|cx| TextField::new(window, cx).placeholder(search_placeholder.clone()));
                let changes = cx.subscribe(&search, |this: &mut Browser, _, event, cx| {
                    if matches!(event, TextInputEvent::Changed) {
                        this.highlight = None;
                        cx.notify();
                    }
                });
                Browser {
                    owner: owner.clone(),
                    search,
                    search_placeholder,
                    highlight: None,
                    rows: catalog()
                        .iter()
                        .map(|tour| (tour.name, cx.focus_handle()))
                        .collect(),
                    _changes: changes,
                }
            });
            let scroll = cx.new(|_| CardScroll::new(view));
            cx.new(|_| ToursView(scroll)).into()
        },
    );
    if !variable {
        extension.show_view_at_first(cx, "tours");
    }
    extension.register(cx, "tour_list.root", &[], |_, _, _, cx| {
        cx.new(|_| Hint).into()
    });
    extension.place_root(cx, "tour-list-root", "tour_list.root");
}

struct ToursView(Entity<CardScroll>);
impl Render for ToursView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .debug_selector(|| "tour-list".into())
            .child(self.0.clone())
    }
}

struct Hint;
impl Render for Hint {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .debug_selector(|| "tours-hint".into())
                    .child(Label::caption(t(cx, "tour_list.hint")).id("tours-hint")),
            )
    }
}

struct Browser {
    owner: Extension,
    search: Entity<TextField>,
    search_placeholder: SharedString,
    highlight: Option<usize>,
    rows: std::collections::BTreeMap<&'static str, FocusHandle>,
    _changes: Subscription,
}

impl Browser {
    fn navigate(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.matching(cx);
        if rows.is_empty() {
            return;
        }
        let focused = rows
            .iter()
            .position(|tour| self.rows[tour.name].is_focused(window));
        if key == "enter" {
            open(
                &self.owner,
                rows[focused.or(self.highlight).unwrap_or(0)].name,
                "list",
                window,
                cx,
            );
            super::tours::focus(
                rows[focused.or(self.highlight).unwrap_or(0)].name,
                window,
                cx,
            );
        } else {
            self.highlight = Some(match (focused.or(self.highlight), key) {
                (None, _) => 0,
                (Some(at), "down") => (at + 1).min(rows.len() - 1),
                (Some(at), _) => at.saturating_sub(1),
            });
            if let Some(at) = self.highlight {
                window.focus(&self.rows[rows[at].name], cx);
            }
            cx.notify();
        }
    }
    fn matching(&self, cx: &App) -> Vec<&'static Tour> {
        let query = yard_i18n::search_key(self.search.read(cx).text());
        let mut tours: Vec<_> = catalog()
            .iter()
            .filter(|tour| {
                yard_i18n::search_key(&format!("{} {}", tour.title, tour.description))
                    .contains(&query)
            })
            .collect();
        tours.sort_by_key(|tour| {
            (
                GROUPS.iter().position(|group| *group == tour.group),
                tour.title.to_lowercase(),
            )
        });
        tours
    }
}

pub(super) fn open(owner: &Extension, name: &str, via: &str, window: &mut Window, cx: &mut App) {
    let _group = tracing::info_span!("tour-open", tour = name, via).entered();
    // The page's own extension owns opening; the handles are recorded during init.
    super::tours::open(name, owner, window, cx);
}

impl Render for Browser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let search_placeholder = t(cx, "tour_list.search");
        if self.search_placeholder != search_placeholder {
            self.search
                .read(cx)
                .input()
                .clone()
                .update(cx, |input, cx| {
                    input.set_placeholder(search_placeholder.clone(), cx);
                });
            self.search_placeholder = search_placeholder;
        }
        let matches = self.matching(cx);
        let owner = self.owner.clone();
        let weak = cx.weak_entity();
        let search = div()
            .debug_selector(|| "tour-search".into())
            .child(self.search.clone());
        let mut groups = Vec::new();
        for slug in GROUPS {
            let entries: Vec<_> = matches
                .iter()
                .copied()
                .filter(|tour| tour.group == *slug)
                .collect();
            if entries.is_empty() {
                continue;
            }
            let group_label = t(cx, &format!("tour_list.group.{slug}"));
            let selector = format!("tour-group:{slug}");
            let mut group = v_flex()
                .id(*slug)
                .gap(Space::S8.rems(cx))
                .role(Role::Group)
                .aria_label(group_label.clone())
                .debug_selector(move || selector)
                .child(SectionHeader::new(group_label));
            for tour in entries {
                let selector = format!("tour-row:{}", tour.name);
                let tag_selector = format!("tour-tag:{}", tour.name);
                let owner = owner.clone();
                let focus = self.rows[tour.name].clone();
                let tag = if tour.kind == TourKind::OwnWindow {
                    Some(t(cx, "tour_list.own_window"))
                } else if uses_system(tour.name) {
                    Some(t(cx, "tour_list.uses_system"))
                } else {
                    None
                };
                group = group.child(CardScroll::focus_target(yard_ui::production_a11y_element(
                    div()
                        .id(tour.name)
                        .w_full()
                        .tooltip(yard_ui::Tooltip::text(tour.description))
                        .debug_selector(move || selector)
                        .child(
                            ListItem::new(tour.name)
                                .track_focus(&self.rows[tour.name])
                                .aria_label(tour.title)
                                .aria_description(tour.description)
                                .aria_selected(yard_shell::page_is_visible(
                                    window,
                                    cx,
                                    tour.page_id,
                                ))
                                .inset(false)
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(Space::S4.rems(cx))
                                        .child(Label::new(tour.title).id((tour.name, "title")))
                                        .child(
                                            Label::caption(tour.description)
                                                .id((tour.name, "description"))
                                                .truncate(),
                                        ),
                                )
                                .end_slot(div().debug_selector(move || tag_selector).children(
                                    tag.map(|tag| Label::caption(tag).id((tour.name, "tag"))),
                                ))
                                .on_click(move |window, cx| {
                                    focus.focus(window, cx);
                                    open(&owner, tour.name, "list", window, cx)
                                }),
                        ),
                    |_, _, _, _| Vec::new(),
                )));
            }
            groups.push(
                yard_ui::production_a11y_element(group, |_, _, _, _| Vec::new()).into_any_element(),
            );
        }
        v_flex()
            .id("tour-list")
            .w_full()
            .p(Space::S8.rems(cx))
            .child(
                v_flex()
                    .gap(Space::S16.rems(cx))
                    .id("tour-browser-keys")
                    .key_context("TourList")
                    .on_action(cx.listener(|this, _: &NextTour, window, cx| {
                        this.navigate("down", window, cx)
                    }))
                    .on_action(cx.listener(|this, _: &PreviousTour, window, cx| {
                        this.navigate("up", window, cx)
                    }))
                    .on_action(cx.listener(|this, _: &OpenHighlighted, window, cx| {
                        this.navigate("enter", window, cx)
                    }))
                    .capture_key_down(move |event, window, cx| {
                        let key = event.keystroke.key.as_str();
                        if event.keystroke.modifiers != gpui::Modifiers::default()
                            || !matches!(key, "up" | "down" | "enter")
                        {
                            return;
                        }
                        // Fails only when the tour list view is gone.
                        weak.update(cx, |this, cx| {
                            this.navigate(key, window, cx);
                            cx.stop_propagation();
                        })
                        .ok();
                    })
                    .child(search)
                    .child(yard_ui::production_a11y_element(
                        v_flex()
                            .id("tour-list-rows")
                            .gap(Space::S24.rems(cx))
                            .role(Role::List)
                            .aria_label(t(cx, "tour_list.title"))
                            .children(groups)
                            .children(matches.is_empty().then(|| {
                                Label::new(t(cx, "tour_list.empty")).id("tour-list-empty")
                            })),
                        |_, _, _, _| Vec::new(),
                    )),
            )
    }
}

fn uses_system(name: &str) -> bool {
    matches!(
        name,
        "cache_tour"
            | "rich_text_tour"
            | "images_tour"
            | "autostart_tour"
            | "clipboard_dnd_tour"
            | "tray_tour"
            | "notification_tour"
            | "secrets_tour"
            | "printing_tour"
            | "file_dialog_tour"
            | "http_tour"
            | "websocket_tour"
            | "global_shortcuts_tour"
            | "external_open_tour"
            | "dock_taskbar_tour"
            | "window_options_tour"
            | "system_events_tour"
    )
}

pub fn register_run_page(cx: &mut App, extension: &Extension, name: &'static str) {
    let tour = catalog()
        .iter()
        .find(|tour| tour.name == name)
        .expect("catalog tour");
    let owner = extension.clone();
    extension.register_page(
        cx,
        Page::new(tour.page_id)
            .title(tour.title)
            .restore_span(move || tracing::info_span!("tour-open", tour = name, via = "restore")),
        move |_, cx| {
            let card = cx.new(|_| OwnWindow {
                tour,
                owner: owner.clone(),
            });
            cx.new(|_| CardScroll::new(card).with_title(move |_| tour.title.into()))
                .into()
        },
    );
}
struct OwnWindow {
    tour: &'static Tour,
    owner: Extension,
}
impl Render for OwnWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        Card::new()
            .child(Headline::new(self.tour.title).size(HeadlineSize::Small))
            .child(Label::new(self.tour.description).id((self.tour.name, "description")))
            .children(self.tour.cases.iter().map(|case| {
                let tour = self.tour;
                let case = *case;
                let owner = self.owner.clone();
                let selector = format!("tour-run:{}:{case}", tour.name);
                CardScroll::reveal_group(
                    v_flex()
                        .gap(Space::S8.rems(cx))
                        .child(SectionHeader::new(case))
                        .child(
                            Label::caption(super::tours::case_description(cx, tour.name, case))
                                .id((tour.name, case, "instructions")),
                        )
                        .child(
                            ActionRow::new().child(CardScroll::focus_target(
                                div().debug_selector(move || selector).child(
                                    Button::new(
                                        case,
                                        t_with(cx, "tour_list.run_named", &[("case", case)]),
                                    )
                                    .on_click(
                                        move |window, cx| {
                                            if let Err(error) = super::tours::run(tour, case, cx) {
                                                owner.show_toast(
                                                    Toast::new(ToastKind::Error, error.to_string()),
                                                    window,
                                                    cx,
                                                );
                                            }
                                        },
                                    ),
                                ),
                            )),
                        ),
                )
            }))
    }
}
