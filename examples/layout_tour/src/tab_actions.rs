use super::*;
use gpui::{DismissEvent, Entity, EventEmitter, FocusHandle, Focusable};
use std::cell::Cell;
use yard_ui::{Card, CardScroll, Headline, HeadlineSize, SectionHeader, StatusLine};

gpui::actions!(layout_tour, [CountTabAction]);

pub(super) fn init(cx: &mut App, ext: &shell::Extension) {
    let count = cx.new(|_| Count(0));
    let hidden = Rc::new(Cell::new(false));
    let model = count.clone();
    ext.on_action(cx, move |_: &CountTabAction, _, cx| {
        model.update(cx, |count, cx| {
            count.0 += 1;
            tracing::debug!(count = count.0, "counted");
            cx.notify();
        });
        cx.refresh_windows();
    });
    ext.register(cx, "layout_tour.tab_actions", &[], move |node, _, _, cx| {
        let card = cx.new(|_| ActionCard {
            node: node.to_string(),
            count: count.clone(),
        });
        let title = format!("Tabs bar actions: {node}");
        cx.new(|_| CardScroll::new(card).with_title(move |_| title.clone().into()))
            .into()
    });
    ext.register_title::<CardScroll>(cx, "layout_tour.tab_actions");
    ext.place_root(cx, "tabs", "yard.tabs");
    for node in ["a", "b", "c"] {
        ext.place(cx, node, "layout_tour.tab_actions", "tabs", "children");
    }
    ext.register_item(
        cx,
        shell::Item::new("tab-actions-count")
            .at(shell::Bar::tabs("tabs"))
            .icon(yard_ui::IconName::Plus.into())
            .tooltip("Count")
            .order(0)
            .on_click(shell::Click::action(CountTabAction)),
    );
    let handle = ext.clone();
    ext.register_item(
        cx,
        shell::Item::new("tab-actions-options")
            .at(shell::Bar::tabs("tabs"))
            .icon(yard_ui::IconName::Ellipsis.into())
            .text("Options")
            .order(1)
            .on_click(shell::Click::popup(move |_, cx| {
                cx.new(|cx| Options {
                    ext: handle.clone(),
                    hidden: hidden.clone(),
                    focus: cx.focus_handle(),
                })
                .into()
            })),
    );
    ext.register_item(
        cx,
        shell::Item::new("tab-actions-nowhere")
            .at(shell::Bar::tabs("nowhere"))
            .text("Nowhere"),
    );
}

struct ActionCard {
    node: String,
    count: Entity<Count>,
}

impl Render for ActionCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tracing::trace!(node = self.node, "rendering tab actions card");
        let node = self.node.clone();
        let count = self.count.read(cx).0;
        Card::new()
            .debug_selector(move || format!("CARD-{node}"))
            .child(Headline::new("Tabs bar actions").size(HeadlineSize::Small))
            .child(
                yard_ui::Label::new("Use Count, then open Options to hide or show it.")
                    .color(yard_ui::TextColor::Muted),
            )
            .children((self.node == "a").then(|| {
                yard_ui::v_flex()
                    .gap(yard_ui::Space::S8.rems(cx))
                    .debug_selector(move || format!("COUNT-a-{count}"))
                    .child(SectionHeader::new("Count"))
                    .child(StatusLine::new(format!("Count: {count}")))
            }))
    }
}

struct Options {
    ext: shell::Extension,
    hidden: Rc<Cell<bool>>,
    focus: FocusHandle,
}
impl Focusable for Options {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
impl EventEmitter<DismissEvent> for Options {}
impl Render for Options {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tracing::trace!("rendering tab actions options");
        let hidden = self.hidden.get();
        let popup = cx.entity().downgrade();
        let selector = if hidden {
            "tab-actions-show-count"
        } else {
            "tab-actions-hide-count"
        };
        yard_ui::raised_frame(div(), cx)
            .id("tab-actions-options")
            .track_focus(&self.focus)
            .child(
                Card::new()
                    .child(Headline::new("Options").size(HeadlineSize::Small))
                    .child(SectionHeader::new("Count item"))
                    .child(
                        div().debug_selector(move || selector.into()).child(
                            yard_ui::Button::new(
                                selector,
                                if hidden { "Show Count" } else { "Hide Count" },
                            )
                            .on_click(move |_, cx| {
                                let _ = popup.update(cx, |options, cx| {
                                    options.hidden.set(!hidden);
                                    options
                                        .ext
                                        .set_item_hidden(cx, "tab-actions-count", !hidden);
                                    cx.notify();
                                });
                            }),
                        ),
                    ),
            )
    }
}
