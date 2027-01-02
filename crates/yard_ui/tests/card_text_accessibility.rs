#[allow(dead_code)]
#[path = "support/a11y.rs"]
mod a11y;

use gpui::{
    IntoElement, TestAppContext,
    accesskit::{Live, Node, Role},
    div, px, size,
};
use yard_ui::{Headline, HeadlineSize, StatusLine};

fn semantics(
    component: impl Fn() -> gpui::AnyElement + 'static,
    cx: &mut TestAppContext,
) -> Option<Node> {
    struct Host<T>(T);
    impl<T: Fn() -> gpui::AnyElement + 'static> gpui::Render for Host<T> {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            (self.0)()
        }
    }
    cx.update(yard_ui::init);
    let window = cx.open_window(size(px(500.), px(300.)), |_, _| Host(component));
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    a11y::draw_tree(&mut visual)
        .nodes
        .into_iter()
        .find_map(|(_, node)| (node.role() != Role::Window).then_some(node))
}

#[gpui::test]
fn headline_exposes_a_heading_with_its_text(cx: &mut TestAppContext) {
    let node = semantics(
        || {
            Headline::new("Managed configuration")
                .size(HeadlineSize::Small)
                .into_any_element()
        },
        cx,
    )
    .expect("Headline must expose an accessibility node");
    assert_eq!(node.role(), Role::Heading);
    assert_eq!(node.label(), Some("Managed configuration"));
}

#[gpui::test]
fn status_line_exposes_readable_text(cx: &mut TestAppContext) {
    let node = semantics(|| StatusLine::new("Checking policy").into_any_element(), cx)
        .expect("StatusLine must expose an accessibility node");
    assert!(
        node.label() == Some("Checking policy") || node.value() == Some("Checking policy"),
        "the status text must reach assistive technology: {node:?}"
    );
}

#[gpui::test]
fn status_line_announces_changes_politely(cx: &mut TestAppContext) {
    let node = semantics(|| StatusLine::new("Checking policy").into_any_element(), cx)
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
    let nodes: Vec<_> = a11y::draw_tree(&mut visual)
        .nodes
        .into_iter()
        .filter(|(_, node)| node.role() == Role::Status)
        .collect();
    assert_eq!(nodes.len(), 2);
    assert_ne!(nodes[0].0, nodes[1].0);
}

#[gpui::test]
fn status_line_exposes_replacement_text_after_state_changes(cx: &mut TestAppContext) {
    use gpui::{Context, ParentElement, Render, VisualTestContext, Window};

    struct Status {
        text: &'static str,
    }
    impl Render for Status {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().child(StatusLine::new(self.text))
        }
    }
    let window = cx.open_window(size(px(500.), px(300.)), |_, cx| {
        yard_ui::init(cx);
        Status {
            text: "Checking policy",
        }
    });
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    let before_tree = a11y::draw_tree(&mut visual);
    let before = a11y::find_by_role(&before_tree, Role::Status).1;
    window
        .update(cx, |status, window, cx| {
            status.text = "Policy applied";
            cx.notify();
            window.refresh();
        })
        .unwrap();
    let tree = a11y::draw_active_tree(&mut visual);
    let node = a11y::find_by_role(&tree, Role::Status).1;
    assert!(node.label() == Some("Policy applied") || node.value() == Some("Policy applied"));
    assert_ne!(node.label(), Some("Checking policy"));
    assert_ne!(node.value(), Some("Checking policy"));
    assert_eq!(node.live(), Some(Live::Polite));
    assert!(before.label() == Some("Checking policy") || before.value() == Some("Checking policy"));
}

fn assert_two_distinct_headlines(view: impl gpui::Render + 'static, cx: &mut TestAppContext) {
    let window = cx.open_window(size(px(500.), px(300.)), |_, cx| {
        yard_ui::init(cx);
        view
    });
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    let nodes: Vec<_> = a11y::draw_tree(&mut visual)
        .nodes
        .into_iter()
        .filter(|(_, node)| node.role() == Role::Heading)
        .collect();
    assert_eq!(nodes.len(), 2, "both headings must remain readable");
    assert_eq!(nodes[0].1.label().unwrap(), "Same title");
    assert_eq!(nodes[1].1.label().unwrap(), "Same title");
    assert_ne!(
        nodes[0].0, nodes[1].0,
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

#[gpui::test]
fn headline_keeps_its_node_id_when_its_text_changes(cx: &mut TestAppContext) {
    use gpui::{Context, ParentElement, Render, VisualTestContext, Window};

    struct Headings {
        call_site_text: &'static str,
        explicit_text: &'static str,
    }
    impl Render for Headings {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .child(Headline::new(self.call_site_text))
                .child(Headline::new(self.explicit_text).id("explicit-heading"))
        }
    }

    let window = cx.open_window(size(px(500.), px(300.)), |_, cx| {
        yard_ui::init(cx);
        Headings {
            call_site_text: "First default",
            explicit_text: "First explicit",
        }
    });
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    let before = a11y::draw_tree(&mut visual);
    let (default_before_id, default_before) = a11y::find_in(
        &before,
        a11y::root_id(&before),
        Role::Heading,
        "First default",
    );
    let (explicit_before_id, explicit_before) = a11y::find_in(
        &before,
        a11y::root_id(&before),
        Role::Heading,
        "First explicit",
    );
    assert_eq!(default_before.level(), Some(1));
    assert_eq!(explicit_before.level(), Some(1));
    assert_ne!(default_before_id, explicit_before_id);

    window
        .update(cx, |headings, window, cx| {
            headings.call_site_text = "Second default";
            headings.explicit_text = "Second explicit";
            cx.notify();
            window.refresh();
        })
        .unwrap();
    let after = a11y::draw_active_tree(&mut visual);
    let (default_after_id, default_after) = a11y::find_in(
        &after,
        a11y::root_id(&after),
        Role::Heading,
        "Second default",
    );
    let (explicit_after_id, explicit_after) = a11y::find_in(
        &after,
        a11y::root_id(&after),
        Role::Heading,
        "Second explicit",
    );
    assert_eq!(default_after.level(), Some(1));
    assert_eq!(explicit_after.level(), Some(1));
    assert_eq!(
        default_after_id, default_before_id,
        "headline without explicit id must keep its call-site node id when its text changes"
    );
    assert_eq!(
        explicit_after_id, explicit_before_id,
        "headline with explicit id must keep its node id when its text changes"
    );
}
