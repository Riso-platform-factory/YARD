use gpui::{App, AppContext, Context, IntoElement, Render, Window};
use yard_shell::Extension;
use yard_ui::{Button, ButtonSize, Label};

gpui::actions!(arrangement_tour, [DumpAccessibilityTree]);

pub fn init(cx: &mut App, ext: &Extension) {
    let preset = std::env::var("ARRANGEMENT_TOUR");
    let Ok(
        preset @ ("default" | "status-inset" | "panel-justify" | "panel-left" | "refused" | "orca"),
    ) = preset.as_deref()
    else {
        return;
    };
    let _group = tracing::info_span!("arrangement-tour-init", preset).entered();
    let orca = preset == "orca";
    if orca {
        ext.on_action(cx, |_: &DumpAccessibilityTree, window, _| dump_tree(window));
        let key = if cfg!(target_os = "macos") {
            "cmd-shift-f12"
        } else {
            "ctrl-shift-f12"
        };
        ext.bind_keys(cx, &[(key, Box::new(DumpAccessibilityTree), "Shell")]);
    }
    ext.register(cx, "arrangement_tour.item", &[], move |node, _, _, cx| {
        let item = match node.as_str() {
            "arrangement-title" if orca => Item::Dump,
            "arrangement-status-right" if orca => Item::TogglePanel,
            node => Item::Label(match node {
                "arrangement-primary" => "Primary",
                "arrangement-editor" => "Editor",
                "arrangement-panel" => "Panel",
                "arrangement-secondary" => "Secondary",
                "arrangement-title" => "Arrangement tour",
                "arrangement-status-left" => "Status left",
                _ => "Status right",
            }),
        };
        cx.new(|_| item).into()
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

fn dump_tree(window: &Window) {
    let _group = tracing::info_span!("arrangement-tour-dump").entered();
    if let Some(tree) = window
        .debug_a11y_tree_json()
        .filter(|_| window.is_a11y_active())
    {
        println!("ARRANGEMENT_A11Y_BEGIN\n{tree}\nARRANGEMENT_A11Y_END");
    } else {
        tracing::info!(reason = "no assistive technology is active", "dump refused");
    }
}

enum Item {
    Label(&'static str),
    Dump,
    TogglePanel,
}

impl Render for Item {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        match self {
            Self::Label(label) => Label::new(*label).into_any_element(),
            Self::Dump => Button::new("dump-tree", "Dump accessibility tree")
                .size(ButtonSize::Compact)
                .on_click(|window, _| dump_tree(window))
                .into_any_element(),
            Self::TogglePanel => Button::new("toggle-panel", "Toggle panel")
                .size(ButtonSize::Compact)
                .on_click(|window, cx| {
                    window.dispatch_action(Box::new(yard_shell::TogglePanel), cx)
                })
                .into_any_element(),
        }
    }
}
