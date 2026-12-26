//! Static `RichText` with links, as each pinned AccessKit adapter exposes it
//! (#209). Every word of the text must reach each platform once, and only
//! once.
//!
//! The adapters are read through `accesskit_consumer` 0.38.0, as they read it:
//!
//! - **macOS** (`accesskit_macos` 0.26.3, `node.rs`): a node that
//!   `common_filter` includes is an accessibility element. Its `AXTitle` is
//!   the node's label (`NodeWrapper::title`, none only for the window root),
//!   and its `AXValue` is the node's value, for any role
//!   (`NodeWrapper::value`). A `Label` is static text whose value is its text;
//!   a `Link` is titled by its label.
//! - **Windows** (`accesskit_windows` 0.34.0, `node.rs`): the UIA Name is the
//!   value for a `Label` and the label for any other role
//!   (`NodeWrapper::name`). A node with a value that is not a `Label` also has
//!   the Value pattern, which holds that value; for a link it holds the URL
//!   (`is_value_pattern_supported`, `value`).
//! - **Linux** (`accesskit_atspi_common` 0.19.1, `node.rs`): the name follows
//!   the same rule as the UIA Name, and a node has the Text interface only
//!   while it supports text ranges, which a `Group` never does.
//!
//! So a `Group` that is named with its sentence, or holds it as its value,
//! exposes the sentence's words once itself and again through its `Link`
//! children. The structure that exposes each word once on all three: a `Group`
//! with no name and no value, whose children are, in source order, a `Label`
//! for each piece of text around the links, and the `Link` nodes.
//!
//! Two trees are read: the one recorded while the element renders
//! (`RichText::rendered_a11y_tree`) and `RichText::debug_a11y_snapshot`. The
//! tree GPUI publishes from the element's overlay cannot be read here: a test
//! window never activates accessibility. It must have the same structure as
//! the recorded tree.

#[allow(dead_code)]
#[path = "support/rich_text.rs"]
mod support;

use accesskit_consumer::{NodeRef as ConsumerNode, Tree, common_filter};
// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
use gpui::{
    IntoElement, TestAppContext,
    accesskit::{Action, Node, NodeId, Role, Tree as TreeRoot, TreeId, TreeUpdate},
    px,
};
use support::{Fixture, a11y_node, accessible_text};
use yard_ui::RichText;

/// One piece of a rich text: its text, and its URL when it is a link.
type Piece = (&'static str, Option<&'static str>);
/// A child of the group as a tree holds it: its role, its text, its URL.
type ChildShape = (Role, String, Option<String>);
/// A named tree of one case: which tree it is, and the tree.
type NamedTree = (String, TreeUpdate);

struct Case {
    id: &'static str,
    pieces: &'static [Piece],
}

impl Case {
    fn rich_text(&self) -> RichText {
        self.pieces
            .iter()
            .fold(RichText::new().id(self.id), |rich, (text, url)| match url {
                Some(url) => rich.link(*text, *url),
                None => rich.text(*text),
            })
    }

    fn text(&self) -> String {
        self.pieces.iter().map(|(text, _)| *text).collect()
    }

    fn children(&self) -> Vec<ChildShape> {
        self.pieces
            .iter()
            .map(|(text, url)| {
                (
                    if url.is_some() {
                        Role::Link
                    } else {
                        Role::Label
                    },
                    (*text).to_owned(),
                    url.map(str::to_owned),
                )
            })
            .collect()
    }
}

const CASES: &[Case] = &[
    Case {
        id: "guide-note",
        pieces: &[
            ("Read the ", None),
            ("guide", Some("https://example.com/guide")),
            (" before you start.", None),
        ],
    },
    // Links at both ends and side by side: no empty label is added.
    Case {
        id: "edge-links",
        pieces: &[
            ("Install", Some("https://example.com/install")),
            (" it, then see ", None),
            ("the manual", Some("https://example.com/manual")),
            ("support", Some("mailto:support@example.com")),
        ],
    },
];

