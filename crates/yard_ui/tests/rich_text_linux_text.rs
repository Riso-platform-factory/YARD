//! The text of `RichText` and `SelectableRichText`, used on their own, as
//! AccessKit's pinned AT-SPI adapter exposes it on Linux (#209). Read through
//! `accesskit_consumer` the way `accesskit_atspi_common` 0.19.1 reads it: a
//! node's name is its value for a `Label` and its label for any other role,
//! and a node has the Text interface only while it supports text ranges.

#[allow(dead_code)]
#[path = "support/a11y.rs"]
mod a11y;
#[allow(dead_code)]
#[path = "support/rich_text_selectable.rs"]
mod support;

use accesskit_consumer::{NodeRef as ConsumerNode, Tree, common_filter};
use gpui::{
    TestAppContext,
    accesskit::{Role, TreeUpdate},
};
use support::SelectableFixture;
use yard_ui::{RichText, SelectableRichText};

/// `accesskit_atspi_common::NodeWrapper::name`.
fn atspi_name(node: &ConsumerNode<'_>) -> String {
    if node.label_comes_from_value() {
        node.value()
    } else {
        node.label()
    }
    .unwrap_or_default()
}

/// The node's whole text through the AT-SPI Text interface, when it has one.
fn atspi_text(node: &ConsumerNode<'_>) -> Option<String> {
    node.supports_text_ranges()
        .then(|| node.document_range().text())
}

/// The root's role, name and AT-SPI text, and the names of the links under it.
fn root_as_linux_reads_it(update: TreeUpdate) -> (Role, String, Option<String>, Vec<String>) {
    let tree = Tree::new(update, true);
    let root = tree.state().root();
    let links = root
        .filtered_children(&common_filter)
        .filter(|node| node.role() == Role::Link)
        .map(|node| atspi_name(&node))
        .collect();
    (root.role(), atspi_name(&root), atspi_text(&root), links)
}

fn static_snapshot(
    cx: &mut TestAppContext,
    content: impl Fn() -> RichText + 'static,
) -> TreeUpdate {
    use gpui::{IntoElement, ParentElement, Styled, VisualTestContext, div, px, size};
    struct Host<F>(F);
    impl<F: Fn() -> RichText + 'static> gpui::Render for Host<F> {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            div().w(px(400.)).child((self.0)())
        }
    }
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_i18n::init(cx);
        yard_ui::init(cx);
    });
    let window = cx.open_window(size(px(400.), px(200.)), |_, _| Host(content));
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    let tree = a11y::draw_tree(&mut visual);
    let root = a11y::root_id(&tree);
    let (id, _) = tree
        .nodes
        .iter()
        .find(|(nid, node)| {
            matches!(node.role(), Role::Label | Role::Group)
                && a11y::parent_of(&tree, *nid) == Some(root)
        })
        .expect("RichText with an id publishes a node");
    a11y::subtree(&tree, *id)
}

#[gpui::test]
fn rich_text_without_links_is_named_by_its_text_on_linux(cx: &mut TestAppContext) {
    let update = static_snapshot(cx, || {
        RichText::new()
            .id("note")
            .text("Run ")
            .code("cargo test")
            .text(" and read the result.")
    });
    let (role, name, _, links) = root_as_linux_reads_it(update);
    assert_eq!(role, Role::Label);
    assert_eq!(
        name, "Run cargo test and read the result.",
        "a `Label` is named by its value, so the adapter reads the text as the node's name"
    );
    assert!(links.is_empty());
}

#[gpui::test]
fn rich_text_with_a_link_exposes_its_words_on_linux(cx: &mut TestAppContext) {
    let update = static_snapshot(cx, || {
        RichText::new()
            .id("note")
            .text("Read the ")
            .link("guide", "https://example.com/guide")
            .text(" before you start.")
    });
    // A `Group` has no Text interface, and naming it with the sentence would
    // repeat the link's words. The words reach AT-SPI as the names of the
    // group's children, in order: its labels and its links.
    let tree = Tree::new(update, true);
    let root = tree.state().root();
    assert_eq!(root.role(), Role::Group);
    let names: Vec<(Role, String)> = root
        .filtered_children(&common_filter)
        .map(|node| (node.role(), atspi_name(&node)))
        .collect();
    assert_eq!(
        names,
        vec![
            (Role::Label, "Read the ".to_owned()),
            (Role::Link, "guide".to_owned()),
            (Role::Label, " before you start.".to_owned()),
        ],
        "the words of a RichText with a link must reach AT-SPI as the names of its labels and links, \
         in order; the group itself is named {:?} with text {:?}",
        atspi_name(&root),
        atspi_text(&root)
    );
    assert_eq!(
        atspi_name(&root),
        "",
        "the group is not named with words its children already expose"
    );
}

#[gpui::test]
fn selectable_rich_text_exposes_its_text_through_the_text_interface_on_linux(
    cx: &mut TestAppContext,
) {
    let content = RichText::new()
        .text("Run ")
        .code("cargo test")
        .text(" and read the ")
        .link("guide", "https://example.com/guide")
        .text(".");
    let mut fixture = SelectableFixture::open(cx, 400., |window, cx| {
        SelectableRichText::new(content, window, cx).label("Release notes")
    });
    fixture.draw();
    let update = fixture.update(|text, window, _| text.a11y_tree_update(window));
    let (role, name, text, links) = root_as_linux_reads_it(update);
    assert_eq!(role, Role::Document);
    assert_eq!(name, "Release notes");
    assert_eq!(
        text.as_deref(),
        Some("Run cargo test and read the guide."),
        "the document's text reaches AT-SPI through the Text interface"
    );
    assert_eq!(links, vec!["guide".to_owned()]);
}

#[gpui::test]
fn selectable_rich_text_created_empty_has_the_text_interface_from_its_first_tree(
    cx: &mut TestAppContext,
) {
    // AT-SPI has no signal for a changed set of interfaces: a client keeps the
    // set it got when it first saw the node.
    let mut fixture = SelectableFixture::open(cx, 400., |window, cx| {
        SelectableRichText::new(RichText::new(), window, cx).label("Reply")
    });
    fixture.draw();
    let empty = fixture.update(|text, window, _| text.a11y_tree_update(window));
    let (role, _, text, _) = root_as_linux_reads_it(empty);
    assert_eq!(role, Role::Document);
    assert_eq!(
        text.as_deref(),
        Some(""),
        "an empty SelectableRichText must already have the AT-SPI Text interface, with no text"
    );

    fixture.update(|text, _, cx| {
        text.set_content(RichText::new().text("The reply has arrived."), cx);
    });
    fixture.draw();
    let filled = fixture.update(|text, window, _| text.a11y_tree_update(window));
    let (_, _, text, _) = root_as_linux_reads_it(filled);
    assert_eq!(text.as_deref(), Some("The reply has arrived."));
}
