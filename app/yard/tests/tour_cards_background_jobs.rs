#![cfg(feature = "dev")]

mod tour_cards_support;
use tour_cards_support::a11y;

use gpui::{Role, VisualTestContext, accesskit::Live};
use std::{collections::BTreeMap, sync::OnceLock, time::Duration};
use tour_cards_support::{
    BootedTour, RenderTrace, TourSpec, contains_rect, lock_tests,
    verify_tour_card_template_with_env,
    window_bars_support::{bounds, click, dispatch},
};
use tracing::Level;
use yard_shell::{
    JobSnapshot, JobState, Progress, background_jobs_debug_visible_text, background_jobs_snapshot,
};
use yard_test::{Trace, capture_logs_on_all_threads};
use yard_ui::feedback::Spinner;

const ENV: &str = "BACKGROUND_JOBS_TOUR";
const PREFIX: &str = "background-jobs-tour";
const TITLE: &str = "Background jobs";
const ITEM: &str = "yard-item-background-jobs";
const LABEL: &str = "background-jobs-status-label";
const POPUP: &str = "yard-popup-background-jobs";
const CLEAR: &str = "background-jobs-clear-finished";
const KNOWN: (&str, &str) = ("background-jobs-tour-start-known", "Start known progress");
const UNKNOWN: (&str, &str) = (
    "background-jobs-tour-start-unknown",
    "Start unknown progress",
);
const MANY: (&str, &str) = ("background-jobs-tour-start-ten", "Start ten jobs");
const FAIL: (&str, &str) = ("background-jobs-tour-start-failing", "Start a failing job");
const SHORT: (&str, &str) = ("background-jobs-tour-start-short", "Start a short job");
const SLOW: (&str, &str) = (
    "background-jobs-tour-start-slow",
    "Start a slow-to-cancel job",
);
const NEVER: (&str, &str) = (
    "background-jobs-tour-start-never",
    "Start a job that never stops",
);
// A distinct error message lets the log assertion detect accidental formatting of the error.
const PRIVATE_ERROR: &str = "background jobs tour private simulated failure";

fn spec() -> TourSpec {
    static EXTENSIONS: OnceLock<Vec<(&str, yard_app::Init)>> = OnceLock::new();
    let extensions = EXTENSIONS.get_or_init(|| {
        let registered = yard::dev::extensions();
        let tours: Vec<_> = registered
            .iter()
            .copied()
            .filter(|(name, _)| {
                matches!(
                    *name,
                    "review"
                        | "background_jobs_tour"
                        | "background_jobs_tour_peer"
                        | "command_palette"
                )
            })
            .collect();
        assert_eq!(
            tours
                .iter()
                .filter(|(name, _)| *name == "background_jobs_tour")
                .count(),
            1,
            "register background_jobs_tour exactly once in dev review"
        );
        tours
    });
    TourSpec::simple("background_jobs_tour", PREFIX, ENV, "progress", extensions)
        .with_expected_titles(&[TITLE])
}

fn clear_case() {
    // SAFETY: every test in this binary holds the tour lock.
    unsafe { std::env::remove_var(ENV) };
}

fn open(case: Option<&'static str>) -> BootedTour {
    clear_case();
    let extra_env: Vec<_> = case.into_iter().map(|value| (ENV, value)).collect();
    let mut tour = BootedTour::open_custom(
        spec().extensions,
        case.map(|value| (ENV, value)),
        &extra_env,
        16.,
        1400.,
        1200.,
    );
    tour.visual().update(|window, _| window.activate_window());
    tour.redraw();
    tour
}

fn jobs(tour: &BootedTour) -> Vec<JobSnapshot> {
    tour.cx.read(background_jobs_snapshot)
}

fn state(tour: &BootedTour, id: u64) -> JobState {
    jobs(tour)
        .into_iter()
        .find(|job| job.id == id)
        .expect("job row")
        .state
}

fn advance(tour: &mut BootedTour, millis: u64) {
    tour.cx
        .executor()
        .advance_clock(Duration::from_millis(millis));
    tour.cx.run_until_parked();
    tour.redraw();
}

