yard_log_capture::install_before_main!();

use gpui::{ParentElement, Styled, TestAppContext};
use tracing::Level;
use yard_log_capture::{Trace, TraceLine};
use yard_ui::{
    Button, ButtonStyle, ElevationIndex, IconButton, IconName, Label, Modal, ModalFooter,
    ModalHeader, Section, SectionHeader, h_flex, v_flex,
};

struct Page;

impl gpui::Render for Page {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        v_flex().size_full().child(
            Modal::new("preferences")
                .header(
                    ModalHeader::new()
                        .headline("Quarterly report")
                        .description("Export the report")
                        .on_dismiss(|_, _| {
                            tracing::debug!("owner dismissed");
                        }),
                )
                .section(
                    Section::new()
                        .header(SectionHeader::new("Rows"))
                        .child(Label::new("first row")),
                )
                .section(
                    Section::new()
                        .header(SectionHeader::new("Columns"))
                        .child(Label::new("first column")),
                )
                .footer(
                    ModalFooter::new()
                        .start_slot(
                            h_flex()
                                .gap_2()
                                .child(Button::new("cancel", "Cancel"))
                                .child(
                                    IconButton::new("help", IconName::Info)
                                        .layer(ElevationIndex::ModalSurface),
                                )
                                .child(IconButton::new("add", IconName::Plus)),
                        )
                        .end_slot(
                            Button::new("confirm", "Confirm")
                                .style(ButtonStyle::Filled)
                                .layer(ElevationIndex::ModalSurface),
                        ),
                ),
        )
    }
}

struct Bare;

impl gpui::Render for Bare {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        Modal::new("bare")
    }
}

fn button_draw_line(lines: &[TraceLine], id: &str) -> TraceLine {
    lines
        .iter()
        .find(|line| {
            line.level == Level::TRACE
                && line.target.starts_with("yard_ui")
                && line.fields.get("id").map(String::as_str) == Some(id)
        })
        .cloned()
        .unwrap_or_else(|| panic!("a trace line names {id}: {lines:?}"))
}

fn assert_nothing_at_warn_or_error(trace: &Trace, context: &str) {
    assert!(
        trace.lines().iter().all(|line| line.level > Level::WARN)
            && trace.groups().iter().all(|group| group.level > Level::WARN),
        "nothing at warn or error while {context}: {:?} {:?}",
        trace.groups(),
        trace.lines()
    );
    let yard_diagnostics: Vec<_> = trace
        .records()
        .into_iter()
        .filter(|record| record.target.starts_with("yard_ui"))
        .collect();
    assert!(
        yard_diagnostics.is_empty(),
        "must log nothing to the diagnostic log while {context}: {yard_diagnostics:?}"
    );
}

#[gpui::test]
fn drawing_a_modal_logs_one_trace_line_and_a_close_click_groups_the_owners_line(
    cx: &mut TestAppContext,
) {
    cx.update(yard_ui::init);
    let (_page, cx) = cx.add_window_view(|_, _| Page);

    yard_log_capture::capture_logs(|trace| {
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });

        let lines = trace.lines();
        let draws: Vec<_> = lines
            .iter()
            .filter(|line| line.level == Level::TRACE && line.target.contains("yard_ui::modal"))
            .collect();
        assert_eq!(
            draws.len(),
            1,
            "the modal and its parts log exactly one trace line per draw: {lines:?}"
        );
        let modal = draws[0];
        assert_eq!(
            modal.fields.get("id").map(String::as_str),
            Some("preferences"),
            "the line names the modal's id: {modal:?}"
        );
        assert_eq!(
            modal.fields.get("headline").map(String::as_str),
            Some("Quarterly report"),
            "the line names the headline: {modal:?}"
        );
        for (key, value) in [
            ("description", "true"),
            ("close_button", "true"),
            ("sections", "2"),
            ("footer", "true"),
        ] {
            assert_eq!(
                modal.fields.get(key).map(String::as_str),
                Some(value),
                "the line has {key}={value}: {modal:?}"
            );
        }
        let confirm = button_draw_line(&lines, "confirm");
        assert!(
            confirm
                .fields
                .get("layer")
                .is_some_and(|layer| layer.contains("ModalSurface")),
            "a layered button's draw line names its layer: {confirm:?}"
        );
        let help = button_draw_line(&lines, "help");
        assert!(
            help.fields
                .get("layer")
                .is_some_and(|layer| layer.contains("ModalSurface")),
            "a layered icon button's draw line names its layer: {help:?}"
        );
        let cancel = button_draw_line(&lines, "cancel");
        assert!(
            !cancel.fields.contains_key("layer"),
            "a button without a layer logs no layer field: {cancel:?}"
        );
        let add = button_draw_line(&lines, "add");
        assert!(
            !add.fields.contains_key("layer"),
            "an icon button without a layer logs no layer field: {add:?}"
        );
        assert_nothing_at_warn_or_error(trace, "drawing");
    });

    let close = cx
        .debug_bounds("ICON-Close")
        .expect("the close button's bounds")
        .center();
    yard_log_capture::capture_logs(|trace| {
        cx.simulate_click(close, gpui::Modifiers::default());

        let groups = trace.groups();
        let clicks: Vec<_> = groups
            .iter()
            .filter(|group| group.level == Level::DEBUG && group.name == "button-click")
            .collect();
        assert_eq!(
            clicks.len(),
            1,
            "the click opens one click group: {groups:?}"
        );
        assert!(
            clicks[0]
                .fields
                .get("id")
                .is_some_and(|id| id.contains("preferences")),
            "the close button's id comes from the modal's: {clicks:?}"
        );
        assert!(
            trace
                .lines_in(clicks[0])
                .iter()
                .any(|line| line.message.contains("owner dismissed")),
            "the owner's line is inside the click group: {:?}",
            trace.lines()
        );
        assert_nothing_at_warn_or_error(trace, "clicking");
    });

    let (_bare, cx) = cx.add_window_view(|_, _| Bare);
    yard_log_capture::capture_logs(|trace| {
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });

        let lines = trace.lines();
        let draws: Vec<_> = lines
            .iter()
            .filter(|line| line.level == Level::TRACE && line.target.contains("yard_ui::modal"))
            .collect();
        assert_eq!(
            draws.len(),
            1,
            "a bare modal logs exactly one trace line per draw: {lines:?}"
        );
        let modal = draws[0];
        assert_eq!(
            modal.fields.get("id").map(String::as_str),
            Some("bare"),
            "the line names the modal's id: {modal:?}"
        );
        assert_eq!(
            modal.fields.get("headline").map(String::as_str),
            Some(""),
            "the line's headline field is empty: {modal:?}"
        );
        for (key, value) in [
            ("description", "false"),
            ("close_button", "false"),
            ("sections", "0"),
            ("footer", "false"),
        ] {
            assert_eq!(
                modal.fields.get(key).map(String::as_str),
                Some(value),
                "the line has {key}={value}: {modal:?}"
            );
        }
        assert_nothing_at_warn_or_error(trace, "drawing the bare modal");
    });
}