/// The trees of every case that tests can read: the one recorded while the
/// element renders, and the debug snapshot.
fn readable_trees(cx: &mut TestAppContext, case: &'static Case) -> Vec<NamedTree> {
    let mut app = cx.new_app();
    let mut fixture = Fixture::open(&mut app, 480., move |_, _| {
        case.rich_text().into_any_element()
    });
    fixture.draw();
    fixture.visual.update(|window, cx| {
        vec![
            (
                format!("{}, the tree recorded at render", case.id),
                RichText::rendered_a11y_tree(case.id, window, cx)
                    .expect("a rendered RichText with an id records its tree"),
            ),
            (
                format!("{}, debug_a11y_snapshot", case.id),
                case.rich_text()
                    .debug_a11y_snapshot(px(480.), window, cx)
                    .expect("a RichText with an id has a snapshot"),
            ),
        ]
    })
}

// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
/// The tree as a window publishes it: under a `Window` root, where the
/// adapters' filters and root rules see the group as they do in production.
fn under_a_window(update: &TreeUpdate) -> Tree {
    const WINDOW: NodeId = NodeId(u64::MAX);
    let group = update.tree.as_ref().expect("tree root").root;
    let mut window = Node::new(Role::Window);
    window.push_child(group);
    let mut nodes = update.nodes.clone();
    nodes.push((WINDOW, window));
    Tree::new(
        TreeUpdate {
            nodes,
            tree: Some(TreeRoot::new(WINDOW)),
            tree_id: TreeId::ROOT,
            focus: WINDOW,
        },
        true,
    )
}

#[derive(Clone, Copy, Debug)]
enum Adapter {
    MacOs,
    Windows,
    Linux,
}

/// The strings of `node` that hold words of the text, as `adapter` exposes
/// them. A link's URL is not one of them.
fn exposed_text(node: &ConsumerNode<'_>, adapter: Adapter) -> Vec<String> {
    let name = if node.label_comes_from_value() {
        node.value()
    } else {
        node.label()
    };
    let strings = match adapter {
        // AXTitle, AXValue.
        Adapter::MacOs => vec![node.label(), node.value()],
        // Name, and the Value pattern's value.
        Adapter::Windows => vec![
            name,
            (node.has_value() && !node.label_comes_from_value() && !node.supports_url())
                .then(|| node.value())
                .flatten(),
        ],
        // Name, and the Text interface's text.
        Adapter::Linux => vec![
            name,
            node.supports_text_ranges()
                .then(|| node.document_range().text()),
        ],
    };
    strings
        .into_iter()
        .flatten()
        .filter(|text| !text.is_empty())
        .collect()
}

/// Every string `adapter` exposes for the group and the nodes under it, in
/// reading order, each with the role of its node.
fn exposed_by(update: &TreeUpdate, adapter: Adapter) -> Vec<(Role, String)> {
    fn visit(node: &ConsumerNode<'_>, adapter: Adapter, out: &mut Vec<(Role, String)>) {
        out.extend(
            exposed_text(node, adapter)
                .into_iter()
                .map(|text| (node.role(), text)),
        );
        for child in node.filtered_children(&common_filter) {
            visit(&child, adapter, out);
        }
    }
    let tree = under_a_window(update);
    let window = tree.state().root();
    let group = window
        .filtered_children(&common_filter)
        .next()
        .expect("the adapters' filter includes the group");
    let mut out = Vec::new();
    visit(&group, adapter, &mut out);
    out
}

/// The text without its white space: where a piece ends inside a line does not
/// matter to this check, only which characters are exposed, and how often.
fn characters(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_whitespace()).collect()
}

/// Says so when what `adapter` exposes is not the text, each character once
/// and in order.
fn text_failure(case: &Case, name: &str, update: &TreeUpdate, adapter: Adapter) -> Option<String> {
    let exposed = exposed_by(update, adapter);
    let exposed_text: String = exposed.iter().map(|(_, text)| characters(text)).collect();
    (exposed_text != characters(&case.text())).then(|| {
        format!(
            "{name}: {adapter:?} must expose the words of {:?} once each, in order; it exposes {exposed:?}",
            case.text()
        )
    })
}

