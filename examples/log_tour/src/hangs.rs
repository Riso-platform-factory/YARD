use gpui::{
    App, AppContext, Context, InteractiveElement, IntoElement, ParentElement, Render, Styled,
    WeakEntity, Window, div,
};
use yard_shell::{CopyFrameTiming, Extension};
use yard_ui::{
    ActionRow, Button, Card, CardScroll, Headline, HeadlineSize, SectionHeader, Space, StatusLine,
    v_flex,
};

const TITLE: &str = "Hangs and frame timing";

pub(super) fn register(cx: &mut App, ext: &Extension) {
    ext.register(cx, "log_tour.hangs", &[], |_, _, _, cx| {
        let card = cx.new(|_| Hangs { resumed: false });
        cx.new(|_| CardScroll::new(card).with_title(|_| TITLE.into()))
            .into()
    });
    ext.register_title::<CardScroll>(cx, "log_tour.hangs");
    ext.place_root(cx, "log-tour-hangs", "log_tour.hangs");
}

struct Hangs {
    resumed: bool,
}

#[allow(
    clippy::disallowed_methods,
    reason = "the fixture deliberately hangs the UI thread"
)]
fn block_ui(card: WeakEntity<Hangs>, cx: &mut App) {
    // A foreground task gives the journal this location as the cause of the stall.
    cx.spawn(async move |cx| {
        let _group = tracing::info_span!("log-tour-hang").entered();
        std::thread::sleep(std::time::Duration::from_secs(6));
        if let Some(card) = card.upgrade() {
            card.update(cx, |card, cx| {
                card.resumed = true;
                cx.notify();
            });
        }
    })
    .detach();
}

impl Render for Hangs {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let card = cx.weak_entity();
        let block = Button::new("log-tour-hangs-block", "Block the UI for 6 seconds")
            .on_click(move |_, cx| block_ui(card.clone(), cx));
        let copy = Button::new(
            "log-tour-hangs-copy",
            yard_i18n::t(cx, "yard_shell.frame_timing.copy"),
        )
        .on_click(|window, cx| window.dispatch_action(Box::new(CopyFrameTiming), cx));
        let status = if self.resumed {
            "The UI has resumed. Check the diagnostic log for a hang warning."
        } else {
            "Blocking pauses the entire window. Save your work first."
        };
        Card::new()
            .child(Headline::new(TITLE).size(HeadlineSize::Small))
            .child(CardScroll::reveal_group(
                v_flex()
                    .gap(Space::S8.rems(cx))
                    .child(SectionHeader::new("Foreground stall"))
                    .child(
                        ActionRow::new()
                            .child(CardScroll::focus_target(
                                div()
                                    .debug_selector(|| "log-tour-hangs-block".into())
                                    .child(block),
                            ))
                            .child(CardScroll::focus_target(
                                div()
                                    .debug_selector(|| "log-tour-hangs-copy".into())
                                    .child(copy),
                            )),
                    )
                    .child(StatusLine::new(status)),
            ))
    }
}
