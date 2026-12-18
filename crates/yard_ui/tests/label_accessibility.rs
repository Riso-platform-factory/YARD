use gpui::{
    Element, IntoElement, ParentElement, Render, RenderOnce, TestAppContext, VisualTestContext,
    accesskit::{Live, Node, NodeId, Role},
    px, size,
};
use yard_ui::{
    Headline, Label, StatusLine, debug_enable_production_a11y, debug_take_production_a11y_updates,
    debug_text_a11y_nodes, v_flex,
};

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
    for _ in 0..2 {
        window.update(cx, |_, window, _| window.refresh()).unwrap();
        cx.run_until_parked();
        let nodes = window
            .update(cx, |_, window, _| debug_text_a11y_nodes(window))
            .unwrap();
        for (index, node) in nodes.iter().enumerate() {
            for other in &nodes[index + 1..] {
                assert_ne!(node.id, other.id, "implicit labels must never share IDs");
            }
        }
        // Opting out also prevents constructor call sites from publishing
        // duplicate IDs when invoked in a loop or through `caption`.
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
    let snapshot = |cx: &mut TestAppContext| {
        window.update(cx, |_, window, _| window.refresh()).unwrap();
        cx.run_until_parked();
        window
            .update(cx, |_, window, _| debug_text_a11y_nodes(window))
            .unwrap()
    };
    let before = snapshot(cx);
    assert_eq!(before.len(), 3);
    for node in &before {
        assert_eq!(node.role, Role::Label); // AccessKit's static text role.
        assert_eq!(node.text.as_ref(), "Repeated plain text");
    }
    for a in 0..before.len() {
        for b in a + 1..before.len() {
            assert_ne!(before[a].id, before[b].id, "loop labels must not collide");
        }
    }
    let after = snapshot(cx);
    assert_eq!(
        before.iter().map(|node| &node.id).collect::<Vec<_>>(),
        after.iter().map(|node| &node.id).collect::<Vec<_>>()
    );
}

fn draw_production_a11y(
    view: impl Render + 'static,
    cx: &mut TestAppContext,
) -> Vec<(NodeId, Node)> {
    let window = cx.open_window(size(px(500.), px(300.)), |_, _| view);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(debug_enable_production_a11y);
    visual.update(|window, cx| {
        window.refresh();
        let _ = window.draw(cx);
    });
    visual.run_until_parked();
    visual
        .update(debug_take_production_a11y_updates)
        .pop()
        .map(|update| update.nodes)
        .unwrap_or_default()
}

fn element_a11y_node(component: impl RenderOnce, cx: &mut TestAppContext) -> Option<Node> {
    let window = cx.open_window(size(px(500.), px(300.)), |_, _| gpui::Empty);
    window
        .update(cx, |_, window, cx| {
            let element = component.render(window, cx).into_element();
            let role = element.a11y_role()?;
            assert!(element.id().is_some(), "GPUI requires an id to emit a node");
            let mut node = Node::new(role);
            element.write_a11y_info(&mut node);
            Some(node)
        })
        .unwrap()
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
    let nodes = draw_production_a11y(IdLabels, cx);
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
    let nodes = draw_production_a11y(HeadingView, cx);
    let (_, heading) = nodes
        .iter()
        .find(|(_, node)| node.role() == Role::Heading)
        .unwrap_or_else(|| panic!("missing Role::Heading node: {nodes:?}"));
    assert_eq!(heading.label(), Some("General"));
    assert_eq!(heading.value(), None);
    assert_eq!(heading.level(), Some(1));
    assert_eq!(heading.live(), None);

    let status = element_a11y_node(StatusLine::new("Checking policy"), cx)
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
    let nodes = draw_production_a11y(PlainLabels, cx);
    assert!(
        nodes.is_empty(),
        "Label without .id(..) must publish no AccessKit node of its own: {nodes:?}"
    );
    assert!(
        element_a11y_node(Label::new("Plain text"), cx).is_none(),
        "Label without .id(..) must not declare an a11y role"
    );
    assert!(
        element_a11y_node(Label::caption("Plain caption"), cx).is_none(),
        "Label::caption without .id(..) must not declare an a11y role"
    );
}