#[gpui::test]
fn linked_rich_text_is_an_unnamed_group_of_labels_and_links_in_source_order(
    cx: &mut TestAppContext,
) {
    let mut failures = Vec::new();
    for case in CASES {
        for (name, update) in readable_trees(cx, case) {
            let root = a11y_node(&update, update.tree.as_ref().expect("tree root").root);
            if root.role() != Role::Group || root.label().is_some() || root.value().is_some() {
                failures.push(format!(
                    "{name}: the root must be a Group with no name and no value, got {:?} named {:?} with value {:?}",
                    root.role(),
                    root.label(),
                    root.value()
                ));
            }
            let children: Vec<ChildShape> = root
                .children()
                .iter()
                .map(|id| {
                    let child = a11y_node(&update, *id);
                    let text = match child.role() {
                        Role::Label => child.value(),
                        _ => child.label(),
                    };
                    (
                        child.role(),
                        text.unwrap_or_default().to_owned(),
                        child.url().map(str::to_owned),
                    )
                })
                .collect();
            if children != case.children() {
                failures.push(format!(
                    "{name}: the group's children must be, in source order, {:?}; got {children:?}",
                    case.children()
                ));
            }
            for id in root.children() {
                let child = a11y_node(&update, *id);
                if child.role() == Role::Link
                    && !(child.supports_action(Action::Click)
                        && child.supports_action(Action::Focus))
                {
                    failures.push(format!(
                        "{name}: the link {:?} must keep its click and focus actions",
                        child.label()
                    ));
                }
                if child.role() == Role::Label && child.label().is_some() {
                    failures.push(format!(
                        "{name}: the label {:?} must hold its text as its value only, not also as a name {:?}",
                        child.value(),
                        child.label()
                    ));
                }
            }
            if root.role() == Role::Group && accessible_text(&update) != case.text() {
                failures.push(format!(
                    "{name}: the children's text, joined, must be {:?}, got {:?}",
                    case.text(),
                    accessible_text(&update)
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "a static RichText with links is an unnamed Group whose children hold its text:\n{}",
        failures.join("\n")
    );
}

#[gpui::test]
fn no_word_of_a_linked_rich_text_is_exposed_twice_on_macos_or_windows(cx: &mut TestAppContext) {
    let mut failures = Vec::new();
    for case in CASES {
        for (name, update) in readable_trees(cx, case) {
            for adapter in [Adapter::MacOs, Adapter::Windows] {
                failures.extend(text_failure(case, &name, &update, adapter));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "macOS reads a node's label as its title and its value as its value; Windows reads the label as the \
         name and the value through the Value pattern. A word must reach each of them from one node only:\n{}",
        failures.join("\n")
    );
}

#[gpui::test]
fn every_word_of_a_linked_rich_text_is_exposed_once_on_linux(cx: &mut TestAppContext) {
    let mut failures = Vec::new();
    for case in CASES {
        for (name, update) in readable_trees(cx, case) {
            failures.extend(text_failure(case, &name, &update, Adapter::Linux));
        }
    }
    assert!(
        failures.is_empty(),
        "AT-SPI reads a Label's value and any other node's label as its name. Every word must reach it, \
         from one node only:\n{}",
        failures.join("\n")
    );
}

#[gpui::test]
fn links_of_a_linked_rich_text_stay_link_nodes_with_their_urls_for_every_adapter(
    cx: &mut TestAppContext,
) {
    for case in CASES {
        let expected: Vec<(String, String)> = case
            .pieces
            .iter()
            .filter_map(|(text, url)| Some(((*text).to_owned(), (*url)?.to_owned())))
            .collect();
        for (name, update) in readable_trees(cx, case) {
            let tree = under_a_window(&update);
            let window = tree.state().root();
            let group = window
                .filtered_children(&common_filter)
                .next()
                .expect("the group is exposed");
            let links: Vec<(String, String)> = group
                .filtered_children(&common_filter)
                .filter(|node| node.role() == Role::Link)
                .map(|node| {
                    assert!(node.is_clickable(&common_filter), "{name}");
                    assert!(
                        node.supports_action(Action::Focus, &common_filter),
                        "{name}"
                    );
                    (
                        node.label().unwrap_or_default(),
                        node.url().unwrap_or_default().to_owned(),
                    )
                })
                .collect();
            assert_eq!(
                links, expected,
                "{name}: each link is a Link node with its name and URL"
            );
        }
    }
}