fn eventually(tour: &mut BootedTour, within_ms: u64, done: impl Fn(&BootedTour) -> bool) {
    for _ in 0..within_ms / 50 {
        if done(tour) {
            return;
        }
        advance(tour, 50);
    }
    assert!(
        done(tour),
        "expected job state within {within_ms} ms of fake time"
    );
}

fn press(tour: &mut BootedTour, selector: &'static str) {
    click(&mut tour.visual(), selector);
    tour.redraw();
}

fn text(visual: &mut VisualTestContext, selector: &str) -> String {
    visual.update(|window, cx| {
        background_jobs_debug_visible_text(selector, window, cx)
            .unwrap_or_else(|| panic!("missing text at {selector}"))
            .to_string()
    })
}

fn assert_private(trace: &Trace, rows: &[JobSnapshot]) {
    let logs = format!(
        "{:?}{:?}{:?}",
        trace.groups(),
        trace.lines(),
        trace.records()
    );
    for row in rows {
        assert!(
            !logs.contains(row.title.as_ref()),
            "job title appeared in logs"
        );
    }
    assert!(
        !logs.contains(PRIVATE_ERROR),
        "job error text appeared in logs"
    );
}

fn run_groups(trace: &Trace) -> Vec<yard_test::TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|group| group.name == "job-run")
        .collect()
}

#[test]
fn unset_and_unknown_cases_are_inert() {
    let _lock = lock_tests();
    let baseline = BootedTour::open_custom(&[], None, &[], 16., 1400., 1200.).shaped_lines();
    for case in [None, Some("not-a-background-jobs-case")] {
        capture_logs_on_all_threads(|trace| {
            let mut tour = open(case);
            let render = RenderTrace::default();
            tour.redraw_capturing_in(trace, &render);
            assert_eq!(render.snapshot().cards, usize::from(case.is_some()));
            assert!(tour.visual().debug_bounds(spec().card_selector()).is_none());
            tour_cards_support::assert_refused_page(
                &mut tour,
                &baseline,
                "background_jobs_tour",
                case.is_some(),
            );
            assert!(jobs(&tour).is_empty());
            assert_eq!(
                trace.warnings().iter().any(|warning| warning.contains(ENV))
                    || trace.lines().iter().any(|line| {
                        line.level == Level::WARN && line.fields.values().any(|value| value == ENV)
                    }),
                case.is_some(),
                "only the unknown case should warn about {ENV}"
            );
        });
    }
}

#[test]
fn each_case_draws_one_template_card_with_its_controls() {
    let _lock = lock_tests();
    clear_case();
    for (case, controls) in [
        ("progress", &[KNOWN, UNKNOWN][..]),
        ("many", &[MANY][..]),
        ("failure", &[FAIL][..]),
        ("quit", &[SHORT, SLOW, NEVER][..]),
    ] {
        let mut spec = spec();
        spec.expects_neighbour_pair = controls.len() > 1;
        // Exercise the common metrics, style, and narrow-window checks.
        verify_tour_card_template_with_env(spec, case);
        let mut tour = open(Some(case));
        let render = RenderTrace::default();
        tour.redraw_capturing(&render);
        assert_eq!(render.snapshot().cards, 1, "{case}");
        let lines = tour.shaped_lines();
        let mut visual = tour.visual();
        let card = bounds(&mut visual, spec.card_selector());
        assert_eq!(
            lines.iter().filter(|line| line.as_str() == TITLE).count(),
            2
        );
        for (selector, label) in controls {
            assert!(
                contains_rect(card, bounds(&mut visual, selector)),
                "{case}: {selector}"
            );
            assert!(lines.iter().any(|line| line == label), "{case}: {label}");
        }
        for (selector, label) in [KNOWN, UNKNOWN, MANY, FAIL, SHORT, SLOW, NEVER] {
            if !controls.contains(&(selector, label)) {
                assert!(
                    visual.debug_bounds(selector).is_none(),
                    "{case}: unexpected {label}"
                );
            }
        }
        assert!(
            jobs(&tour).is_empty(),
            "{case} should wait for a button press"
        );
    }
}

