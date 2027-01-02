#![cfg(feature = "dev")]

use gpui::{
    App, AppContext, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, ParentElement, Render, Role, StatefulInteractiveElement,
    Styled, WeakEntity, Window, WindowId, div, rems,
};
use std::{collections::BTreeMap, time::Duration};
use tracing::Instrument;
use yard_shell::{
    Bar, Click, End, Extension, Item, Page, PageBars, Side, SideBar, Tab, Tabs, View,
};
use yard_ui::{
    ActionRow, Button, Card, CardScroll, Headline, HeadlineSize, IconName, Label, LabelSize, List,
    ListHeader, ListItem, SectionHeader, Space, StatusLine, TextColor, TextField, TextInput,
    v_flex,
};

gpui::actions!(window_bars_tour, [OpenWorkspace, ToggleSearch, FocusSearch]);

const WORKSPACE: &str = "workspace";
const SEARCH_VIEW: &str = "search";

const LONG_ITEM: &str = "tour-status-center";
const LONG_ITEM_TEXT: &str = "Status Bar · Middle, a text that is too long for its place";

const ITEMS: [(&str, Bar, &str); 6] = [
    ("tour-title-left", Bar::Title(Side::Left), "Toggle Search"),
    (
        "tour-title-center",
        Bar::Title(Side::Center),
        "Title Bar · Middle",
    ),
    ("tour-title-right", Bar::Title(Side::Right), "Focus Search"),
    (
        "tour-status-left",
        Bar::Status(Side::Left),
        "Status Bar · Left",
    ),
    (LONG_ITEM, Bar::Status(Side::Center), LONG_ITEM_TEXT),
    (
        "tour-status-right",
        Bar::Status(Side::Right),
        "Status Bar · Right",
    ),
];

/// The item whose popup holds a list.
const LIST_ITEM: &str = "tour-status-left";
/// The item whose text counts seconds.
const TICKING_ITEM: &str = "tour-status-right";
/// The title bar item that toggles the "Search" view.
const TOGGLE_SEARCH_ITEM: &str = "tour-title-left";
/// The title bar item that focuses the "Search" view.
const FOCUS_SEARCH_ITEM: &str = "tour-title-right";

const POPUPS: [(&str, &str, &[&str]); 2] = [
    (
        LIST_ITEM,
        "Recent Files",
        &["main.rs", "shell.rs", "items.rs", "README.md"],
    ),
    (TICKING_ITEM, "Elapsed", &["Seconds", "Minutes"]),
];

fn popup_click(title: &'static str, rows: &'static [&'static str]) -> Click {
    Click::popup(move |_, cx| cx.new(|cx| TourPopup::new(title, rows, cx)).into())
}

pub fn init(cx: &mut App, ext: &Extension) {
    if !matches!(
        std::env::var("WINDOW_BARS_TOUR").as_deref(),
        Ok("plain" | "joined")
    ) {
        return;
    }
    let _group = tracing::info_span!("window-bars-tour-register").entered();
    cx.set_global(SearchViews::default());
    for (side, id, title, icon) in [
        (SideBar::Right, "explorer", "Explorer", IconName::Check),
        (SideBar::Right, "outline", "Outline", IconName::Info),
        (SideBar::Left, "tasks", "Tasks", IconName::Check),
    ] {
        ext.register_view(
            cx,
            View::new(id).at(side).title(title).icon(icon.into()),
            move |_, cx| cx.new(|_| TourLabel { title }).into(),
        );
    }
    ext.register_view(
        cx,
        View::new(SEARCH_VIEW)
            .at(SideBar::Left)
            .title("Search")
            .icon(IconName::Info.into())
            .on_visible(|visible, window, cx| {
                if !visible {
                    return;
                }
                let id = window.window_handle().window_id();
                let view = cx
                    .try_global::<SearchViews>()
                    .and_then(|views| views.0.get(&id).cloned());
                if let Some(view) = view {
                    view.update(cx, |search, cx| {
                        search.shown += 1;
                        cx.notify();
                    })
                    .ok(); // The Search view is dropped when its window closes.
                }
            }),
        |window, cx| {
            let view = cx.new(|cx| SearchView::new(window, cx));
            let id = window.window_handle().window_id();
            cx.default_global::<SearchViews>()
                .0
                .insert(id, view.downgrade());
            view.into()
        },
    );
    ext.set_view_badge(cx, "tasks", Some(3));
    for (id, bar, title) in ITEMS {
        let mut item = Item::new(id).at(bar).text(title);
        if id != LONG_ITEM {
            item = item.tooltip(title);
        }
        if let Some((_, popup_title, rows)) = POPUPS.iter().find(|(popup_id, _, _)| *popup_id == id)
        {
            item = item.on_click(popup_click(popup_title, rows));
        } else if id == TOGGLE_SEARCH_ITEM {
            item = item.on_click(Click::action(ToggleSearch));
        } else if id == FOCUS_SEARCH_ITEM {
            item = item.on_click(Click::action(FocusSearch));
        }
        ext.register_item(cx, item);
    }
    let toggle_ext = ext.clone();
    ext.on_action(cx, move |_: &ToggleSearch, window, cx| {
        toggle_ext.toggle_view(window, cx, SEARCH_VIEW);
    });
    let focus_ext = ext.clone();
    ext.on_action(cx, move |_: &FocusSearch, window, cx| {
        focus_ext.focus_view(window, cx, SEARCH_VIEW);
    });
    ext.register_item(
        cx,
        Item::new("tour-activity")
            .at(Bar::Activity(End::Top))
            .icon(IconName::Plus.into())
            .tooltip("Workspace")
            .on_click(Click::action(OpenWorkspace)),
    );
    ext.register_item(
        cx,
        Item::new("tour-status-view")
            .at(Bar::Status(Side::Right))
            .text("Window Open")
            .tooltip("How long this window has been open")
            .view(|window, cx| cx.new(|cx| Elapsed::new(window, cx)).into()),
    );
    register_workspace(cx, ext);
    let ext = ext.clone();
    cx.spawn(async move |cx| {
        let mut seconds = 0u64;
        loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            seconds += 1;
            cx.update(|cx| {
                let _group = tracing::debug_span!("window-bars-tour-update", seconds).entered();
                ext.update_item(cx, TICKING_ITEM, |item| {
                    item.text(format!("Status Bar · Right · {seconds}s"))
                });
            });
        }
    })
    .detach();
}

