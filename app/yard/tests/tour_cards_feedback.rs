#![cfg(feature = "dev")]

mod tour_cards_support;
use tour_cards_support::a11y;

use gpui::{
    FocusHandle, Pixels,
    accesskit::{Live, Role},
    point, px,
};
use serde_json::json;
use std::{sync::OnceLock, time::Duration};
use tour_cards_support::{
    BootedTour, RenderTrace, TourSpec, approx, contains_rect, lock_tests, quads,
    verify_tour_card_template_with_env,
    window_bars_support::{bounds, click},
};
use yard_test::{Trace, capture_logs};

const ENV: &str = "FEEDBACK_TOUR";
const ADVANCE: &str = "feedback-tour-advance";
const SEND_THREE: &str = "feedback-tour-send-three";
const SEND_FOLLOW_UP: &str = "feedback-tour-send-follow-up";
const SEND_25: &str = "feedback-tour-send-25";
const SPINNERS: [&str; 2] = ["feedback-tour-spinner", "feedback-tour-spinner-small"];
const EMPTY_TITLES: &[&str] = &["Get started", "No results"];
const BATCH: &str = "Feedback toast ";
const WITH_ACTION: &str = "Feedback toast with follow-up";
const FOLLOW_UP: &str = "Feedback follow-up toast";
const TOAST_ACTION: &str = "Send follow-up";

fn spec() -> TourSpec {
    static EXTENSIONS: OnceLock<[(&str, yard_app::Init); 1]> = OnceLock::new();
    let extensions = EXTENSIONS.get_or_init(|| {
        let registered = yard::dev::extensions();
        let mut tours = registered
            .into_iter()
            .filter(|(name, _)| *name == "feedback_tour");
        let tour = tours.next().expect("register feedback_tour in dev review");
        assert!(tours.next().is_none(), "register feedback_tour only once");
        [tour]
    });
    TourSpec::simple(
        "feedback_tour",
        "feedback-tour",
        ENV,
        "progress",
        extensions,
    )
    .with_expected_titles(&["Feedback"])
}

fn open(case: &str) -> BootedTour {
    BootedTour::open_with_env(spec(), Some(case), 16., 1400., 1200.)
}

#[test]
fn each_case_uses_one_template_card_and_the_tour_is_inert_when_unset() {
    let _lock = lock_tests();
    let tour = spec();
    for (case, case_spec) in [
        (
            "progress",
            tour.without_status()
                .single_control()
                .with_control_selectors(&[ADVANCE]),
        ),
        (
            "messages",
            // EmptyState draws its own small Headline inside the card.
            tour.single_control().with_non_card_texts(EMPTY_TITLES),
        ),
        (
            "queue",
            tour.with_control_selectors(&[SEND_THREE, SEND_FOLLOW_UP, SEND_25]),
        ),
    ] {
        // SAFETY: all tests in this binary hold the shared tour lock when booting or drawing.
        unsafe { std::env::remove_var(ENV) };
        verify_tour_card_template_with_env(case_spec, case);
        let draw = RenderTrace::default();
        open(case).redraw_capturing(&draw);
        assert_eq!(draw.snapshot().cards, 1, "{case}");
    }
}

#[test]
fn unknown_case_warns_and_draws_one_refusal_card() {
    let _lock = lock_tests();
    let baseline = BootedTour::open_custom(&[], None, &[], 16., 1400., 1200.).shaped_lines();
    for _ in 0..20 {
        capture_logs(|trace| {
            let mut tour = open("unknown-feedback-case");
            let draw = RenderTrace::default();
            tour.redraw_capturing_in(trace, &draw);
            assert_eq!(draw.snapshot().cards, 1);
            tour_cards_support::assert_refused_page(&mut tour, &baseline, "feedback_tour", true);
            assert!(
                trace.warnings().iter().any(|warning| {
                    warning.contains(ENV) || warning.contains("unknown-feedback-case")
                }),
                "expected an unknown-case WARN, got {:?}",
                trace.warnings()
            );
            trace.assert_no_errors();
        });
    }
}

fn tick(tour: &mut BootedTour, millis: u64) {
    tour.cx.run_until_parked();
    tour.cx
        .executor()
        .advance_clock(Duration::from_millis(millis));
    tour.visual()
        .update(|window, cx| window.simulate_next_frame(cx));
    tour.redraw();
}