#[test]
fn progress_jobs_appear_in_the_status_item_and_list_then_succeed() {
    let _lock = lock_tests();
    let mut tour = open(Some("progress"));
    tour.visual().simulate_accessibility_activation();
    tour.visual().update(|window, cx| {
        use gpui::AppContext;
        let ext = yard_shell::Extension::new(cx, "frame_recorder").unwrap();
        ext.register_view(
            cx,
            yard_app::View::new("frames").at(yard_app::SideBar::Right),
            |_, cx| cx.new(|_| a11y::FrameRecorder).into(),
        );
        ext.show_view(window, cx, "frames");
    });
    capture_logs_on_all_threads(|trace| {
        tour.visual().update(|_, cx| cx.set_reduce_motion(true));
        press(&mut tour, KNOWN.0);
        assert_eq!(jobs(&tour).len(), 1);
        let known = jobs(&tour).remove(0);
        assert_eq!(known.state, JobState::Running);
        eventually(&mut tour, 2_000, |tour| {
            jobs(tour).iter().any(|job| {
                job.state == JobState::Running
                    && matches!(job.progress, Progress::Determinate { completed, total } if completed > 0. && completed < total)
            })
        });
        let summary = text(&mut tour.visual(), LABEL);
        assert!(
            summary.starts_with(known.title.as_ref()) && summary.ends_with('%'),
            "{summary}"
        );

        press(&mut tour, UNKNOWN.0);
        let rows = jobs(&tour);
        assert_eq!(rows.len(), 2);
        let unknown = rows.iter().find(|job| job.id != known.id).unwrap();
        assert_eq!(unknown.state, JobState::Running);
        assert_eq!(unknown.progress, Progress::Indeterminate);
        assert_eq!(text(&mut tour.visual(), LABEL), "2 jobs");
        tour.visual().update(|window, cx| {
            assert!(Spinner::debug_paint("background-jobs-status-spinner", window, cx).is_some());
        });
        press(&mut tour, ITEM);
        bounds(&mut tour.visual(), POPUP);
        tour.visual().simulate_keystrokes("escape");
        tour.redraw();
        assert!(tour.visual().debug_bounds(POPUP).is_none());

        let mut visual = tour.visual();
        dispatch(&mut visual, "command_palette::Toggle");
        tour.redraw();
        visual.simulate_input("Show Background Jobs");
        tour.redraw();
        visual.simulate_keystrokes("enter");
        tour.redraw();
        bounds(&mut visual, POPUP);
        assert_eq!(
            text(&mut visual, row_selector("state", unknown.id)),
            "Running"
        );
        let spinner = format!("background-jobs-spinner-{}", unknown.id);
        let rotation = |tour: &BootedTour| {
            tour.visual().update(|window, cx| {
                Spinner::debug_paint(spinner.clone(), window, cx)
                    .expect("indeterminate spinner")
                    .rotation_turns
            })
        };
        let before = rotation(&tour);
        advance(&mut tour, 100);
        assert_eq!(
            rotation(&tour),
            before,
            "reduced motion keeps the spinner still"
        );
        let tree = a11y::draw_tree(&mut visual);
        let indicators: Vec<_> = tree
            .nodes
            .iter()
            .filter(|(_, n)| n.role() == Role::ProgressIndicator)
            .collect();
        assert_eq!(indicators.len(), 1);
        assert_eq!(indicators[0].1.label(), Some(known.title.as_ref()));
        let value = indicators[0]
            .1
            .numeric_value()
            .expect("known progress value");
        let max = indicators[0]
            .1
            .max_numeric_value()
            .expect("known progress total");
        assert!(value > 0. && value < max);

        let existing_live: Vec<_> = tree
            .nodes
            .iter()
            .filter(|(_, node)| node.live() == Some(Live::Polite))
            .map(|(id, _)| *id)
            .collect();
        a11y::take_frames(&mut visual);
        let mut published = BTreeMap::new();
        for _ in 0..180 {
            // Move the clock without polling so a later redraw cannot hide a publication.
            tour.cx
                .dispatcher
                .scheduler()
                .clock()
                .advance(Duration::from_millis(50));
            while tour.cx.executor().tick() {
                for frame in a11y::take_frames(&mut visual) {
                    for (id, node) in frame.nodes {
                        if node.live() == Some(Live::Polite) && !existing_live.contains(&id) {
                            published.insert(id, node.label().expect("live label").to_owned());
                        }
                    }
                }
            }
            if published.len() >= 2
                && jobs(&tour)
                    .iter()
                    .all(|job| job.state == JobState::Succeeded)
            {
                break;
            }
        }
        assert_eq!(state(&tour, known.id), JobState::Succeeded);
        assert_eq!(state(&tour, unknown.id), JobState::Succeeded);
        assert_eq!(published.len(), 2, "{published:?}");
        for row in &rows {
            assert_eq!(
                published
                    .values()
                    .filter(
                        |label| label.contains(row.title.as_ref()) && label.contains("Succeeded")
                    )
                    .count(),
                1
            );
        }
        advance(&mut tour, 100);
        visual.update(|window, _| {
            assert!(
                a11y::last_tree(window)
                    .nodes
                    .iter()
                    .all(|(id, node)| existing_live.contains(id)
                        || node.live() != Some(Live::Polite))
            );
        });
        assert_eq!(
            trace
                .groups()
                .iter()
                .filter(|group| group.name == "job-submit")
                .count(),
            2
        );
        let runs = run_groups(trace);
        assert_eq!(runs.len(), 2);
        for run in &runs {
            assert!(trace.lines_in(run).iter().any(|line| {
                line.level == Level::DEBUG
                    && line
                        .fields
                        .get("result")
                        .is_some_and(|result| result == "succeeded")
            }));
        }
        assert_private(trace, &rows);
    });
}

