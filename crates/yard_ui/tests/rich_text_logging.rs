yard_log_capture::install_before_main!();

#[allow(dead_code)]
#[path = "support/rich_text.rs"]
mod support;

use gpui::{
    IntoElement, Modifiers, ParentElement, Styled, TestAppContext,
    accesskit::{Action, Role},
    point, px,
};
use std::{cell::RefCell, collections::BTreeSet, rc::Rc, time::Duration};
use support::Fixture;
use tracing::Level;
use yard_ui::RichText;

fn is_rich_text_target(target: &str) -> bool {
    const MODULES: &[&str] = &["yard_ui::rich_text"];
    MODULES.iter().any(|module| {
        target == *module
            || target
                .strip_prefix(module)
                .is_some_and(|rest| rest.starts_with("::"))
    })
}

#[gpui::test]
fn rich_text_link_open_logs_via_and_never_leaks_text_labels_or_urls(cx: &mut TestAppContext) {
    const SECRET_BODY: &str = "classified-release-body";
    const SECRET_CODE: &str = "secret-cli-flag";
    const SECRET_LABEL: &str = "private-link-caption";
    const SECRET_HOST: &str = "private-portal.internal";
    const SECRET_PATH: &str = "confidential/token-98765";
    const SECRET_URL: &str = "https://private-portal.internal/confidential/token-98765?auth=xyz";

    let handled = Rc::new(RefCell::new(Vec::<String>::new()));

    let handled_cb = handled.clone();
    let make_custom = move || {
        let handled = handled_cb.clone();
        RichText::new()
            .id("logged-custom")
            .text(SECRET_BODY)
            .text(" ")
            .code(SECRET_CODE)
            .text(" ")
            .link(SECRET_LABEL, SECRET_URL)
            .on_link(move |url, _, _| handled.borrow_mut().push(url.to_owned()))
    };
    let make_default = || {
        RichText::new()
            .id("logged-default")
            .text(SECRET_BODY)
            .text(" ")
            .link(SECRET_LABEL, SECRET_URL)
            .truncate()
    };

    yard_log_capture::capture_logs(|trace| {
        let mut fixture = Fixture::open(cx, 320., move |_, _| {
            yard_ui::v_flex()
                .gap_2()
                .child(make_custom())
                .child(make_default())
                .into_any_element()
        });

        // Render, layout, truncation, hover (including past tooltip delay), and drag cancel.
        fixture.draw();
        let link = fixture.bounds("logged-custom/link/0");
        fixture
            .visual
            .simulate_mouse_move(link.center(), None, Modifiers::default());
        fixture
            .visual
            .executor()
            .advance_clock(Duration::from_millis(600));
        fixture.visual.run_until_parked();
        fixture.draw();
        fixture.drag(
            point(link.left() + px(2.), link.center().y),
            point(link.left() + px(26.), link.center().y),
        );

        // 1. Click activation -> via="click".
        fixture.click("logged-custom/link/0");

        // 2. Keyboard Enter activation -> via="key".
        fixture.visual.update(|window, cx| {
            window.focus(&fixture.before, cx);
        });
        fixture.draw();
        fixture.key("tab");
        fixture.key("enter");

        // 3. Accessibility Action::Click -> via="a11y" through the rendered tree.
        fixture.visual.update(|window, cx| {
            let tree = RichText::rendered_a11y_tree("logged-custom", window, cx)
                .expect("rendered RichText with id exposes an accessibility tree");
            let (link_id, _) = tree
                .nodes
                .iter()
                .find(|(_, node)| node.role() == Role::Link)
                .expect("rendered RichText exposes its visible Link node");
            assert!(RichText::dispatch_a11y_action(
                "logged-custom",
                *link_id,
                Action::Click,
                window,
                cx,
            ));
        });

        // 4. Default no-opener refusal on click -> still enters rich-text-link-open{via="click"}, no ERROR.
        fixture.click("logged-default/link/0");

        assert_eq!(
            handled.borrow().len(),
            3,
            "click, key, and a11y should each activate the link once"
        );

        let groups = trace.groups();
        let link_opens: Vec<_> = groups
            .iter()
            .filter(|group| group.name == "rich-text-link-open")
            .collect();
        assert_eq!(
            link_opens.len(),
            4,
            "expected 4 rich-text-link-open groups (click, key, a11y, default refusal): {link_opens:#?}"
        );

        let vias: Vec<Option<&str>> = link_opens
            .iter()
            .map(|group| {
                assert_eq!(group.level, Level::INFO);
                group.fields.get("via").map(|value| value.trim_matches('"'))
            })
            .collect();
        assert_eq!(
            vias,
            [Some("click"), Some("key"), Some("a11y"), Some("click")]
        );

        // Every rich_text event outside `rich-text-link-open` (layout, truncation, hover, drag, paint)
        // must be TRACE only, and nothing in rich_text may log ERROR.
        let mut inside_ids = BTreeSet::new();
        for group in &link_opens {
            inside_ids.extend(yard_log_capture::group_and_descendants(&groups, group.id));
        }
        for line in trace.lines() {
            if is_rich_text_target(&line.target) {
                assert_ne!(
                    line.level,
                    Level::ERROR,
                    "rich_text must not log ERROR: {line:?}"
                );
                let inside_link_open = line.group.is_some_and(|id| inside_ids.contains(&id));
                if !inside_link_open {
                    assert_eq!(
                        line.level,
                        Level::TRACE,
                        "layout/truncation/hover/drag/paint must log at TRACE only: {line:?}"
                    );
                }
            }
        }

        let rich_text_diagnostics: Vec<_> = trace
            .records()
            .into_iter()
            .filter(|record| is_rich_text_target(&record.target))
            .collect();
        assert!(
            rich_text_diagnostics.is_empty(),
            "rich_text must emit no diagnostic logs during normal use or refusal: {rich_text_diagnostics:?}"
        );

        trace.assert_absent(
            &[
                SECRET_BODY,
                SECRET_CODE,
                SECRET_LABEL,
                SECRET_HOST,
                SECRET_PATH,
                SECRET_URL,
                "token-98765",
                "auth=xyz",
            ],
            "rich text log output leaked secret",
        );
    });
}