fn segment_center(tour: &BootedTour) -> Pixels {
    let mut visual = tour.visual();
    for id in SPINNERS {
        let circle: &'static str = format!("{id}/circle").leak();
        bounds(&mut visual, circle);
    }
    bounds(&mut visual, "feedback-tour-indeterminate/segment")
        .center()
        .x
}

fn callout_surface_paint(
    visual: &mut gpui::VisualTestContext,
    selector: &'static str,
) -> (gpui::Hsla, gpui::Hsla) {
    let surface = bounds(visual, selector).dilate(px(2.));
    visual.update(|window, _| {
        let scale = window.scale_factor();
        let unscale = |value: gpui::ScaledPixels| px(value.as_f32() / scale);
        let reconstructed = quads::reconstruct_quads(&window.painted_quads());
        let inside: Vec<_> = reconstructed
            .iter()
            .filter(|quad| contains_rect(surface, quad.bounds.map(unscale)))
            .collect();
        let background = inside
            .iter()
            .find_map(|quad| quad.background.as_solid().filter(|color| color.a > 1e-3))
            .unwrap_or_else(|| panic!("{selector}: missing background quad in {inside:?}"));
        let border = inside
            .iter()
            .find_map(|quad| {
                (quad.border_widths.top.as_f32() / scale > 0. && quad.border_color.a > 1e-3)
                    .then_some(quad.border_color)
            })
            .unwrap_or_else(|| panic!("{selector}: missing top border quad in {inside:?}"));
        (background, border)
    })
}

#[test]
fn advance_fills_the_bar_and_reduced_motion_freezes_all_indicators() {
    let _lock = lock_tests();
    let mut tour = open("progress");
    tour.visual().update(|_, cx| cx.set_reduce_motion(false));
    tour.redraw();
    let mut visual = tour.visual();
    assert!(tour.shaped_lines().iter().any(|line| line == "Advance"));
    let fill = |visual: &mut gpui::VisualTestContext| {
        visual
            .debug_bounds("feedback-tour-determinate/fill")
            .map_or(px(0.), |fill| fill.size.width)
    };
    let percentage = |tour: &mut BootedTour, visual: &mut gpui::VisualTestContext| {
        bounds(visual, "feedback-tour-determinate/percentage");
        tour.shaped_lines()
            .into_iter()
            .find_map(|line| line.strip_suffix('%')?.parse::<u32>().ok())
            .expect("visible percentage")
    };
    let width = bounds(&mut visual, "feedback-tour-determinate/track")
        .size
        .width;
    assert_eq!(fill(&mut visual), px(0.));
    assert_eq!(percentage(&mut tour, &mut visual), 0);
    let mut previous = px(0.);
    for _ in 0..100 {
        click(&mut visual, ADVANCE);
        tour.redraw();
        let next = fill(&mut visual);
        assert!(next > previous && next <= width, "{previous:?} -> {next:?}");
        let displayed = percentage(&mut tour, &mut visual) as f32;
        assert!((100. * next.as_f32() / width.as_f32() - displayed).abs() <= 1.);
        if next == width {
            break;
        }
        previous = next;
    }
    assert!(previous > px(0.), "show a partway value before completion");
    assert_eq!(fill(&mut visual), width);
    assert_eq!(percentage(&mut tour, &mut visual), 100);

    let snapshot = a11y::draw_tree(&mut visual);
    let indicators: Vec<_> = snapshot
        .nodes
        .iter()
        .map(|(_, n)| n)
        .filter(|node| node.role() == Role::ProgressIndicator)
        .collect();
    assert_eq!(indicators.len(), 4);
    assert!(
        indicators
            .iter()
            .all(|node| node.label().is_some_and(|s| !s.is_empty()))
    );
    assert_eq!(
        indicators
            .iter()
            .filter(|node| node.numeric_value().is_some())
            .count(),
        1
    );
    for selector in [
        "feedback-tour-spinner/label",
        "feedback-tour-spinner-small/label",
    ] {
        bounds(&mut visual, selector);
    }
    let start = segment_center(&tour);
    tick(&mut tour, 500);
    let quarter = segment_center(&tour);
    assert_ne!(start, quarter);
    tick(&mut tour, 1500);
    assert!(approx(segment_center(&tour), start));
    assert!(
        visual.update(|window, cx| window.simulate_next_frame(cx)) > 0,
        "active indicators request frames"
    );
    visual.update(|_, cx| cx.set_reduce_motion(true));
    tour.redraw();
    let still = segment_center(&tour);
    assert!(approx(
        still,
        bounds(&mut visual, "feedback-tour-indeterminate/track")
            .center()
            .x
    ));
    tick(&mut tour, 700);
    assert_eq!(segment_center(&tour), still);
    assert_eq!(
        visual.update(|window, cx| window.simulate_next_frame(cx)),
        0,
        "reduced motion requests no frames"
    );
    visual.update(|_, cx| cx.set_reduce_motion(false));
    tour.redraw();
    let resumed = segment_center(&tour);
    assert!(
        visual.update(|window, cx| window.simulate_next_frame(cx)) > 0,
        "resumed indicators request frames"
    );
    tick(&mut tour, 500);
    assert_ne!(segment_center(&tour), resumed);
}