fn row_selector(part: &str, id: u64) -> &'static str {
    // GPUI takes static debug selectors. This binary uses only a few job IDs.
    format!("background-jobs-{part}-{id}").leak()
}

#[test]
fn many_jobs_obey_both_limits_and_cancel_through_the_list() {
    let _lock = lock_tests();
    let mut tour = open(Some("many"));
    tour.visual().simulate_accessibility_activation();
    capture_logs_on_all_threads(|trace| {
        press(&mut tour, MANY.0);
        let rows = jobs(&tour);
        assert_eq!(rows.len(), 10);
        assert_eq!(
            rows.iter()
                .filter(|job| job.state == JobState::Running)
                .count(),
            4
        );
        assert_eq!(
            rows.iter()
                .filter(|job| job.state == JobState::Queued)
                .count(),
            6
        );
        let mut by_extension = BTreeMap::new();
        for run in run_groups(trace) {
            *by_extension
                .entry(run.fields["extension"].clone())
                .or_insert(0) += 1;
        }
        assert_eq!(by_extension.into_values().collect::<Vec<_>>(), [2, 2]);

        press(&mut tour, ITEM);
        let waiting_index = rows
            .iter()
            .position(|job| job.state == JobState::Queued)
            .unwrap();
        let waiting = rows[waiting_index].id;
        let mut visual = tour.visual();
        // Tabs follow the list's job order and reveal rows below the scroll fold.
        for _ in 0..=waiting_index {
            visual.simulate_keystrokes("tab");
            tour.redraw();
        }
        assert_focused(
            &mut visual,
            &format!("Cancel {}", rows[waiting_index].title),
        );
        visual.simulate_keystrokes("enter");
        tour.redraw();
        assert_eq!(state(&tour, waiting), JobState::Cancelled);
        assert!(
            visual
                .debug_bounds(row_selector("cancel", waiting))
                .is_none()
        );
        assert_focused(
            &mut visual,
            &format!("Cancel {}", rows[waiting_index + 1].title),
        );
        assert!(
            !run_groups(trace)
                .iter()
                .any(|run| run.fields["job"] == waiting.to_string())
        );

        // Reopen at the top of the list before cancelling the first running row.
        visual.simulate_keystrokes("escape");
        tour.redraw();
        press(&mut tour, ITEM);
        let first = rows[0].id;
        visual.simulate_keystrokes("tab");
        tour.redraw();
        assert_focused(&mut visual, &format!("Cancel {}", rows[0].title));
        visual.simulate_keystrokes("enter");
        tour.redraw();
        assert_eq!(state(&tour, first), JobState::Cancelling);
        assert_eq!(
            text(&mut visual, row_selector("state", first)),
            "Cancelling"
        );
        assert_focused(&mut visual, &format!("Cancel {}", rows[1].title));
        eventually(&mut tour, 3_000, |tour| {
            state(tour, first) == JobState::Cancelled
        });
        press(&mut tour, CLEAR);
        assert!(!jobs(&tour).is_empty());
        assert!(
            jobs(&tour)
                .iter()
                .all(|job| matches!(job.state, JobState::Running | JobState::Queued))
        );
        assert_private(trace, &rows);
    });
}

