use gpui::{
    TestAppContext,
    accesskit::{Live, Node, NodeId, TreeUpdate},
};
use yard_test::TestApp;

use gpui::{
    App, AppContext, Global, InteractiveElement, IntoElement, ParentElement, Role,
    StatefulInteractiveElement, Styled,
};
use yard_shell::Extension;

use yard_ui::{Button, v_flex};

#[cfg(target_os = "macos")]
const TOGGLE_KEY: &str = "cmd-shift-p";
#[cfg(not(target_os = "macos"))]
const TOGGLE_KEY: &str = "ctrl-shift-p";

gpui::actions!(palette_nav_test, [Quest, Quiet]);

#[derive(Default)]
struct ProbeState {
    runs: Vec<&'static str>,
    bg_clicks: usize,
}

impl Global for ProbeState {}

struct ProbeCard {
    node: String,
}

impl gpui::Render for ProbeCard {
    fn render(&mut self, _: &mut gpui::Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let mut card = v_flex()
            .id("probe-card")
            .role(Role::Group)
            .debug_selector(|| format!("CARD-{}", self.node))
            .size_full()
            .p_2()
            .child(Button::new("bg-btn", "Background").on_click(|_, cx| {
                cx.default_global::<ProbeState>().bg_clicks += 1;
            }));
        if let Some(handle) = yard_shell::focus_handle(cx, &self.node) {
            card = card
                .track_focus(&handle)
                .key_context("palette_nav_test")
                .on_action(|_: &Quest, _, cx| {
                    cx.default_global::<ProbeState>().runs.push("quest");
                })
                .on_action(|_: &Quiet, _, cx| {
                    cx.default_global::<ProbeState>().runs.push("quiet");
                });
        }
        card
    }
}

fn probe_extension(cx: &mut App, ext: &Extension) {
    cx.default_global::<ProbeState>();
    ext.register(cx, "palette_nav_test.card", &[], |node, _, _, cx| {
        cx.new(|_| ProbeCard {
            node: node.to_string(),
        })
        .into()
    });
    ext.place_root(cx, "root", "yard.row");
    ext.place(cx, "a", "palette_nav_test.card", "root", "children");
}

fn node(tree: &TreeUpdate, id: NodeId) -> &Node {
    &tree
        .nodes
        .iter()
        .find(|(candidate, _)| *candidate == id)
        .expect("referenced node exists")
        .1
}

fn descendant(tree: &TreeUpdate, parent: NodeId, target: NodeId) -> bool {
    node(tree, parent)
        .children()
        .iter()
        .any(|child| *child == target || descendant(tree, *child, target))
}

fn selected(tree: &TreeUpdate) -> NodeId {
    let focused = node(tree, tree.focus);
    let active = focused
        .active_descendant()
        .expect("focused search exposes selected command");
    assert!(
        descendant(tree, tree.focus, active),
        "command must descend from focused search control"
    );
    let option = node(tree, active);
    assert_eq!(option.role(), Role::ListBoxOption);
    assert_eq!(option.is_selected(), Some(true));
    assert!(option.label().is_some_and(|label| !label.is_empty()));
    active
}

type Announcement = (NodeId, Option<String>, Option<String>);

// A live-region consumer announces a new or changed status payload. Stable
// node identity and payload on subsequent frames must produce no new event.
fn announcements(tree: &TreeUpdate) -> Vec<Announcement> {
    tree.nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::Status && node.live() == Some(Live::Polite))
        .map(|(id, node)| {
            (
                *id,
                node.label().map(str::to_owned),
                node.value().map(str::to_owned),
            )
        })
        .collect()
}

#[gpui::test]
fn focused_query_announces_current_selection_after_navigation_filter_and_empty_results(
    cx: &mut TestAppContext,
) {
    let app = TestApp::builder()
        .extension("command_palette", command_palette::init)
        .extension("palette_nav_test", probe_extension)
        .boot(cx);
    let mut visual = app.visual(cx);
    let bounds = visual.debug_bounds("CARD-a").unwrap();
    visual.simulate_click(bounds.center(), gpui::Modifiers::default());
    app.draw(cx);
    visual.simulate_keystrokes(TOGGLE_KEY);
    app.draw(cx);
    let snapshot = |visual: &mut gpui::VisualTestContext| {
        visual.update(|window, cx| {
            // This accessor must capture the synthetic nodes published by
            // TextInput's render path, rather than rebuild the options here.
            command_palette::palette_input_a11y_nodes(window, cx).expect("live input snapshot")
        })
    };
    let initial = snapshot(&mut visual);
    let first = selected(&initial);
    visual.simulate_keystrokes("down");
    app.draw(cx);
    let moved = snapshot(&mut visual);
    assert_eq!(initial.focus, moved.focus);
    assert_ne!(selected(&moved), first);
    visual.simulate_input("quest");
    app.draw(cx);
    let filtered = snapshot(&mut visual);
    let active = selected(&filtered);
    assert!(
        node(&filtered, active)
            .label()
            .unwrap()
            .to_lowercase()
            .contains("quest")
    );
    visual.simulate_input("zzzzzzzzzz");
    app.draw(cx);
    let empty = snapshot(&mut visual);
    assert_eq!(initial.focus, empty.focus);
    assert!(
        node(&empty, empty.focus).active_descendant().is_none(),
        "empty results must clear the stale active descendant"
    );
    let no_matches = visual.update(|_, cx| yard_i18n::t(cx, "command_palette.empty").to_string());
    let before_announcements = announcements(&filtered);
    let empty_announcements = announcements(&empty);
    let new_announcements: Vec<_> = empty_announcements
        .iter()
        .filter(|event| !before_announcements.contains(event))
        .collect();
    assert_eq!(
        new_announcements.len(),
        1,
        "announce no matches exactly once"
    );
    let (status_id, label, value) = new_announcements[0];
    assert!(
        label.as_deref() == Some(no_matches.as_str())
            || value.as_deref() == Some(no_matches.as_str()),
        "status must announce the visible no-matches message: {new_announcements:?}"
    );
    assert!(descendant(&empty, empty.focus, *status_id));
    assert!(
        !empty
            .nodes
            .iter()
            .any(|(_, node)| node.role() == Role::ListBoxOption)
    );
    for _ in 0..2 {
        visual.update(|window, _| window.refresh());
        app.draw(cx);
        let redrawn = snapshot(&mut visual);
        assert_eq!(
            announcements(&redrawn),
            empty_announcements,
            "unchanged redraw must retain status identity and payload without another announcement"
        );
    }
}
