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

fn input(tree: &TreeUpdate) -> NodeId {
    let inputs: Vec<_> = tree
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::TextInput)
        .collect();
    assert_eq!(inputs.len(), 1, "palette exposes one search input");
    inputs[0].0
}

fn selected(tree: &TreeUpdate) -> NodeId {
    let input_id = input(tree);
    let active = node(tree, input_id)
        .active_descendant()
        .expect("search exposes selected command");
    let listboxes: Vec<_> = tree
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::ListBox)
        .collect();
    assert_eq!(listboxes.len(), 1, "palette exposes one results listbox");
    let (listbox_id, listbox) = listboxes[0];
    assert_eq!(listbox.size_of_set(), Some(listbox.children().len()));
    let options: Vec<_> = tree
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::ListBoxOption)
        .collect();
    assert_eq!(options.len(), listbox.children().len());
    let mut ids = std::collections::HashSet::new();
    let mut names = std::collections::HashSet::new();
    for (id, option) in &options {
        assert!(ids.insert(*id), "option must be published only once");
        let name = option.label().expect("command has an accessible name");
        assert!(!name.is_empty());
        assert!(names.insert(name), "command must have only one option");
        let parents: Vec<_> = tree
            .nodes
            .iter()
            .filter(|(_, parent)| parent.children().contains(id))
            .map(|(id, _)| id)
            .collect();
        assert_eq!(parents, vec![listbox_id], "listbox owns each option");
        assert!(!descendant(tree, input_id, *id));
        assert_eq!(
            option.position_in_set(),
            Some(
                listbox
                    .children()
                    .iter()
                    .position(|child| child == id)
                    .unwrap()
            )
        );
    }
    let selected: Vec<_> = options
        .iter()
        .filter(|(_, option)| option.is_selected() == Some(true))
        .collect();
    assert_eq!(selected.len(), 1, "exactly one option is selected");
    assert_eq!(
        active, selected[0].0,
        "input references selected listbox option"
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
    visual.update(yard_ui::debug_enable_production_a11y);
    let bounds = visual.debug_bounds("CARD-a").unwrap();
    visual.simulate_click(bounds.center(), gpui::Modifiers::default());
    app.draw(cx);
    visual.simulate_keystrokes(TOGGLE_KEY);
    app.draw(cx);
    let focus = visual.update(|window, cx| window.focused(cx).expect("palette input has focus"));
    let snapshot = |visual: &mut gpui::VisualTestContext| {
        assert_eq!(
            visual.update(|window, cx| window.focused(cx)),
            Some(focus.clone())
        );
        // The recorder leaves tree.focus unset; inspect the actual input node
        // and check keyboard focus independently rather than inventing tree focus.
        visual
            .update(yard_ui::debug_take_production_a11y_updates)
            .pop()
            .expect("live palette production update")
    };
    let initial = snapshot(&mut visual);
    let first = selected(&initial);
    assert_eq!(node(&initial, first).position_in_set(), Some(0));
    visual.simulate_keystrokes("down");
    app.draw(cx);
    let moved = snapshot(&mut visual);
    assert_eq!(input(&initial), input(&moved));
    let second = selected(&moved);
    assert_ne!(second, first);
    assert_ne!(node(&moved, second).label(), node(&initial, first).label());
    assert_eq!(node(&moved, second).position_in_set(), Some(1));
    visual.simulate_keystrokes("up");
    app.draw(cx);
    let returned = snapshot(&mut visual);
    assert_eq!(selected(&returned), first);
    assert_eq!(
        node(&returned, first).label(),
        node(&initial, first).label()
    );
    visual.simulate_input("quest");
    app.draw(cx);
    let filtered = snapshot(&mut visual);
    let active = selected(&filtered);
    assert_eq!(node(&filtered, active).position_in_set(), Some(0));
    let filtered_listbox = filtered
        .nodes
        .iter()
        .find(|(_, n)| n.role() == Role::ListBox)
        .unwrap();
    assert_eq!(filtered_listbox.1.size_of_set(), Some(1));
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
    let empty_listbox = empty
        .nodes
        .iter()
        .find(|(_, n)| n.role() == Role::ListBox)
        .expect("empty results retain the listbox");
    assert_eq!(empty_listbox.1.size_of_set(), Some(0));
    assert!(empty_listbox.1.children().is_empty());
    assert_eq!(input(&initial), input(&empty));
    assert!(
        node(&empty, input(&empty)).active_descendant().is_none(),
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
    assert!(descendant(&empty, input(&empty), *status_id));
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
