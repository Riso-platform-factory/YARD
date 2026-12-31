use super::*;
use gpui::Entity;
use yard_ui::{
    Card, CardScroll, Headline, HeadlineSize, Label, SectionHeader, TextColor, TextField,
};

pub(super) fn init(cx: &mut App, ext: &shell::Extension) {
    ext.register(cx, "layout_tour.tab_focus", &[], |node, _, window, cx| {
        let title = match node.as_str() {
            "a" => "Contact A",
            "b" => "Contact B",
            _ => "Plain card",
        };
        let fields = (node.as_str() != "plain").then(|| {
            ["Name", "Email"].map(|label| cx.new(|cx| TextField::new(window, cx).label(label)))
        });
        let card = cx.new(|_| FocusCard { title, fields });
        cx.new(|_| CardScroll::new(card).with_title(move |_| title.into()))
            .into()
    });
    ext.register_title::<CardScroll>(cx, "layout_tour.tab_focus");
    place_root(ext, cx, "tabs", "yard.tabs");
    for node in ["a", "b", "plain"] {
        ext.place(cx, node, "layout_tour.tab_focus", "tabs", "children");
    }
}

struct FocusCard {
    title: &'static str,
    fields: Option<[Entity<TextField>; 2]>,
}

impl Render for FocusCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tracing::trace!("rendering tab focus card");
        let hint = if self.fields.is_some() {
            "Type in Email, switch tabs, then return and keep typing."
        } else {
            "This card has no fields. The tabs keep keyboard focus."
        };
        Card::new()
            .child(Headline::new("Tab focus").size(HeadlineSize::Small))
            .child(Label::caption(hint).color(TextColor::Muted))
            .children(self.fields.as_ref().map(|fields| {
                CardScroll::reveal_group(
                    yard_ui::v_flex()
                        .gap(yard_ui::Space::S8.rems(cx))
                        .child(SectionHeader::new(self.title))
                        .children(fields.iter().cloned().map(CardScroll::focus_target)),
                )
            }))
    }
}