fn assert_focused(visual: &mut VisualTestContext, label: &str) {
    visual.update(|window, _| {
        let tree = a11y::last_tree(window);
        let (_, node) = tree
            .nodes
            .iter()
            .find(|(id, _)| *id == tree.focus)
            .expect("focused job control");
        assert_eq!(node.label(), Some(label));
    });
}

fn has_toast(tour: &BootedTour) -> bool {
    tour.visual()
        .update(|window, cx| yard_shell::has_toast(window, cx))
}

#[test]
fn two_failures_share_one_actionable_toast_and_keep_private_text_out_of_logs() {
    let _lock = lock_tests();
    let mut tour = open(Some("failure"));
    capture_logs_on_all_threads(|trace| {
        press(&mut tour, FAIL.0);
        press(&mut tour, FAIL.0);
        assert_eq!(jobs(&tour).len(), 2);
        eventually(&mut tour, 5_000, |tour| {
            jobs(tour).iter().all(|job| job.state == JobState::Failed)
        });
        advance(&mut tour, 200);
        assert!(has_toast(&tour));
        assert!(
            tour.shaped_lines()
                .iter()
                .any(|line| line.contains("background jobs failed"))
        );
        assert_eq!(text(&mut tour.visual(), "TOAST-ACTION"), "Show Jobs");
        press(&mut tour, "TOAST-ACTION");
        let mut visual = tour.visual();
        bounds(&mut visual, POPUP);
        for row in jobs(&tour) {
            assert_eq!(text(&mut visual, row_selector("state", row.id)), "Failed");
        }
        advance(&mut tour, 200);
        assert!(!has_toast(&tour));
        assert_eq!(
            trace
                .groups()
                .iter()
                .filter(|group| group.name == "toast-show")
                .count(),
            1
        );
        assert_private(trace, &jobs(&tour));
    });
}

fn quit(tour: &mut BootedTour) {
    tour.cx
        .update(|cx| yard_shell::dispatch_action(cx, &yard_shell::Quit));
    tour.redraw();
}

// GPUI's test platform does not exit. Part C observes the trace at the commit.
fn committed(trace: &Trace) -> usize {
    trace
        .groups()
        .iter()
        .filter(|group| group.name == "app-quit")
        .flat_map(|group| trace.lines_in(group))
        .filter(|line| line.level == Level::DEBUG && line.message == "quitting")
        .count()
}

fn prompt(tour: &mut BootedTour) {
    quit(tour);
    assert!(tour.visual().update(|window, _| window.has_active_prompt()));
    let lines = tour.shaped_lines();
    for label in [
        "Background jobs are still running",
        "Keep Open",
        "Cancel Jobs and Quit",
        "Wait and Quit",
    ] {
        assert!(
            lines.iter().any(|line| line == label),
            "missing prompt text {label}: {lines:?}"
        );
    }
    let job_count = jobs(tour).len().to_string();
    assert!(
        lines
            .iter()
            .any(|line| line.contains("job")
                && line.split_whitespace().any(|word| word == job_count))
    );
}