struct Elapsed {
    opened: std::time::Instant,
}

impl Elapsed {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let group = tracing::info_span!("window-bars-tour-clock");
        let opened = cx.background_executor().now();
        cx.spawn_in(window, async move |view, cx| {
            async move {
                tracing::debug!("started");
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    if view.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            }
            .instrument(group)
            .await
        })
        .detach();
        Self { opened }
    }
}

impl Render for Elapsed {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let seconds = cx
            .background_executor()
            .now()
            .duration_since(self.opened)
            .as_secs();
        tracing::trace!(seconds, "rendering elapsed window time");
        Label::new(format!("Open {seconds}s"))
            .size(LabelSize::Small)
            .truncate()
    }
}

#[derive(Default)]
struct SearchViews(BTreeMap<WindowId, WeakEntity<SearchView>>);

impl gpui::Global for SearchViews {}

struct SearchView {
    input: Entity<TextInput>,
    shown: usize,
}

impl SearchView {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextInput::new(window, cx).placeholder("Search"));
        Self { input, shown: 0 }
    }
}

impl Render for SearchView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.input.focus_handle(cx).is_focused(window);
        v_flex()
            .id("window-bars-tour-search")
            .size_full()
            .p(Space::S8.rems(cx))
            .gap(Space::S4.rems(cx))
            .child(TextField::frame(focused, cx).child(self.input.clone()))
            .child(
                Label::new(format!("Shown: {}", self.shown))
                    .size(LabelSize::Small)
                    .color(TextColor::Muted),
            )
    }
}

struct TourLabel {
    title: &'static str,
}

impl Render for TourLabel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_1()
            .border_1()
            .border_color(yard_ui::palette(cx).border)
            .child(Label::new(self.title))
    }
}

/// A popup holding a list. Choosing a row closes it.
struct TourPopup {
    title: &'static str,
    rows: Vec<(&'static str, FocusHandle)>,
}

impl TourPopup {
    fn new(title: &'static str, rows: &[&'static str], cx: &mut Context<Self>) -> Self {
        Self {
            title,
            rows: rows.iter().map(|&row| (row, cx.focus_handle())).collect(),
        }
    }
}

impl Focusable for TourPopup {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.rows[0].1.clone()
    }
}

impl EventEmitter<DismissEvent> for TourPopup {}

impl Render for TourPopup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let popup = cx.entity().downgrade();
        let rows = self.rows.iter().map(|&(row, ref focus)| {
            let popup = popup.clone();
            ListItem::new(row)
                .track_focus(focus)
                .aria_role(Role::ListBoxOption)
                .aria_label(row)
                .child(Label::new(row))
                .on_click(move |_, cx| {
                    let _group = tracing::info_span!("window-bars-tour-choose", row).entered();
                    tracing::debug!("chosen");
                    // The popup may already have closed.
                    popup.update(cx, |_, cx| cx.emit(DismissEvent)).ok();
                })
        });
        div()
            .id("window-bars-tour-popup")
            .w(rems(14.))
            .p_1()
            .child(ListHeader::new(self.title))
            .child(List::navigation(
                v_flex()
                    .id("window-bars-tour-popup-list")
                    .role(Role::ListBox)
                    .aria_label(self.title)
                    .children(rows),
                false,
            ))
    }
}

