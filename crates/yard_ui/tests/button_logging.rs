yard_log_capture::install_before_main!();

use gpui::{InteractiveElement, ParentElement, Styled, TestAppContext, div};
use yard_ui::{Button, IconButton, IconName, v_flex};

struct Page;

impl gpui::Render for Page {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        v_flex()
            .size_full()
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .debug_selector(|| "GREETING".into())
                    .child(Button::new("greeting", "Hello").on_click(|_, _| {
                        tracing::debug!("handled greeting");
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .debug_selector(|| "QUIET".into())
                    .child(
                        Button::new("quiet", "Nope")
                            .disabled(true)
                            .on_click(|_, _| {
                                tracing::debug!("handled quiet");
                            }),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .debug_selector(|| "ICON".into())
                    .child(
                        IconButton::new("icon-button", IconName::Check).on_click(|_, _| {
                            tracing::debug!("handled icon");
                        }),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(Button::new("toggle-label", "On").toggle_state(true)),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(Button::new("loading-label", "Saving…").loading(true)),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(IconButton::new("toggle-icon", IconName::Check).toggle_state(true)),
            )
    }
}

#[gpui::test]
fn a_draw_logs_each_buttons_id_and_a_click_groups_the_owners_line(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let (_page, cx) = cx.add_window_view(|_, _| Page);

    yard_log_capture::capture_trace(|trace| {
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });

        let lines = trace.lines();
        for id in [
            "greeting",
            "quiet",
            "icon-button",
            "toggle-label",
            "loading-label",
            "toggle-icon",
        ] {
            let draws: Vec<_> = lines
                .iter()
                .filter(|line| {
                    line.group.is_none()
                        && line.level == tracing::Level::TRACE
                        && line.target.starts_with("yard_ui")
                        && line.fields.get("id").is_some_and(|value| value == id)
                })
                .collect();
            assert_eq!(draws.len(), 1, "one trace line must name {id}: {lines:?}");
        }
        let greeting = lines
            .iter()
            .find(|line| {
                line.fields
                    .get("id")
                    .is_some_and(|value| value == "greeting")
            })
            .unwrap();
        assert_eq!(
            greeting.fields.get("style").map(String::as_str),
            Some("Subtle"),
            "the draw line names the style and size: {greeting:?}"
        );
        assert_eq!(
            greeting.fields.get("size").map(String::as_str),
            Some("Default"),
            "the draw line names the style and size: {greeting:?}"
        );
        assert_eq!(
            greeting.fields.get("disabled").map(String::as_str),
            Some("false"),
            "the draw line says the button is enabled: {greeting:?}"
        );
        assert_eq!(
            greeting.fields.get("loading").map(String::as_str),
            Some("false"),
            "the draw line says the button is not loading: {greeting:?}"
        );
        let quiet = lines
            .iter()
            .find(|line| line.fields.get("id").is_some_and(|value| value == "quiet"))
            .unwrap();
        assert_eq!(
            quiet.fields.get("disabled").map(String::as_str),
            Some("true"),
            "the draw line says the button is disabled: {quiet:?}"
        );
        assert_eq!(
            quiet.fields.get("loading").map(String::as_str),
            Some("false"),
            "the draw line says the disabled button is not loading: {quiet:?}"
        );
        let loading_label = lines
            .iter()
            .find(|line| {
                line.fields
                    .get("id")
                    .is_some_and(|value| value == "loading-label")
            })
            .unwrap();
        assert!(
            loading_label.fields.get("loading").map(String::as_str) == Some("true")
                && loading_label.fields.get("style").map(String::as_str) == Some("Subtle")
                && loading_label.fields.get("size").map(String::as_str) == Some("Default"),
            "the draw line says the button is loading, with its style and size: {loading_label:?}"
        );
        for id in ["toggle-label", "toggle-icon"] {
            let line = lines
                .iter()
                .find(|line| line.fields.get("id").is_some_and(|value| value == id))
                .unwrap();
            assert!(
                line.fields.get("toggled").map(String::as_str) == Some("true")
                    && line.fields.get("style").map(String::as_str) == Some("Subtle")
                    && line.fields.get("size").map(String::as_str) == Some("Default"),
                "the draw line says the button is toggled, with its style and size: {line:?}"
            );
            if id == "toggle-label" {
                assert_eq!(
                    line.fields.get("loading").map(String::as_str),
                    Some("false"),
                    "the draw line says the toggled button is not loading: {line:?}"
                );
            }
        }
    });

    let greeting = cx
        .debug_bounds("GREETING")
        .expect("greeting bounds")
        .center();
    let quiet = cx.debug_bounds("QUIET").expect("quiet bounds").center();
    let icon = cx.debug_bounds("ICON").expect("icon bounds").center();
    yard_log_capture::capture_trace(|trace| {
        cx.simulate_click(greeting, gpui::Modifiers::default());
        cx.simulate_click(quiet, gpui::Modifiers::default());
        cx.simulate_click(icon, gpui::Modifiers::default());

        let groups = trace.groups();
        let clicks: Vec<_> = groups
            .iter()
            .filter(|group| group.level == tracing::Level::DEBUG && group.name == "button-click")
            .collect();
        assert_eq!(
            clicks.len(),
            2,
            "the two enabled clicks each open a group: {groups:?}"
        );
        assert!(
            clicks.iter().any(|group| {
                group
                    .fields
                    .get("id")
                    .is_some_and(|value| value == "greeting")
            }),
            "the click group carries the button's id: {clicks:?}"
        );
        assert!(
            clicks.iter().any(|group| {
                group
                    .fields
                    .get("id")
                    .is_some_and(|value| value == "icon-button")
            }),
            "the click group carries the button's id: {clicks:?}"
        );
        let lines = trace.lines();
        assert!(
            clicks.iter().any(|group| {
                trace
                    .lines_in(group)
                    .iter()
                    .any(|line| line.message.contains("handled greeting"))
            }),
            "the owner's line is inside the click group: {lines:?}"
        );
        assert!(
            clicks.iter().any(|group| {
                trace
                    .lines_in(group)
                    .iter()
                    .any(|line| line.message.contains("handled icon"))
            }),
            "the owner's line is inside the click group: {lines:?}"
        );
        assert!(
            !lines
                .iter()
                .any(|line| line.message.contains("handled quiet")),
            "a disabled button is never clicked: {lines:?}"
        );
    });
}
