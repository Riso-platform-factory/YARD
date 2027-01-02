yard_log_capture::install_before_main!();

use gpui::{
    IntoElement, Modifiers, ParentElement, SharedString, Styled, TestAppContext, VisualTestContext,
    Window, div, px, size,
};
use yard_ui::Dropdown;

const PRIVATE_QUERY: &str = "SÉCRET_QUERY";
const PRIVATE_OPTION_A: &str = "PrivateOptionAlpha";
const PRIVATE_OPTION_B: &str = "Secret Query Target";

struct LoggingHost;

impl gpui::Render for LoggingHost {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let options: Vec<SharedString> = vec![PRIVATE_OPTION_A.into(), PRIVATE_OPTION_B.into()];
        div().size_full().child(
            Dropdown::new("secret-choice", "Secret choice", options, Some(0))
                .searchable()
                .on_select(|_, _, _| {}),
        )
    }
}

fn pump(visual: &mut VisualTestContext, frames: usize) {
    visual.run_until_parked();
    for _ in 0..frames {
        visual.update(|w, cx| {
            w.simulate_next_frame(cx);
            w.refresh();
            w.draw(cx).clear(cx);
        });
        visual.run_until_parked();
    }
}

#[gpui::test]
fn searchable_dropdown_logs_popover_lifecycle_and_never_logs_option_or_query_text(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| {
        yard_ui::init(cx);
        yard_ui::bind_text_input_keys(cx);
    });
    let window = cx.open_window(size(px(640.), px(480.)), |_, _| LoggingHost);
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    pump(&mut visual, 2);

    let (groups, lines, records) = yard_log_capture::capture_logs(|trace| {
        let trigger = visual
            .debug_bounds("secret-choice")
            .expect("trigger bounds");
        visual.simulate_click(trigger.center(), Modifiers::default());
        pump(&mut visual, 3);

        visual.simulate_input(PRIVATE_QUERY);
        pump(&mut visual, 2);

        visual.simulate_keystrokes("escape");
        pump(&mut visual, 2);

        let lower_query = PRIVATE_QUERY.to_lowercase();
        let folded = yard_i18n::search_key(PRIVATE_QUERY);
        trace.assert_absent(
            &[
                PRIVATE_QUERY,
                lower_query.as_str(),
                folded.as_str(),
                PRIVATE_OPTION_A,
                PRIVATE_OPTION_B,
            ],
            "searchable dropdown logs must never contain option or query text",
        );

        (trace.groups(), trace.lines(), trace.records())
    });

    assert!(
        groups.iter().any(|g| g.name == "popover-open"),
        "opening searchable dropdown must open popover-open lifecycle group: {groups:#?}"
    );
    assert!(
        lines.iter().any(|l| {
            l.message == "closed popover"
                && l.fields.get("reason").map(|v| v.trim_matches('"')) == Some("escape")
        }),
        "closing with Escape must log closed popover with reason=escape: {lines:#?}"
    );
    assert!(
        lines
            .iter()
            .all(|l| !matches!(l.level, tracing::Level::ERROR | tracing::Level::WARN)),
        "unexpected ERROR/WARN trace lines: {lines:#?}"
    );
    assert!(
        records
            .iter()
            .all(|r| !matches!(r.level, log::Level::Error | log::Level::Warn)),
        "unexpected ERROR/WARN diagnostic records: {records:#?}"
    );
}
