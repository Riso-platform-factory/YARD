#[allow(dead_code)]
#[path = "support/a11y.rs"]
mod a11y;

use gpui::{
    IntoElement, ParentElement, Render, TestAppContext, VisualTestContext,
    accesskit::{Live, Node, NodeId, Role},
    px, size,
};
use yard_ui::{Headline, Label, StatusLine, v_flex};

struct ImplicitLabels {
    captions: bool,
    count: usize,
}

impl Render for ImplicitLabels {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        v_flex().children((0..self.count).map(|_| {
            if self.captions {
                Label::caption("Repeated caption")
            } else {
                Label::new("Repeated plain text")
            }
        }))
    }
}

fn assert_implicit_labels_have_no_nodes(cx: &mut TestAppContext, captions: bool, count: usize) {
    cx.update(yard_ui::init);
    let window = cx.add_window(|_, _| ImplicitLabels { captions, count });
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    for _ in 0..2 {
        let tree = a11y::draw_tree(&mut visual);
        let nodes: Vec<_> = tree
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == Role::Label)
            .collect();
        for (index, (id, _)) in nodes.iter().enumerate() {
            for (other, _) in &nodes[index + 1..] {
                assert_ne!(id, other, "implicit labels must never share IDs");
            }
        }
        assert!(
            nodes.is_empty(),
            "implicit labels published nodes: {nodes:?}"
        );
    }
}

#[gpui::test]
fn label_without_explicit_id_has_no_accessibility_node(cx: &mut TestAppContext) {
    assert_implicit_labels_have_no_nodes(cx, false, 1);
}

#[gpui::test]
fn labels_created_in_a_loop_do_not_publish_shared_ids(cx: &mut TestAppContext) {
    assert_implicit_labels_have_no_nodes(cx, false, 2);
}

#[gpui::test]
fn captions_do_not_publish_shared_constructor_ids(cx: &mut TestAppContext) {
    assert_implicit_labels_have_no_nodes(cx, true, 2);
}

struct Labels;
impl Render for Labels {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        v_flex()
            .children((0..3).map(|index| Label::new("Repeated plain text").id(("label", index))))
    }
}

#[gpui::test]
fn plain_labels_with_caller_ids_have_distinct_stable_accessibility_nodes(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let window = cx.add_window(|_, _| Labels);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    let mut snapshot = || {
        a11y::draw_tree(&mut visual)
            .nodes
            .into_iter()
            .filter(|(_, node)| node.role() == Role::Label)
            .collect::<Vec<_>>()
    };
    let before = snapshot();
    assert_eq!(before.len(), 3);
    for node in &before {
        assert_eq!(node.1.role(), Role::Label); // AccessKit's static text role.
        assert_eq!(node.1.value(), Some("Repeated plain text"));
    }
    for a in 0..before.len() {
        for b in a + 1..before.len() {
            assert_ne!(before[a].0, before[b].0, "loop labels must not collide");
        }
    }
    let after = snapshot();
    assert_eq!(
        before.iter().map(|node| &node.0).collect::<Vec<_>>(),
        after.iter().map(|node| &node.0).collect::<Vec<_>>()
    );
}

fn draw_label_nodes(view: impl Render + 'static, cx: &mut TestAppContext) -> Vec<(NodeId, Node)> {
    let window = cx.open_window(size(px(500.), px(300.)), |_, _| view);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    a11y::draw_tree(&mut visual)
        .nodes
        .into_iter()
        .filter(|(_, node)| node.role() != Role::Window)
        .collect()
}

fn element_a11y_node(
    component: impl Fn() -> gpui::AnyElement + 'static,
    cx: &mut TestAppContext,
) -> Option<Node> {
    struct ElementView<T>(T);
    impl<T: Fn() -> gpui::AnyElement + 'static> Render for ElementView<T> {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            (self.0)()
        }
    }
    draw_label_nodes(ElementView(component), cx)
        .into_iter()
        .next()
        .map(|(_, node)| node)
}

#[gpui::test]
fn label_with_id_publishes_both_label_and_value_text(cx: &mut TestAppContext) {
    struct IdLabels;
    impl Render for IdLabels {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            v_flex()
                .child(Label::new("Settings › General").id("breadcrumb"))
                .child(Label::caption("Accessibility").id("tag"))
                .child(
                    Label::new("Match range")
                        .underline_range(Some(0..5))
                        .id("underline"),
                )
        }
    }

    cx.update(yard_ui::init);
    let nodes = draw_label_nodes(IdLabels, cx);
    let label_nodes: Vec<_> = nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::Label)
        .collect();
    assert_eq!(label_nodes.len(), 3, "expected 3 Label nodes: {nodes:?}");

    for expected in ["Settings › General", "Accessibility", "Match range"] {
        let (_, node) = label_nodes
            .iter()
            .find(|(_, node)| node.label() == Some(expected))
            .unwrap_or_else(|| {
                panic!("missing Role::Label node for {expected:?}: {label_nodes:?}")
            });
        assert_eq!(node.role(), Role::Label);
        assert_eq!(node.label(), Some(expected));
        assert_eq!(
            node.value(),
            Some(expected),
            "Role::Label must set both label and value to its text so AT-SPI and UIA read it: {node:?}"
        );
        assert_eq!(node.live(), None, "plain Label must not be a live region");
        assert_eq!(
            node.level(),
            None,
            "plain Label must not have a heading level"
        );
    }
}

#[gpui::test]
fn heading_and_status_keep_their_accessibility_properties(cx: &mut TestAppContext) {
    struct HeadingView;
    impl Render for HeadingView {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            v_flex().child(Headline::new("General"))
        }
    }

    cx.update(yard_ui::init);
    let nodes = draw_label_nodes(HeadingView, cx);
    let (_, heading) = nodes
        .iter()
        .find(|(_, node)| node.role() == Role::Heading)
        .unwrap_or_else(|| panic!("missing Role::Heading node: {nodes:?}"));
    assert_eq!(heading.label(), Some("General"));
    assert_eq!(heading.value(), None);
    assert_eq!(heading.level(), Some(1));
    assert_eq!(heading.live(), None);

    let status = element_a11y_node(|| StatusLine::new("Checking policy").into_any_element(), cx)
        .expect("StatusLine must publish an accessibility node");
    assert_eq!(status.role(), Role::Status);
    assert_eq!(status.label(), Some("Checking policy"));
    assert_eq!(status.value(), Some("Checking policy"));
    assert_eq!(status.live(), Some(Live::Polite));
    assert!(status.is_live_atomic());
    assert_eq!(status.level(), None);
}

#[gpui::test]
fn label_without_id_publishes_no_accesskit_node(cx: &mut TestAppContext) {
    struct PlainLabels;
    impl Render for PlainLabels {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            v_flex()
                .child(Label::new("Plain text"))
                .child(Label::caption("Plain caption"))
                .child(Label::new("Underlined text").underline_range(Some(0..5)))
        }
    }

    cx.update(yard_ui::init);
    let nodes = draw_label_nodes(PlainLabels, cx);
    assert!(
        nodes.is_empty(),
        "Label without .id(..) must publish no AccessKit node of its own: {nodes:?}"
    );
    assert!(
        element_a11y_node(|| Label::new("Plain text").into_any_element(), cx).is_none(),
        "Label without .id(..) must not declare an a11y role"
    );
    assert!(
        element_a11y_node(|| Label::caption("Plain caption").into_any_element(), cx).is_none(),
        "Label::caption without .id(..) must not declare an a11y role"
    );
}