#[test]
fn messages_draws_each_severity_and_count_and_runs_the_controls() {
    let _lock = lock_tests();
    capture_logs(|trace| {
        let mut tour = open("messages");
        let mut visual = tour.visual();
        let callouts = [
            "feedback-tour-info/surface",
            "feedback-tour-success/surface",
            "feedback-tour-warning/surface",
            "feedback-tour-error/surface",
        ];
        let dark = callouts.map(|selector| callout_surface_paint(&mut visual, selector));
        tour.app.write_settings(
            &mut tour.cx,
            json!({
                "theme": { "mode": "light", "ui_font_size": 16., "ui_density": "default" },
                "accessibility": { "scale_text": false }
            }),
        );
        tour.redraw();
        let light = callouts.map(|selector| callout_surface_paint(&mut visual, selector));
        for (dark, light) in dark.into_iter().zip(light) {
            assert_ne!(dark, light, "callout paint must follow the theme");
        }
        let lines = tour.shaped_lines();
        for (selector, display, full) in [
            ("feedback-tour-badge-zero/count", "0", 0),
            ("feedback-tour-badge-one/count", "1", 1),
            ("feedback-tour-badge-limit/count", "99", 99),
            ("feedback-tour-badge-over/count", "99+", 100),
        ] {
            let rect = bounds(&mut visual, selector);
            assert!(rect.size.width > px(0.) && rect.size.height > px(0.));
            assert!(
                lines.iter().any(|line| line == display),
                "expected badge text {display:?} in {lines:?}"
            );
            let tree = a11y::draw_tree(&mut visual);
            assert!(
                tree.nodes.iter().any(|(_, node)| {
                    node.role() == Role::Label
                        && node.label().is_some_and(|label| {
                            label.split_once(' ').is_some_and(|(count, description)| {
                                count.parse() == Ok(full) && !description.is_empty()
                            })
                        })
                }),
                "badge should announce {full}"
            );
        }
        let tree = a11y::draw_tree(&mut visual);
        let card = bounds(&mut visual, "feedback-tour-card");
        let scale = visual.update(|w, _| w.scale_factor());
        let groups: Vec<_> = tree
            .nodes
            .iter()
            .map(|(_, n)| n)
            .filter(|node| {
                node.role() == Role::Group
                    && node.bounds().is_some_and(|rect| {
                        let x0 = px((rect.x0 / f64::from(scale)) as f32);
                        let y0 = px((rect.y0 / f64::from(scale)) as f32);
                        let x1 = px((rect.x1 / f64::from(scale)) as f32);
                        let y1 = px((rect.y1 / f64::from(scale)) as f32);
                        x0 >= card.left() - px(1.)
                            && x1 <= card.right() + px(1.)
                            && y0 >= card.top() - px(1.)
                            && y1 <= card.bottom() + px(1.)
                    })
            })
            .collect();
        assert_eq!(groups.len(), 6, "four callouts and two empty states");
        for title in EMPTY_TITLES {
            assert!(groups.iter().any(|node| node.label() == Some(*title)));
        }
        let mut private: Vec<_> = groups
            .iter()
            .flat_map(|node| [node.label(), node.description()])
            .flatten()
            .collect();
        for (live, title, body) in [
            (
                Live::Polite,
                "Review your files",
                "Take a moment to check the files you selected and confirm that they are ready to import.",
            ),
            (
                Live::Assertive,
                "Import failed",
                "One of the selected files could not be read.",
            ),
        ] {
            let (id, node) = tree
                .nodes
                .iter()
                .find(|(_, node)| node.live() == Some(live))
                .expect("announced callout");
            let message = format!("{title}. {body}");
            assert_eq!(node.label(), Some(message.as_str()));
            assert_eq!(node.value(), Some(message.as_str()));
            let group = groups
                .iter()
                .find(|group| group.children().contains(id))
                .expect("announced callout group");
            assert_eq!(group.label(), None, "title should be announced only once");
            assert_eq!(group.description(), Some(body));
            private.extend([title, body]);
        }
        bounds(&mut visual, "feedback-tour-first-use/button");
        bounds(&mut visual, "feedback-tour-no-results/content");
        assert!(
            visual
                .debug_bounds("feedback-tour-no-results/button")
                .is_none()
        );
        let wide_height = bounds(&mut visual, "feedback-tour-info/body").size.height;
        tour.resize_and_draw(360., 2400.);
        assert!(bounds(&mut visual, "feedback-tour-info/body").size.height > wide_height);
        tour.resize_and_draw(1400., 1200.);

        assert!(
            !tour
                .shaped_lines()
                .iter()
                .any(|line| line == "Callout action ran")
        );
        click(&mut visual, "feedback-tour-info/action");
        assert!(
            tour.shaped_lines()
                .iter()
                .any(|line| line == "Callout action ran")
        );
        click(&mut visual, "feedback-tour-warning/dismiss");
        tour.redraw();
        assert!(
            visual
                .debug_bounds("feedback-tour-warning/surface")
                .is_none()
        );
        bounds(&mut visual, "feedback-tour-info/surface");
        private.push("Callout action ran");
        assert_log_privacy(trace, &private);
    });
}

