yard_log_capture::install_before_main!();

#[path = "support/picker.rs"]
mod support;

use gpui::TestAppContext;
use support::{
    draw_no_pump, draw_settled, open_default_picker, send_key_no_pump, send_text_no_pump,
    type_settled,
};
use yard_log_capture::TraceLine;
use yard_ui::PickerItem;

const PRIVATE_QUERY: &str = "BÀNQUÉT_tést";
const PRIVATE_LABEL: &str = "secret: bànquét tést";

fn field<'a>(line: &'a TraceLine, key: &str) -> Option<&'a str> {
    line.fields.get(key).map(|v| v.trim_matches('"'))
}

#[gpui::test]
fn matching_logs_one_trace_line_per_shown_result_none_when_dropped_and_never_logs_text(
    cx: &mut TestAppContext,
) {
    let items = vec![
        PickerItem::new(PRIVATE_LABEL).alias("private_alias_token"),
        PickerItem::new("alpha one"),
        PickerItem::new("alpha two"),
    ];
    let mut open = open_default_picker(cx, items);
    draw_no_pump(&mut open.visual);

    let (lines, records) = yard_log_capture::capture_logs(|trace| {
        // Two completed queries: "alpha" (2 results) and "alpha one" (1 result).
        type_settled(&mut open.visual, "alpha");
        draw_settled(&mut open.visual);
        type_settled(&mut open.visual, " one");
        draw_settled(&mut open.visual);

        // Blank and separator-only queries count as empty and log no `items matched`.
        let before_blank = trace.lines().len();
        for query in [" ", "   ", "_", "::", " :: _ "] {
            send_key_no_pump(
                &mut open.visual,
                if cfg!(target_os = "macos") {
                    "cmd-a"
                } else {
                    "ctrl-a"
                },
            );
            send_key_no_pump(&mut open.visual, "backspace");
            send_text_no_pump(&mut open.visual, query);
            draw_no_pump(&mut open.visual);
            draw_settled(&mut open.visual);
        }
        let blank_matched: Vec<_> = trace.lines()[before_blank..]
            .iter()
            .filter(|line| {
                line.target.starts_with("yard_ui")
                    && line.level == tracing::Level::TRACE
                    && line.message.contains("items matched")
            })
            .cloned()
            .collect();
        assert!(
            blank_matched.is_empty(),
            "blank and separator-only queries must log no `items matched` line: {blank_matched:?}"
        );

        // Clear without pumping and type PRIVATE_QUERY while superseded searches are in flight.
        open.visual
            .simulate_keystrokes(if cfg!(target_os = "macos") {
                "cmd-a"
            } else {
                "ctrl-a"
            });
        open.visual.simulate_keystrokes("backspace");
        let before_dropped = trace.lines().len();
        send_text_no_pump(&mut open.visual, "alpha");
        // Supersede the "alpha" search before it runs.
        send_key_no_pump(
            &mut open.visual,
            if cfg!(target_os = "macos") {
                "cmd-a"
            } else {
                "ctrl-a"
            },
        );
        send_key_no_pump(&mut open.visual, "backspace");
        send_text_no_pump(&mut open.visual, PRIVATE_QUERY);
        draw_settled(&mut open.visual);

        let all_lines = trace.lines();
        let all_records = trace.records();

        // Check completed lines before the dropped burst.
        let completed_matched: Vec<_> = all_lines[..before_dropped]
            .iter()
            .filter(|line| {
                line.target.starts_with("yard_ui")
                    && line.level == tracing::Level::TRACE
                    && line.message.contains("items matched")
            })
            .collect();
        assert_eq!(
            completed_matched.len(),
            2,
            "one `items matched` line per shown query result: {completed_matched:?}"
        );
        assert_eq!(field(completed_matched[0], "query_length"), Some("5"));
        assert_eq!(field(completed_matched[0], "count"), Some("2"));
        assert_eq!(field(completed_matched[1], "query_length"), Some("9"));
        assert_eq!(field(completed_matched[1], "count"), Some("1"));

        // In the burst, the dropped "alpha" search must not log `items matched`;
        // only the final shown result for PRIVATE_QUERY logs.
        let burst_matched: Vec<_> = all_lines[before_dropped..]
            .iter()
            .filter(|line| {
                line.target.starts_with("yard_ui")
                    && line.level == tracing::Level::TRACE
                    && line.message.contains("items matched")
            })
            .collect();
        assert_eq!(
            burst_matched.len(),
            1,
            "dropped searches must emit no `items matched` line: {burst_matched:?}"
        );
        assert_eq!(
            field(burst_matched[0], "query_length"),
            Some(PRIVATE_QUERY.len().to_string().as_str())
        );
        assert_eq!(field(burst_matched[0], "count"), Some("1"));

        let lower_query = PRIVATE_QUERY.to_lowercase();
        let folded = yard_i18n::search_key(PRIVATE_QUERY);
        trace.assert_absent(
            &[
                PRIVATE_QUERY,
                lower_query.as_str(),
                folded.as_str(),
                "banquet",
                "alpha",
                PRIVATE_LABEL,
                "private_alias_token",
                "alpha one",
                "alpha two",
            ],
            "picker logs must never contain the query or any item label/alias",
        );

        (all_lines, all_records)
    });

    assert!(
        lines
            .iter()
            .all(|line| !matches!(line.level, tracing::Level::ERROR | tracing::Level::WARN)),
        "no ERROR/WARN trace lines: {lines:#?}"
    );
    assert!(
        records
            .iter()
            .all(|record| !matches!(record.level, log::Level::Error | log::Level::Warn)),
        "no ERROR/WARN diagnostic records: {records:#?}"
    );
}
