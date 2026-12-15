use gpui::{
    Element, IntoElement, RenderOnce, TestAppContext,
    accesskit::{Live, Node, Role},
    div, px, size,
};
use yard_ui::{Headline, HeadlineSize, StatusLine};

// TODO(a11y-test-activation): Assert the live AccessKit tree when GPUI's
// TestPlatform can activate accessibility. Until then inspect the real render
// builder's Element properties, as the tour SectionHeader tests do. These
// assertions cover node construction, not delivery to a native screen reader.
// https://github.com/Riso-platform-factory/YARD/issues/49
fn semantics(component: impl RenderOnce, cx: &mut TestAppContext) -> Option<Node> {
    let window = cx.open_window(size(px(500.), px(300.)), |_, cx| {
        yard_ui::init(cx);
        gpui::Empty
    });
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
fn headline_exposes_a_heading_with_its_text(cx: &mut TestAppContext) {
    let node = semantics(
        Headline::new("Managed configuration").size(HeadlineSize::Small),
        cx,
    )
    .expect("Headline must expose an accessibility node");
    assert_eq!(node.role(), Role::Heading);
    assert_eq!(node.label(), Some("Managed configuration"));
}

#[gpui::test]
fn status_line_exposes_readable_text(cx: &mut TestAppContext) {
    let node = semantics(StatusLine::new("Checking policy"), cx)
        .expect("StatusLine must expose an accessibility node");
    assert!(
        node.label() == Some("Checking policy") || node.value() == Some("Checking policy"),
        "the status text must reach assistive technology: {node:?}"
    );
}

#[gpui::test]
fn status_line_announces_changes_politely(cx: &mut TestAppContext) {
    let node = semantics(StatusLine::new("Checking policy"), cx)
        .expect("StatusLine must expose a live accessibility node");
    assert_eq!(node.live(), Some(Live::Polite));
}

#[gpui::test]
fn repeated_status_lines_with_explicit_ids_have_distinct_global_ids(cx: &mut TestAppContext) {
    use gpui::{Context, ParentElement, Render, VisualTestContext, Window};

    struct Repeated;
    impl Render for Repeated {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().children(
                (0..2_usize).map(|index| StatusLine::new("Same text").id(("status", index))),
            )
        }
    }
    let window = cx.open_window(size(px(500.), px(300.)), |_, cx| {
        yard_ui::init(cx);
        Repeated
    });
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, cx| window.draw(cx).clear(cx));
    let nodes: Vec<_> = visual.update(|window, _| {
        yard_ui::debug_text_a11y_nodes(window)
            .into_iter()
            .filter(|node| node.role == Role::Status)
            .collect()
    });
    assert_eq!(nodes.len(), 2);
    assert_ne!(nodes[0].id, nodes[1].id);
}

#[gpui::test]
fn status_line_exposes_replacement_text_after_state_changes(cx: &mut TestAppContext) {
    use gpui::{Context, ParentElement, Render, VisualTestContext, Window};

    struct Status {
        text: &'static str,
        observed: std::rc::Rc<std::cell::RefCell<Option<Node>>>,
    }
    impl Render for Status {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let element = StatusLine::new(self.text).render(window, cx).into_element();
            *self.observed.borrow_mut() = element.a11y_role().map(|role| {
                assert!(element.id().is_some());
                let mut node = Node::new(role);
                element.write_a11y_info(&mut node);
                node
            });
            div().child(element)
        }
    }
    let observed = std::rc::Rc::new(std::cell::RefCell::new(None));
    let window = cx.open_window(size(px(500.), px(300.)), |_, cx| {
        yard_ui::init(cx);
        Status {
            text: "Checking policy",
            observed: observed.clone(),
        }
    });
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, cx| window.draw(cx).clear(cx));
    let before = observed.borrow().clone();
    window
        .update(cx, |status, window, cx| {
            status.text = "Policy applied";
            cx.notify();
            window.refresh();
        })
        .unwrap();
    visual.update(|window, cx| window.draw(cx).clear(cx));
    let snapshot = observed.borrow();
    let node = snapshot
        .as_ref()
        .expect("changed StatusLine must expose its new text");
    assert!(node.label() == Some("Policy applied") || node.value() == Some("Policy applied"));
    assert_ne!(node.label(), Some("Checking policy"));
    assert_ne!(node.value(), Some("Checking policy"));
    assert_eq!(node.live(), Some(Live::Polite));
    let before = before.expect("initial status text must also be accessible");
    assert!(before.label() == Some("Checking policy") || before.value() == Some("Checking policy"));
}

fn assert_two_distinct_headlines(view: impl gpui::Render + 'static, cx: &mut TestAppContext) {
    let window = cx.open_window(size(px(500.), px(300.)), |_, cx| {
        yard_ui::init(cx);
        view
    });
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, cx| window.draw(cx).clear(cx));
    let nodes: Vec<_> = visual.update(|window, _| {
        yard_ui::debug_text_a11y_nodes(window)
            .into_iter()
            .filter(|node| node.role == Role::Heading)
            .collect()
    });
    assert_eq!(nodes.len(), 2, "both headings must remain readable");
    assert_eq!(nodes[0].text.as_str(), "Same title");
    assert_eq!(nodes[1].text.as_str(), "Same title");
    assert_ne!(
        nodes[0].id, nodes[1].id,
        "equal text must not merge heading identities"
    );
}

#[gpui::test]
fn equal_headlines_at_different_call_sites_have_distinct_global_ids(cx: &mut TestAppContext) {
    use gpui::{Context, ParentElement, Render, Window};

    struct Repeated;
    impl Render for Repeated {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .child(Headline::new("Same title"))
                .child(Headline::new("Same title"))
        }
    }
    assert_two_distinct_headlines(Repeated, cx);
}

fn init_equal_headline_translations(cx: &mut TestAppContext) {
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_i18n::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
        yard_i18n::register(
            cx,
            "headline-regression",
            "en",
            r#"{"first": "Same title", "second": "Same title"}"#,
        )
        .unwrap();
    });
}

#[gpui::test]
fn equal_localized_headlines_at_different_call_sites_have_distinct_global_ids(
    cx: &mut TestAppContext,
) {
    use gpui::{Context, ParentElement, Render, Window};

    struct Repeated;
    impl Render for Repeated {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .child(Headline::new(yard_i18n::t(cx, "headline-regression.first")))
                .child(Headline::new(yard_i18n::t(
                    cx,
                    "headline-regression.second",
                )))
        }
    }
    init_equal_headline_translations(cx);
    assert_two_distinct_headlines(Repeated, cx);
}

#[gpui::test]
fn repeated_headlines_with_explicit_ids_have_distinct_global_ids(cx: &mut TestAppContext) {
    use gpui::{Context, ParentElement, Render, Window};

    struct Repeated;
    impl Render for Repeated {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().children(
                (0..2_usize).map(|index| Headline::new("Same title").id(("heading", index))),
            )
        }
    }
    assert_two_distinct_headlines(Repeated, cx);
}

#[gpui::test]
fn repeated_localized_headlines_with_explicit_ids_have_distinct_global_ids(
    cx: &mut TestAppContext,
) {
    use gpui::{Context, ParentElement, Render, Window};

    struct Repeated;
    impl Render for Repeated {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div().children(
                ["headline-regression.first", "headline-regression.second"]
                    .into_iter()
                    .map(|key| Headline::new(yard_i18n::t(cx, key)).id(key)),
            )
        }
    }
    init_equal_headline_translations(cx);
    assert_two_distinct_headlines(Repeated, cx);
}
