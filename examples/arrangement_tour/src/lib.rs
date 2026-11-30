use gpui::{App, AppContext, Context, IntoElement, Render, Window};
use yard_shell::Extension;
use yard_ui::Label;

pub fn init(cx: &mut App, ext: &Extension) {
    let preset = std::env::var("ARRANGEMENT_TOUR");
    let Ok(preset @ ("default" | "status-inset" | "panel-justify" | "panel-left" | "refused")) =
        preset.as_deref()
    else {
        return;
    };
    let _group = tracing::info_span!("arrangement-tour-init", preset).entered();
    ext.register(cx, "arrangement_tour.item", &[], |node, _, _, cx| {
        let label = match node.as_str() {
            "arrangement-primary" => "Primary",
            "arrangement-editor" => "Editor",
            "arrangement-panel" => "Panel",
            "arrangement-secondary" => "Secondary",
            "arrangement-title" => "Arrangement tour",
            "arrangement-status-left" => "Status left",
            _ => "Status right",
        };
        cx.new(|_| Item(label)).into()
    });
    let component = "arrangement_tour.item";
    ext.place_root(cx, "arrangement-editor", component);
    for (id, parent, slot) in [
        ("arrangement-primary", "yard-primary-side-bar", "children"),
        ("arrangement-panel", "yard-panel", "children"),
        (
            "arrangement-secondary",
            "yard-secondary-side-bar",
            "children",
        ),
        ("arrangement-title", "title_bar", "center"),
        ("arrangement-status-left", "status_bar", "left"),
        ("arrangement-status-right", "status_bar", "right"),
    ] {
        ext.place(cx, id, component, parent, slot);
    }
    ext.set_hidden(cx, "yard-panel", false);
    ext.set_hidden(cx, "yard-secondary-side-bar", false);
    tracing::debug!("placed the tour items");
}

struct Item(&'static str);

impl Render for Item {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Label::new(self.0)
    }
}
