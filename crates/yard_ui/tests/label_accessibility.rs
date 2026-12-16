use gpui::{IntoElement, ParentElement, Render, TestAppContext, accesskit::Role};
use yard_ui::{Label, debug_text_a11y_nodes, v_flex};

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
