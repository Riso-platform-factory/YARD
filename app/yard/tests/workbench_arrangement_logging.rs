mod workbench_support;

use gpui::TestAppContext;
use workbench_support::*;
use yard_app::{
    Arrangement, BarSpan, Span,
    Span::{Full, Inset},
};
use yard_test::{TestApp, capture_logs, capture_trace};

fn boot(cx: &mut TestAppContext, arrangement: Arrangement) -> TestApp {
    let app = TestApp::builder()
        .application(yard::startup::application().workbench_with(arrangement))
        .extension("probe", with_bars)
        .boot(cx);
    resize(app.window().into(), cx, 1200., 900.);
    let mut visual = app.visual(cx);
    show_panel_and_secondary(&mut visual);
    app.draw(cx);
    app
}

fn mentions(value: &str, terms: &[&str]) {
    let words = value.to_ascii_lowercase().replace(['-', '_'], " ");
    for term in terms {
        assert!(words.contains(term), "missing {term:?} in {value:?}");
    }
}

fn about_arrangement(value: &str) -> bool {
    let value = value.to_ascii_lowercase();
    value.contains("arrang") || value.contains("workbench")
}

#[gpui::test]
fn placement_records_its_arrangement_and_redrawing_is_silent(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        let chosen = Arrangement::default().title_bar(BarSpan::new(Inset, Full));
        let app = boot(cx, chosen);
        let placements: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|group| group.name == "workbench-place")
            .collect();
        assert_eq!(placements.len(), 1);
        let arrangement = placements[0]
            .fields
            .get("arrangement")
            .expect("arrangement field");
        mentions(arrangement, &["title", "status", "panel", "full", "inset"]);
        // Unequal spans make it possible to distinguish the chosen arrangement
        // from a trace that always prints the same default.
        let arrangements = [
            Arrangement::default().status_bar(BarSpan::new(Inset, Full)),
            Arrangement::default()
                .status_bar(BarSpan::new(Full, Inset))
                .panel(BarSpan::new(Full, Inset)),
        ];
        let mut logged = vec![arrangement.clone()];
        for choice in arrangements {
            let mut context = cx.new_app();
            let start = trace.groups().len();
            boot(&mut context, choice);
            let groups = trace.groups();
            let mut placements = groups[start..]
                .iter()
                .filter(|group| group.name == "workbench-place");
            let placed = placements.next().expect("workbench placement at startup");
            assert!(
                placements.next().is_none(),
                "additional workbench placement"
            );
            let value = placed.fields.get("arrangement").expect("arrangement field");
            assert!(!logged.contains(value), "repeated arrangement {value:?}");
            logged.push(value.clone());
        }
        let lines = trace.lines().len();
        let groups = trace.groups().len();
        let records = trace.records().len();
        for _ in 0..3 {
            app.draw(cx);
        }
        // The existing title and status bars still trace their own rendering.
        let captured_groups = trace.groups();
        let new_groups = &captured_groups[groups..];
        for group in new_groups {
            assert!(
                !about_arrangement(&group.name) && !group.fields.contains_key("arrangement"),
                "arrangement group during redraw: {group:?}"
            );
        }
        for line in &trace.lines()[lines..] {
            assert!(
                !about_arrangement(&line.target)
                    && !about_arrangement(&line.message)
                    && !line.fields.contains_key("arrangement"),
                "arrangement event during redraw: {line:?}"
            );
        }
        for record in &trace.records()[records..] {
            assert!(
                !about_arrangement(&record.target) && !about_arrangement(&record.message),
                "arrangement diagnostic during redraw: {record:?}"
            );
        }
        assert_eq!(arrangement, &format!("{chosen:?}"));
        trace.assert_no_errors();
    });
}

#[gpui::test]
fn each_refused_arrangement_logs_one_error_and_uses_default_bounds(cx: &mut TestAppContext) {
    for (name, arrangement, terms) in [
        (
            "panel cuts a flank",
            Arrangement::default()
                .status_bar(BarSpan::both(Inset))
                .panel(BarSpan::new(Full, Inset)),
            &["panel", "status", "left"][..],
        ),
        (
            "crossed panel and status bar",
            Arrangement::default()
                .status_bar(BarSpan::new(Full, Inset))
                .panel(BarSpan::new(Inset, Full)),
            &["status", "panel", "left", "right"][..],
        ),
        (
            "crossed title and status bar",
            Arrangement::default()
                .title_bar(BarSpan::new(Inset, Full))
                .status_bar(BarSpan::new(Full, Inset)),
            &["title", "status", "left", "right"][..],
        ),
        (
            "crossed title and panel",
            Arrangement::default()
                .title_bar(BarSpan::new(Inset, Full))
                .panel(BarSpan::new(Full, Inset)),
            &["title", "panel", "left", "right"][..],
        ),
    ] {
        capture_trace(|trace| {
            let mut context = cx.new_app();
            let app = boot(&mut context, arrangement);
            let group = trace.group("workbench-place").expect("placement group");
            let errors: Vec<_> = trace
                .lines()
                .into_iter()
                .filter(|line| line.level == tracing::Level::ERROR)
                .collect();
            assert_eq!(errors.len(), 1, "{name}: {errors:?}");
            let error = &errors[0];
            assert_eq!(error.group, Some(group.id), "{name}: {error:?}");
            mentions(&format!("{} {:?}", error.message, error.fields), terms);
            assert_default_geometry(
                &mut app.visual(&context),
                context.read(yard_ui::ui_font_size),
            );
        });
    }
}

#[gpui::test]
fn part_b_accepts_thirty_of_the_sixty_four_span_combinations(cx: &mut TestAppContext) {
    const SPANS: [(Span, Span); 4] = [(Full, Full), (Full, Inset), (Inset, Full), (Inset, Inset)];
    // Rows are status spans and columns are panel spans, in SPANS order.
    const PANEL_WITHIN_STATUS: [[bool; 4]; 4] = [
        [true, true, true, true],
        [false, true, false, true],
        [false, false, true, true],
        [false, false, false, true],
    ];
    let mut accepted = 0;
    let mut refused = 0;
    let mut mismatches = Vec::new();
    for title in SPANS {
        let crosses_title = |bar| title.0 != title.1 && bar == (title.1, title.0);
        for (status, choices) in SPANS.into_iter().zip(PANEL_WITHIN_STATUS) {
            for (panel, valid_panel) in SPANS.into_iter().zip(choices) {
                let arrangement = Arrangement::default()
                    .title_bar(BarSpan::new(title.0, title.1))
                    .status_bar(BarSpan::new(status.0, status.1))
                    .panel(BarSpan::new(panel.0, panel.1));
                let expected_errors =
                    usize::from(!valid_panel || crosses_title(status) || crosses_title(panel));
                capture_trace(|trace| {
                    let mut context = cx.new_app();
                    TestApp::builder()
                        .application(yard::startup::application().workbench_with(arrangement))
                        .boot(&mut context);
                    let placement = trace.group("workbench-place").expect("placement group");
                    let errors: Vec<_> = trace
                        .lines()
                        .into_iter()
                        .filter(|line| line.level == tracing::Level::ERROR)
                        .collect();
                    match errors.as_slice() {
                        [] => accepted += 1,
                        [error] if error.group == Some(placement.id) => refused += 1,
                        _ => {}
                    }
                    if errors.len() != expected_errors
                        || errors.iter().any(|error| error.group != Some(placement.id))
                    {
                        mismatches.push(format!(
                            "{arrangement:?}: expected {expected_errors} placement errors, got {errors:?}"
                        ));
                    }
                });
            }
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
    assert_eq!((accepted, refused), (30, 34));
}