/// The tabs of the "Workspace" page, shared by every window.
struct Workspace {
    tabs: Vec<(&'static str, bool)>,
    selected: &'static str,
}

impl gpui::Global for Workspace {}

fn register_workspace(cx: &mut App, ext: &Extension) {
    cx.set_global(Workspace {
        tabs: vec![("a.rs", false), ("b.rs", false), ("c.rs", true)],
        selected: "a.rs",
    });
    let page_ext = ext.clone();
    ext.register_page(
        cx,
        Page::new(WORKSPACE).title("Workspace"),
        move |window, cx| {
            let ext = page_ext.clone();
            let card = cx.new(|_| WorkspacePage { ext: ext.clone() });
            let view = cx.new(|_| CardScroll::new(card));
            // The page claims the bars as its view is built, also when the
            // session restores it.
            claim_bars(&ext, window, cx);
            view.into()
        },
    );
    let open_ext = ext.clone();
    ext.on_action(cx, move |_: &OpenWorkspace, window, cx| {
        open_ext.open_page(window, cx, WORKSPACE);
    });
}

/// Claims the bars from the shared tabs in this window, then in every other
/// window, so that a change in one shows in all.
fn claim_everywhere(ext: &Extension, window: &mut Window, cx: &mut App) {
    claim_bars(ext, window, cx);
    let current = window.window_handle().window_id();
    let ext = ext.clone();
    cx.defer(move |cx| {
        for handle in cx.windows() {
            if handle.window_id() != current
                && let Some(shell) = handle.downcast::<yard_shell::Shell>()
            {
                let _ = shell.update(cx, |_, window, cx| claim_bars(&ext, window, cx));
            }
        }
    });
}

/// The page claims the status bar's middle with its document tabs.
fn claim_bars(ext: &Extension, window: &mut Window, cx: &mut App) {
    let workspace = cx.global::<Workspace>();
    let selected = workspace.selected;
    let tabs = workspace.tabs.iter().map(|&(id, closable)| {
        let tab = Tab::new(id, id).edited(id == "b.rs");
        if closable { tab.closable() } else { tab }
    });
    let select_ext = ext.clone();
    let close_ext = ext.clone();
    let tabs = Tabs::new(tabs)
        .selected(selected)
        .on_select(move |id, window, cx| {
            let _group = tracing::info_span!("window-bars-tour-select", tab = id).entered();
            let workspace = cx.global_mut::<Workspace>();
            if let Some(&(tab, _)) = workspace.tabs.iter().find(|(tab, _)| *tab == id) {
                workspace.selected = tab;
            }
            tracing::debug!("selected");
            claim_everywhere(&select_ext, window, cx);
        })
        .on_close(move |id, window, cx| {
            let _group = tracing::info_span!("window-bars-tour-close-tab", tab = id).entered();
            let workspace = cx.global_mut::<Workspace>();
            workspace.tabs.retain(|(tab, _)| *tab != id);
            if workspace.selected == id {
                workspace.selected = workspace.tabs.first().map_or("", |(tab, _)| *tab);
            }
            tracing::debug!("closed");
            claim_everywhere(&close_ext, window, cx);
        });
    ext.set_page_bars(window, cx, WORKSPACE, PageBars::new().status_bar(tabs));
}

/// The "Workspace" page: its title, the selected tab, and a button that closes it.
struct WorkspacePage {
    ext: Extension,
}

impl Render for WorkspacePage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let workspace = cx.global::<Workspace>();
        let selected = workspace.selected;
        let tab_count = workspace.tabs.len();
        let ext = self.ext.clone();
        Card::new()
            .debug_selector(|| "window-bars-tour-card".into())
            .child(
                div()
                    .debug_selector(|| "window-bars-tour-title".into())
                    .child(Headline::new("Workspace").size(HeadlineSize::Small)),
            )
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "window-bars-tour-group-0".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("Page controls")
                            .debug_selector("window-bars-tour-group-0-heading"),
                    )
                    .child(
                        ActionRow::new().child(CardScroll::focus_target(
                            Button::new("close-workspace", "Close page")
                                .on_click(move |window, cx| ext.close_page(window, cx, WORKSPACE)),
                        )),
                    )
                    .child(
                        v_flex()
                            .debug_selector(|| "window-bars-tour-group-0-status".into())
                            .gap(Space::S4.rems(cx))
                            .child(StatusLine::new(if selected.is_empty() {
                                "No tab".to_owned()
                            } else {
                                format!("Tab: {selected}")
                            }))
                            .child(StatusLine::new(format!("Open tabs: {tab_count}"))),
                    ),
            ))
    }
}