fn assert_queue(tour: &mut BootedTour, visible: Option<&str>, waiting: usize) {
    let lines = tour.shaped_lines();
    let displayed: Vec<_> = lines
        .iter()
        .filter(|line| line.starts_with(BATCH) || line.as_str() == FOLLOW_UP)
        .map(String::as_str)
        .collect();
    assert_eq!(displayed, visible.into_iter().collect::<Vec<_>>());
    assert_eq!(
        tour.visual().debug_bounds("TOAST").is_some(),
        visible.is_some()
    );
    assert!(lines.contains(&format!("Waiting: {waiting}")), "{lines:?}");
}

fn focus_toast(tour: &BootedTour) -> FocusHandle {
    let mut visual = tour.visual();
    visual.update(|window, cx| {
        let action = window
            .available_actions(cx)
            .into_iter()
            .find(|action| action.name().rsplit("::").next() == Some("FocusToast"))
            .expect("Focus Toast is available to the command palette");
        assert!(window.bindings_for_action(action.as_ref()).is_empty());
        window.dispatch_action(action, cx);
    });
    visual.update(|window, cx| window.focused(cx).expect("focused toast button"))
}

#[test]
fn queue_exercises_timing_hover_follow_up_capacity_and_keyboard() {
    let _lock = lock_tests();
    capture_logs(|trace| {
        let mut tour = open("queue");
        let mut visual = tour.visual();
        visual.update(|window, cx| {
            window.activate_window();
            cx.set_reduce_motion(true);
        });
        visual.run_until_parked();
        tour.redraw();
        for label in ["Send three", "Send with follow-up", "Send 25"] {
            assert!(tour.shaped_lines().iter().any(|line| line == label));
        }
        assert_queue(&mut tour, None, 0);
        click(&mut visual, SEND_THREE);
        assert_queue(&mut tour, Some("Feedback toast 1"), 2);
        tick(&mut tour, 200);
        let toast = bounds(&mut visual, "TOAST").center();
        visual.simulate_mouse_move(toast, None, Default::default());
        tick(&mut tour, 11_000);
        assert_queue(&mut tour, Some("Feedback toast 1"), 2);
        visual.simulate_mouse_move(point(px(5.), px(100.)), None, Default::default());
        tick(&mut tour, 9_700);
        assert_queue(&mut tour, Some("Feedback toast 1"), 2);
        tick(&mut tour, 200);
        assert_queue(&mut tour, Some("Feedback toast 2"), 1);
        // The previous tick advanced 100 ms beyond toast 2's first frame.
        tick(&mut tour, 9_899);
        assert_queue(&mut tour, Some("Feedback toast 2"), 1);
        tick(&mut tour, 1);
        assert_queue(&mut tour, Some("Feedback toast 3"), 0);
        tick(&mut tour, 10_100);
        assert_queue(&mut tour, None, 0);

        // Capture a card control before toast controls join the tab order.
        visual.simulate_keystrokes("tab");
        tour.redraw();
        let previous = visual.update(|window, cx| window.focused(cx).expect("card focus"));
        click(&mut visual, SEND_FOLLOW_UP);
        assert_queue(&mut tour, Some(WITH_ACTION), 0);
        assert!(tour.shaped_lines().iter().any(|line| line == TOAST_ACTION));
        click(&mut visual, SEND_THREE);
        assert_queue(&mut tour, Some(WITH_ACTION), 3);
        visual.update(|window, cx| previous.focus(window, cx));
        tour.redraw();
        let action_focus = focus_toast(&tour);
        assert_ne!(action_focus, previous);
        tour.redraw();
        visual.simulate_keystrokes("tab");
        let close_focus = visual.update(|window, cx| window.focused(cx).unwrap());
        assert_ne!(close_focus, action_focus);
        assert_ne!(close_focus, previous);
        visual.simulate_keystrokes("shift-tab");
        assert!(visual.update(|window, _| action_focus.is_focused(window)));
        visual.simulate_keystrokes("enter");
        for (number, waiting) in [(1, 3), (2, 2), (3, 1)] {
            assert_queue(&mut tour, Some(&format!("{BATCH}{number}")), waiting);
            focus_toast(&tour);
            tour.redraw();
            visual.simulate_keystrokes("escape");
            assert!(visual.update(|window, _| previous.is_focused(window)));
        }
        assert_queue(&mut tour, Some(FOLLOW_UP), 0);
        focus_toast(&tour);
        tour.redraw();
        visual.simulate_keystrokes("escape");
        assert_queue(&mut tour, None, 0);

        click(&mut visual, SEND_25);
        assert_queue(&mut tour, Some("Feedback toast 1"), 20);
        click(&mut visual, "TOAST-DISMISS");
        for number in 6..=25 {
            assert_queue(&mut tour, Some(&format!("{BATCH}{number}")), 25 - number);
            click(&mut visual, "TOAST-DISMISS");
        }
        assert_queue(&mut tour, None, 0);
        let enqueues: Vec<_> = trace
            .groups()
            .into_iter()
            .filter(|group| group.name == "toast-enqueue")
            .collect();
        assert_eq!(enqueues.len(), 30, "2 + 4 + 24 enqueues");
        for enqueue in enqueues {
            assert!(matches!(
                enqueue.fields["kind"].as_str(),
                "info" | "warning" | "error"
            ));
            assert!((1..=20).contains(&enqueue.fields["waiting"].parse::<usize>().unwrap()));
        }
        assert_eq!(
            trace
                .lines()
                .iter()
                .filter(|line| {
                    line.level == tracing::Level::INFO
                        && line.message == "dropped oldest waiting toast"
                })
                .count(),
            4
        );
        assert_log_privacy(trace, &[BATCH, FOLLOW_UP, TOAST_ACTION]);
    });
}

fn assert_log_privacy(trace: &Trace, private: &[&str]) {
    let check = |entry: &str| {
        for &text in private {
            assert!(
                !entry.contains(text),
                "feedback message or action leaked into the log: {text:?}"
            );
        }
    };
    for group in trace.groups() {
        check(&group.name);
        group.fields.values().for_each(|value| check(value));
    }
    for line in trace.lines() {
        check(&line.message);
        line.fields.values().for_each(|value| check(value));
    }
    for record in trace.records() {
        check(&record.message);
    }
    trace.assert_no_errors();
}