#[test]
fn quit_case_uses_the_shell_prompt_for_each_answer() {
    let _lock = lock_tests();
    for (keys, index) in [
        ("enter", "0"),
        ("escape", "0"),
        ("tab enter", "1"),
        ("tab tab enter", "2"),
    ] {
        let mut tour = open(Some("quit"));
        tour.cx.update(yard_shell::install_prompt_renderer);
        capture_logs_on_all_threads(|trace| {
            press(&mut tour, SHORT.0);
            let short = jobs(&tour).remove(0);
            press(&mut tour, SLOW.0);
            let rows = jobs(&tour);
            assert_eq!(rows.len(), 2);
            assert!(rows.iter().all(|job| job.state == JobState::Running));
            prompt(&mut tour);
            let prompt_group = trace.group("prompt").expect("warning prompt");
            assert_eq!(
                prompt_group.fields.get("level").map(String::as_str),
                Some("warning")
            );
            tour.visual().simulate_keystrokes(keys);
            tour.redraw();
            assert!(!tour.visual().update(|window, _| window.has_active_prompt()));
            assert!(trace.lines().iter().any(|line| {
                line.message == "answered"
                    && line
                        .fields
                        .get("answer")
                        .is_some_and(|answer| answer == index)
            }));
            assert_eq!(committed(trace), 0);
            match index {
                "0" => {
                    assert_eq!(
                        tour.cx.read(|cx| cx.windows()),
                        vec![tour.app.window().into()]
                    );
                    assert!(jobs(&tour).iter().all(|job| job.state == JobState::Running));
                }
                "1" => {
                    let slow = rows.iter().find(|job| job.id != short.id).unwrap();
                    assert_eq!(state(&tour, slow.id), JobState::Cancelling);
                    eventually(&mut tour, 9_950, |_| committed(trace) == 1);
                    assert_eq!(state(&tour, slow.id), JobState::Cancelled);
                }
                "2" => {
                    assert_eq!(state(&tour, short.id), JobState::Running);
                    eventually(&mut tour, 9_950, |_| committed(trace) == 1);
                    assert!(
                        jobs(&tour)
                            .iter()
                            .all(|job| job.state == JobState::Succeeded)
                    );
                }
                _ => unreachable!(),
            }
            assert_private(trace, &rows);
        });
    }
}

#[test]
fn never_ending_job_times_out_at_ten_seconds_and_keeps_the_window_open() {
    let _lock = lock_tests();
    let mut tour = open(Some("quit"));
    tour.cx.update(yard_shell::install_prompt_renderer);
    capture_logs_on_all_threads(|trace| {
        press(&mut tour, NEVER.0);
        let rows = jobs(&tour);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].state, JobState::Running);
        prompt(&mut tour);
        tour.visual().simulate_keystrokes("tab tab enter");
        tour.redraw();
        advance(&mut tour, 9_999);
        assert_eq!(committed(trace), 0);
        assert!(!has_toast(&tour));
        advance(&mut tour, 1);
        assert_eq!(committed(trace), 0);
        assert_eq!(
            tour.cx.read(|cx| cx.windows()),
            vec![tour.app.window().into()]
        );
        assert_eq!(state(&tour, rows[0].id), JobState::Running);
        assert!(has_toast(&tour));
        assert!(
            tour.shaped_lines()
                .iter()
                .any(|line| line.contains("The application is still open"))
        );
        assert_eq!(
            trace
                .groups()
                .iter()
                .filter(|group| group.name == "toast-show")
                .count(),
            1
        );
        press(&mut tour, SHORT.0);
        assert_eq!(jobs(&tour).len(), 2, "timeout releases admission");
        assert_private(trace, &rows);
    });
}

#[test]
fn closing_one_of_two_windows_leaves_the_tour_job_running_without_a_prompt() {
    let _lock = lock_tests();
    let mut tour = open(Some("quit"));
    tour.cx.update(yard_shell::install_prompt_renderer);
    capture_logs_on_all_threads(|trace| {
        press(&mut tour, NEVER.0);
        let rows = jobs(&tour);
        assert_eq!(rows.len(), 1);
        let second = {
            let __yard_open = tour
                .cx
                .update(|cx| cx.open_window(Default::default(), yard_shell::new_shell));
            let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
            let __yard_out = __yard_slot.clone();
            tour.cx.update(|__yard_cx| {
                __yard_cx
                    .spawn(async move |_| {
                        *__yard_out.borrow_mut() = Some(__yard_open.await);
                    })
                    .detach();
            });
            tour.cx.run_until_parked();
            __yard_slot
                .borrow_mut()
                .take()
                .expect("window open task completed")
                .unwrap()
        };
        let mut visual = VisualTestContext::from_window(second.into(), &tour.cx);
        assert!(!visual.simulate_close(), "YARD owns the close commit");
        tour.cx.run_until_parked();
        assert_eq!(
            tour.cx.read(|cx| cx.windows()),
            vec![tour.app.window().into()]
        );
        assert!(trace.group("job-quit-check").is_none());
        assert!(!tour.visual().update(|window, _| window.has_active_prompt()));
        assert_eq!(state(&tour, rows[0].id), JobState::Running);
        assert_private(trace, &rows);
    });
}
