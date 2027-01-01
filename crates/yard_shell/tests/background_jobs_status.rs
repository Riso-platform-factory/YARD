#[allow(dead_code)]
#[path = "../../yard_ui/tests/support/a11y.rs"]
mod a11y;
use futures::channel::oneshot;
use gpui::{
    AppContext, Bounds, FocusHandle, IntoElement, Pixels, Role, Styled, TestAppContext,
    VisualTestContext, px, size,
};
use std::time::Duration;
use yard_shell::{
    Bar, Click, Extension, Item, Job, JobContext, JobResult, JobSpec, JobState, Progress, Side,
    background_jobs_debug_a11y_snapshot, background_jobs_debug_visible_text,
};
use yard_ui::feedback::Spinner;

yard_test::install_before_main!();

const ITEM: &str = "yard-item-background-jobs";
const LABEL: &str = "background-jobs-status-label";
const POPUP: &str = "yard-popup-background-jobs";
const HEADING: &str = "background-jobs-heading";
const CLEAR: &str = "background-jobs-clear-finished";
const EMPTY: &str = "background-jobs-empty/content";
const SCROLL: &str = "background-jobs-scroll";
const NAME: &str = "Background jobs";

fn setup(cx: &mut TestAppContext) -> Extension {
    let ext = setup_uninstalled(cx);
    cx.update(yard_shell::install_background_jobs_status);
    ext
}

fn setup_uninstalled(cx: &mut TestAppContext) -> Extension {
    cx.update(|app| {
        yard_settings::init(app);
        yard_i18n::init(app);
        yard_i18n::set_system_locale_for_tests(app, Some("en"));
        yard_ui::init(app);
        app.set_reduce_motion(true);
        yard_shell::bind_default_keys(app);
        Extension::new(app, "jobs-test").unwrap()
    })
}

fn open_window(cx: &mut TestAppContext) -> VisualTestContext {
    let window = {
        let __yard_open =
            cx.update(|app| app.open_window(Default::default(), yard_shell::new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        cx.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        cx.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    cx.simulate_window_resize(window.into(), size(px(800.), px(600.)));
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, _| window.activate_window());
    cx.run_until_parked();
    draw(&mut visual);
    visual
}

fn draw(visual: &mut VisualTestContext) {
    visual.update(|window, app| {
        window.refresh();
        window.draw(app).clear(app);
    });
}

// Let the shell draw any invalidated views without forcing a render.
fn frame(cx: &TestAppContext, visual: &mut VisualTestContext, millis: u64) {
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(millis));
    cx.run_until_parked();
    visual.update(|window, app| {
        window.simulate_next_frame(app);
        window.draw(app).clear(app);
    });
}

fn bounds(visual: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"))
}

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let point = bounds(visual, selector).center();
    visual.simulate_click(point, Default::default());
    draw(visual);
}

fn text(visual: &mut VisualTestContext, selector: &str) -> String {
    visual.update(|window, app| {
        background_jobs_debug_visible_text(selector, window, app)
            .unwrap_or_else(|| panic!("missing text for {selector}"))
            .to_string()
    })
}

fn dispatch_command(visual: &mut VisualTestContext) {
    visual.update(|window, app| {
        let command = window
            .available_actions(app)
            .into_iter()
            .find(|action| action.name().rsplit("::").next() == Some("ShowBackgroundJobs"))
            .expect("Show Background Jobs is available to the command palette");
        assert!(window.bindings_for_action(command.as_ref()).is_empty());
        window.dispatch_action(command, app);
    });
    draw(visual);
    bounds(visual, HEADING);
    visual.update(|window, app| {
        let tree = background_jobs_debug_a11y_snapshot(window, app);
        assert!(
            tree.nodes
                .iter()
                .any(|(_, node)| { node.role() == Role::Heading && node.label() == Some(NAME) })
        );
    });
}

fn focus_on(visual: &mut VisualTestContext, selector: &'static str) -> FocusHandle {
    bounds(visual, selector);
    visual.update(|window, app| {
        let tree = background_jobs_debug_a11y_snapshot(window, app);
        let (_, node) = tree
            .nodes
            .iter()
            .find(|(id, _)| *id == tree.focus)
            .expect("focus node");
        let visible = background_jobs_debug_visible_text(selector, window, app);
        let expected = if selector == ITEM {
            NAME
        } else {
            visible.as_deref().expect("name of focused control")
        };
        assert_eq!(node.label(), Some(expected));
        window.focused(app).expect("focused control")
    })
}

type Finish = oneshot::Sender<JobResult<()>>;

fn hold(cx: &TestAppContext, ext: &Extension, title: &str) -> (Job<()>, Finish) {
    hold_with_context(cx, ext, title).0
}

fn hold_with_context(
    cx: &TestAppContext,
    ext: &Extension,
    title: &str,
) -> ((Job<()>, Finish), oneshot::Receiver<JobContext>) {
    let (finish, done) = oneshot::channel();
    let (started, context) = oneshot::channel();
    let job = cx.update(|app| {
        ext.start_job(
            app,
            JobSpec::new("jobs-status-test", title.to_owned()),
            move |context| async move {
                let _ = started.send(context);
                done.await.expect("test retains completion sender")
            },
        )
        .unwrap()
    });
    cx.run_until_parked();
    ((job, finish), context)
}

fn state(cx: &TestAppContext, job: &Job<()>) -> JobState {
    cx.read(|app| {
        yard_shell::background_jobs_snapshot(app)
            .into_iter()
            .find(|row| row.id == job.id())
            .expect("job in registry")
            .state
    })
}

fn report(context: &JobContext, completed: f64) {
    context.progress(Progress::Determinate {
        completed,
        total: 40.,
    });
}

fn finish(sender: Finish, result: JobResult<()>) {
    sender.send(result).unwrap();
}

#[gpui::test]
fn status_counts_jobs_and_keeps_finished_label_until_cleared(cx: &mut TestAppContext) {
    let ext = setup(cx);
    cx.update(|app| {
        ext.register_item(
            app,
            Item::new("anchor-neighbor")
                .at(Bar::Status(Side::Right))
                .order(100)
                .text("Extension status ".repeat(5)),
        );
    });
    let mut visual = open_window(cx);
    assert!(visual.debug_bounds(ITEM).is_none());
    let (first, done_first) = hold(cx, &ext, "Index files");
    first.cancel();
    frame(cx, &mut visual, 0);
    assert_eq!(state(cx, &first), JobState::Cancelling);
    assert_eq!(text(&mut visual, LABEL), "Index files Cancelling");
    let (_, done_second) = hold(cx, &ext, "Export");
    frame(cx, &mut visual, 0);
    assert_eq!(text(&mut visual, LABEL), "2 jobs");
    visual.update(|window, app| {
        let spinner = Spinner::debug_paint("background-jobs-status-spinner", window, app)
            .expect("multiple jobs draw a spinner");
        assert_eq!(
            spinner.size,
            yard_ui::IconSize::XSmall
                .rems()
                .to_pixels(window.rem_size())
        );
        let tree = background_jobs_debug_a11y_snapshot(window, app);
        assert!(
            tree.nodes
                .iter()
                .any(|(_, n)| n.role() == Role::Button && n.label() == Some(NAME))
        );
    });
    let drawn = a11y::draw_tree(&mut visual);
    assert!(
        drawn
            .nodes
            .iter()
            .all(|(_, n)| n.role() != Role::ProgressIndicator)
    );
    finish(done_first, JobResult::Cancelled);
    finish(done_second, JobResult::Ok(()));
    frame(cx, &mut visual, 0);
    assert_eq!(text(&mut visual, LABEL), NAME);
    let old_anchor = bounds(&mut visual, ITEM).center();
    click(&mut visual, ITEM);
    click(&mut visual, CLEAR);
    assert!(visual.debug_bounds(ITEM).is_none());
    assert_empty_state(&mut visual);
    assert_eq!(text(&mut visual, HEADING), NAME);
    assert!(!bounds(&mut visual, POPUP).contains(&old_anchor));
    visual.simulate_click(old_anchor, Default::default());
    draw(&mut visual);
    assert!(
        visual.debug_bounds(POPUP).is_none(),
        "press on the hidden anchor dismisses the list"
    );
}

fn assert_empty_state(visual: &mut VisualTestContext) {
    bounds(visual, EMPTY);
    let popup = bounds(visual, POPUP);
    let scale = visual.update(|window, _| window.scale_factor());
    let tree = a11y::draw_tree(visual);
    assert!(
        tree.nodes.iter().any(|(_, node)| {
            node.role() == Role::Group
                && node.label() == Some("No background jobs")
                && node.bounds().is_some_and(|rect| {
                    let x0 = px((rect.x0 / f64::from(scale)) as f32);
                    let y0 = px((rect.y0 / f64::from(scale)) as f32);
                    let x1 = px((rect.x1 / f64::from(scale)) as f32);
                    let y1 = px((rect.y1 / f64::from(scale)) as f32);
                    x0 >= popup.left() - px(1.)
                        && x1 <= popup.right() + px(1.)
                        && y0 >= popup.top() - px(1.)
                        && y1 <= popup.bottom() + px(1.)
                })
        }),
        "expected empty state Group named \"No background jobs\" inside popup {popup:?}"
    );
}

struct FocusCard;

impl gpui::Render for FocusCard {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div().size_full()
    }
}

#[gpui::test]
fn hidden_item_command_opens_empty_state_and_escape_restores_focus(cx: &mut TestAppContext) {
    let ext = setup(cx);
    cx.update(|app| {
        ext.register(app, "jobs-test.card", &[], |_, _, _, cx| {
            cx.new(|_| FocusCard).into()
        });
        ext.place_root(app, "root", "yard.row");
        ext.place(app, "original", "jobs-test.card", "root", "children");
    });
    let mut visual = open_window(cx);
    let original = visual.update(|window, app| {
        let focus = yard_shell::node_focus_handle(app, "original").expect("card focus handle");
        focus.focus(window, app);
        focus
    });
    draw(&mut visual);
    assert!(visual.debug_bounds(ITEM).is_none());
    dispatch_command(&mut visual);
    assert_empty_state(&mut visual);
    visual.simulate_keystrokes("escape");
    draw(&mut visual);
    assert!(visual.debug_bounds(HEADING).is_none());
    assert_eq!(
        visual.update(|window, app| window.focused(app)),
        Some(original)
    );
}

#[gpui::test]
fn coalesced_progress_updates_the_open_popup_without_moving_keyboard_focus(
    cx: &mut TestAppContext,
) {
    let ext = setup(cx);
    let mut visual = open_window(cx);
    let ((job, done), mut context) = hold_with_context(cx, &ext, "Index files");
    let context = context.try_recv().unwrap().unwrap();
    report(&context, 10.);
    frame(cx, &mut visual, 100);
    assert_eq!(text(&mut visual, LABEL), "Index files 25%");
    assert!(bounds(&mut visual, ITEM).center().x > px(400.));
    // Cycle the six shell regions to reach the item even on platforms where
    // the title bar contributes an additional focus stop.
    for _ in 0..6 {
        visual.simulate_keystrokes("f6");
        draw(&mut visual);
        let focused = visual.update(|window, app| {
            let tree = background_jobs_debug_a11y_snapshot(window, app);
            tree.nodes
                .iter()
                .any(|(id, node)| *id == tree.focus && node.label() == Some(NAME))
        });
        if focused {
            break;
        }
    }
    let item_focus = focus_on(&mut visual, ITEM);
    visual.simulate_keystrokes("enter");
    draw(&mut visual);
    bounds(&mut visual, POPUP);
    visual.simulate_keystrokes("tab");
    draw(&mut visual);
    let cancel = selector("cancel", &job);
    let cancel_focus = focus_on(&mut visual, cancel);
    assert_eq!(text(&mut visual, cancel), "Cancel Index files");
    assert_progress(&mut visual, 10.);
    let original_ids = job_node_ids(&mut visual);
    report(&context, 20.);
    frame(cx, &mut visual, 50);
    report(&context, 30.);
    frame(cx, &mut visual, 49);
    assert_eq!(text(&mut visual, LABEL), "Index files 25%");
    assert_progress(&mut visual, 10.);
    frame(cx, &mut visual, 1);
    assert_eq!(text(&mut visual, LABEL), "Index files 75%");
    assert_progress(&mut visual, 30.);
    assert_eq!(job_node_ids(&mut visual), original_ids);
    bounds(&mut visual, POPUP);
    assert_eq!(focus_on(&mut visual, cancel), cancel_focus);
    visual.simulate_keystrokes("escape");
    draw(&mut visual);
    assert!(visual.debug_bounds(POPUP).is_none());
    assert_eq!(focus_on(&mut visual, ITEM), item_focus);
    visual.simulate_keystrokes("space");
    draw(&mut visual);
    bounds(&mut visual, POPUP);
    finish(done, JobResult::Ok(()));
    frame(cx, &mut visual, 0);
}

fn selector(part: &str, job: &Job<()>) -> &'static str {
    // GPUI's VisualTestContext requires a static selector.
    format!("background-jobs-{part}-{}", job.id()).leak()
}

fn assert_progress(visual: &mut VisualTestContext, value: f64) {
    let tree = a11y::draw_tree(visual);
    let mut indicators = tree
        .nodes
        .iter()
        .filter(|(_, n)| n.role() == Role::ProgressIndicator);
    let (_, node) = indicators.next().expect("known progress has a ProgressBar");
    assert!(indicators.next().is_none());
    assert_eq!(node.label(), Some("Index files"));
    assert_eq!(node.numeric_value(), Some(value));
    assert_eq!(node.min_numeric_value(), Some(0.));
    assert_eq!(node.max_numeric_value(), Some(40.));
}

#[gpui::test]
fn rows_group_active_before_recent_results_and_cancel_moves_focus(cx: &mut TestAppContext) {
    let ext = setup(cx);
    let mut visual = open_window(cx);
    for index in 0..12 {
        let (_, done) = hold(cx, &ext, &format!("Finished {index}"));
        finish(done, JobResult::Ok(()));
        cx.run_until_parked();
    }
    let (first, done_first) = hold(cx, &ext, "First");
    let (second, done_second) = hold(cx, &ext, "Second");
    let (waiting, _done_waiting) = hold(cx, &ext, "Queued");
    assert_eq!(state(cx, &waiting), JobState::Queued);
    frame(cx, &mut visual, 0);
    click(&mut visual, ITEM);
    let scroll = bounds(&mut visual, SCROLL);
    assert!(bounds(&mut visual, POPUP).size.height < px(600.));
    let drawn = a11y::draw_tree(&mut visual);
    assert!(
        drawn
            .nodes
            .iter()
            .all(|(_, n)| n.role() != Role::ProgressIndicator)
    );
    visual.update(|window, app| {
        let tree = background_jobs_debug_a11y_snapshot(window, app);
        let rows: Vec<_> = tree
            .nodes
            .iter()
            .filter_map(|(_, n)| {
                n.label()
                    .filter(|_| n.role() == Role::Group)
                    .filter(|label| {
                        label.starts_with("Finished ")
                            || ["First", "Second", "Queued"].contains(label)
                    })
                    .map(|name| (name, n.description().expect("row state")))
            })
            .collect();
        assert_eq!(
            &rows[..3],
            &[
                ("First", "Running"),
                ("Second", "Running"),
                ("Queued", "Waiting")
            ]
        );
        let expected: Vec<_> = (2..12)
            .rev()
            .map(|index| format!("Finished {index}"))
            .collect();
        assert_eq!(
            rows[3..].iter().map(|(name, _)| *name).collect::<Vec<_>>(),
            expected
        );
        assert!(rows[3..].iter().all(|(_, state)| *state == "Succeeded"));
        for job in [&first, &second, &waiting] {
            assert!(Spinner::debug_paint(selector("spinner", job), window, app).is_some());
            let row_state =
                background_jobs_debug_visible_text(selector("state", job), window, app).unwrap();
            assert_eq!(
                row_state.as_ref(),
                if job.id() == waiting.id() {
                    "Waiting"
                } else {
                    "Running"
                }
            );
        }
        for name in [
            "Cancel First",
            "Cancel Second",
            "Cancel Queued",
            "Clear finished",
        ] {
            assert!(
                tree.nodes
                    .iter()
                    .any(|(_, n)| n.role() == Role::Button && n.label() == Some(name))
            );
        }
    });
    let first_row = selector("row", &first);
    let start = bounds(&mut visual, first_row).top();
    visual.simulate_event(gpui::ScrollEvent {
        position: scroll.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-300.))),
        ..Default::default()
    });
    draw(&mut visual);
    assert!(bounds(&mut visual, first_row).top() < start);
    visual.simulate_event(gpui::ScrollEvent {
        position: scroll.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(300.))),
        ..Default::default()
    });
    draw(&mut visual);
    visual.simulate_keystrokes("tab");
    draw(&mut visual);
    focus_on(&mut visual, selector("cancel", &first));
    visual.simulate_keystrokes("tab");
    draw(&mut visual);
    focus_on(&mut visual, selector("cancel", &second));
    visual.simulate_keystrokes("shift-tab");
    click(&mut visual, selector("cancel", &first));
    assert_eq!(state(cx, &first), JobState::Cancelling);
    assert!(visual.debug_bounds(selector("cancel", &first)).is_none());
    focus_on(&mut visual, selector("cancel", &second));
    visual.simulate_keystrokes("enter");
    frame(cx, &mut visual, 0);
    assert_eq!(state(cx, &second), JobState::Cancelling);
    focus_on(&mut visual, selector("cancel", &waiting));
    visual.simulate_keystrokes("enter");
    frame(cx, &mut visual, 0);
    assert_eq!(state(cx, &waiting), JobState::Cancelled);
    focus_on(&mut visual, HEADING);
    click(&mut visual, CLEAR);
    assert!(
        cx.read(yard_shell::background_jobs_snapshot)
            .iter()
            .all(|row| row.state == JobState::Cancelling)
    );
    finish(done_first, JobResult::Cancelled);
    finish(done_second, JobResult::Cancelled);
    frame(cx, &mut visual, 0);
}

#[gpui::test]
fn narrow_status_ellipsizes_but_popup_retains_title_and_theme_tokens(cx: &mut TestAppContext) {
    let width = px(380.);
    let title = "Index all documents and nested folders in the local archive ".repeat(8);
    let mut fill_colors = Vec::new();
    for mode in ["light", "dark"] {
        let mut app = cx.new_app();
        let settings = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(
            settings.path(),
            format!(r#"{{"theme":{{"mode":"{mode}","ui_font_size":24}}}}"#),
        )
        .unwrap();
        let ext = setup(&mut app);
        app.update(|cx| {
            yard_settings::load(cx, settings.path().to_path_buf());
            yard_ui::apply_theme_setting(cx);
            assert_eq!(yard_ui::ui_font_size(cx), px(24.));
        });
        app.update(|cx| {
            ext.register_item(
                cx,
                Item::new("status-neighbor")
                    .at(Bar::Status(Side::Left))
                    .text("Extension status"),
            );
        });
        let mut visual = open_window(&mut app);
        visual.simulate_resize(size(width, px(450.)));
        let ((job, done), mut context) = hold_with_context(&app, &ext, &title);
        report(&context.try_recv().unwrap().unwrap(), 10.);
        frame(&app, &mut visual, 100);
        let shown = text(&mut visual, LABEL);
        let truncated = shown
            .strip_suffix(" 25%")
            .expect("percentage stays visible");
        let prefix = truncated
            .strip_suffix('…')
            .or_else(|| truncated.strip_suffix("..."))
            .expect("long title ends in an ellipsis");
        assert!(!prefix.is_empty() && title.starts_with(prefix));
        let item = bounds(&mut visual, ITEM);
        let label = bounds(&mut visual, LABEL);
        let neighbor = bounds(&mut visual, "yard-item-status-neighbor");
        // A neighboring extension item may itself be clipped by its group.
        assert!(neighbor.left() < item.left());
        assert!(
            item.left() <= label.left() && label.right() <= item.right() + px(0.5),
            "{mode}: the full label {label:?} must fit within the item {item:?}"
        );
        assert!(item.left() >= px(0.) && item.right() <= width);
        assert!(label.right() <= width);
        dispatch_command(&mut visual);
        let popup = bounds(&mut visual, POPUP);
        assert!(popup.left() >= px(0.) && popup.right() <= width);
        assert!(popup.top() >= px(0.) && popup.bottom() <= px(450.));
        let bar = selector("progress", &job);
        let fill = bounds(&mut visual, format!("{bar}/fill").leak());
        fill_colors.push(visual.update(|window, app| {
            let accent = yard_ui::color("text_accent", app).expect("text accent token");
            let elevated =
                yard_ui::color("elevated_surface_background", app).expect("popup surface token");
            let scale = window.scale_factor();
            assert!(
                window.painted_quads().iter().any(|quad| {
                    quad.background == elevated.into()
                        && quad.bounds.map(|edge| px(edge.as_f32() / scale)) == popup
                }),
                "{mode} popup paints the elevated surface token"
            );
            assert!(
                window.painted_quads().iter().any(|quad| {
                    quad.bounds
                        .map(|edge| px(edge.as_f32() / window.scale_factor()))
                        .contains(&fill.center())
                        && quad.background == accent.into()
                }),
                "{mode} ProgressBar paints the theme accent"
            );
            let tree = background_jobs_debug_a11y_snapshot(window, app);
            assert!(
                tree.nodes
                    .iter()
                    .any(|(_, n)| n.role() == Role::Group && n.label() == Some(&title))
            );
            accent
        }));
        finish(done, JobResult::Ok(()));
        frame(&app, &mut visual, 0);
    }
    assert_ne!(fill_colors[0], fill_colors[1]);
}

fn announcements(visual: &mut VisualTestContext) -> Vec<String> {
    visual.update(|window, app| {
        background_jobs_debug_a11y_snapshot(window, app)
            .nodes
            .into_iter()
            .filter_map(|(_, node)| {
                let live = node.live()?;
                if live == gpui::accesskit::Live::Off {
                    return None;
                }
                assert_eq!(live, gpui::accesskit::Live::Polite);
                assert_eq!(node.role(), Role::Status);
                Some(node.label().expect("announcement text").to_owned())
            })
            .collect()
    })
}

fn next_announcement(cx: &TestAppContext, visual: &mut VisualTestContext) -> Vec<String> {
    // A GPUI app update can draw a dirty window on its own. Inspect each
    // scheduler step so a later redraw cannot replace the publication.
    while cx.executor().tick() {
        let published = announcements(visual);
        if !published.is_empty() {
            return published;
        }
    }
    panic!("the active list did not publish an announcement");
}

#[gpui::test]
fn active_open_list_announces_requests_and_ends_once_and_suppresses_failure_toast(
    cx: &mut TestAppContext,
) {
    let ext = setup(cx);
    let mut inactive = open_window(cx);
    let mut active = open_window(cx);
    let ((job, done), mut context) = hold_with_context(cx, &ext, "Index files");
    let context = context.try_recv().unwrap().unwrap();
    dispatch_command(&mut inactive);
    dispatch_command(&mut active);
    active.update(|window, _| window.activate_window());
    cx.run_until_parked();
    assert!(active.update(|window, _| window.is_window_active()));
    assert!(!inactive.update(|window, _| window.is_window_active()));
    report(&context, 20.);
    frame(cx, &mut active, 100);
    frame(cx, &mut inactive, 0);
    assert!(announcements(&mut active).is_empty());
    assert!(announcements(&mut inactive).is_empty());

    job.cancel();
    let requested = next_announcement(cx, &mut active);
    assert_eq!(requested.len(), 1);
    assert_eq!(
        announcements(&mut active),
        requested,
        "reading preserves the announcement"
    );
    assert!(requested[0].contains("Index files") && requested[0].to_lowercase().contains("cancel"));
    assert!(announcements(&mut inactive).is_empty());
    job.cancel();
    frame(cx, &mut active, 100);
    draw(&mut active);
    assert!(announcements(&mut active).is_empty());

    finish(
        done,
        JobResult::Failed(std::io::Error::other("private I/O failure").into()),
    );
    let ended = next_announcement(cx, &mut active);
    assert_eq!(ended.len(), 1);
    assert_eq!(
        announcements(&mut active),
        ended,
        "reading preserves the announcement"
    );
    assert!(ended[0].contains("Index files") && ended[0].to_lowercase().contains("fail"));
    assert!(announcements(&mut inactive).is_empty());
    assert!(!has_toast(&mut active) && !has_toast(&mut inactive));
    frame(cx, &mut active, 500);
    assert!(announcements(&mut active).is_empty());
    assert!(!has_toast(&mut active) && !has_toast(&mut inactive));

    active.simulate_keystrokes("escape");
    draw(&mut active);
    let (closed, done_closed) = hold(cx, &ext, "Closed list");
    closed.cancel();
    frame(cx, &mut active, 0);
    assert!(announcements(&mut active).is_empty());
    finish(done_closed, JobResult::Cancelled);
    frame(cx, &mut active, 100);
    frame(cx, &mut inactive, 0);
    assert!(announcements(&mut active).is_empty());
    assert!(announcements(&mut inactive).is_empty());
}

fn has_toast(visual: &mut VisualTestContext) -> bool {
    visual.update(|window, app| yard_shell::has_toast(window, app))
}

#[gpui::test]
fn a_failure_burst_routes_one_actionable_toast_to_the_active_window(cx: &mut TestAppContext) {
    let ext = setup(cx);
    let mut inactive = open_window(cx);
    let mut active = open_window(cx);
    let (_, first) = hold(cx, &ext, "First failure");
    let (_, second) = hold(cx, &ext, "Second failure");
    for sender in [first, second] {
        finish(
            sender,
            JobResult::Failed(std::io::Error::other("private I/O failure").into()),
        );
    }
    frame(cx, &mut active, 200);
    frame(cx, &mut active, 200);
    assert!(!has_toast(&mut inactive));
    assert!(has_toast(&mut active));
    assert_eq!(text(&mut active, "TOAST-ACTION"), "Show Jobs");
    click(&mut active, "TOAST-ACTION");
    bounds(&mut active, HEADING);
    assert!(
        !has_toast(&mut active),
        "a second toast was queued for the same burst"
    );
    assert!(inactive.debug_bounds(HEADING).is_none());
}

fn job_node_ids(visual: &mut VisualTestContext) -> Vec<(String, gpui::accesskit::NodeId)> {
    visual.update(|window, app| {
        let mut ids: Vec<_> = background_jobs_debug_a11y_snapshot(window, app)
            .nodes
            .into_iter()
            .filter_map(|(id, node)| {
                let label = node.label()?;
                [NAME, "Index files", "Cancel Index files"]
                    .contains(&label)
                    .then(|| (format!("{:?} {label}", node.role()), id))
            })
            .collect();
        ids.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        assert!(ids.len() >= 4, "item, heading, row, and cancel control");
        ids
    })
}

#[gpui::test]
fn jobs_status_requires_explicit_installation(cx: &mut TestAppContext) {
    let ext = setup_uninstalled(cx);
    let mut visual = open_window(cx);
    let (_, done) = hold(cx, &ext, "Existing job");
    frame(cx, &mut visual, 100);
    assert!(visual.debug_bounds(ITEM).is_none());
    assert!(visual.debug_bounds(HEADING).is_none());
    assert!(visual.update(|window, app| {
        window
            .available_actions(app)
            .iter()
            .all(|action| action.name().rsplit("::").next() != Some("ShowBackgroundJobs"))
    }));

    cx.update(yard_shell::install_background_jobs_status);
    frame(cx, &mut visual, 0);
    bounds(&mut visual, ITEM);
    dispatch_command(&mut visual);
    finish(done, JobResult::Ok(()));
    frame(cx, &mut visual, 0);
}

#[gpui::test]
fn unpublished_failure_announcements_still_get_a_toast(cx: &mut TestAppContext) {
    for deactivate in [false, true] {
        let mut app = cx.new_app();
        let ext = setup(&mut app);
        let mut other = open_window(&mut app);
        let mut origin = open_window(&mut app);
        let (job, done) = hold(&app, &ext, "Unpublished failure");
        dispatch_command(&mut origin);
        finish(
            done,
            JobResult::Failed(std::io::Error::other("private error").into()),
        );
        // Stop after the runner records the failure. Parking would also run
        // the foreground observer and GPUI would draw the active list.
        while state(&app, &job) != JobState::Failed {
            assert!(app.executor().tick(), "the failed job must complete");
        }
        if deactivate {
            other.update(|window, _| window.activate_window());
            app.run_until_parked();
            assert!(!origin.update(|window, _| window.is_window_active()));
        } else {
            origin.update(|window, app| {
                let key = gpui::Keystroke::parse("escape").unwrap();
                window.dispatch_keystroke(key, app);
            });
            frame(&app, &mut origin, 0);
            assert!(origin.debug_bounds(HEADING).is_none());
        }
        let (recipient, excluded) = if deactivate {
            (&mut other, &mut origin)
        } else {
            (&mut origin, &mut other)
        };
        frame(&app, recipient, 500);
        frame(&app, recipient, 200);
        assert!(
            has_toast(recipient),
            "the failure was never announced (deactivate={deactivate})"
        );
        assert!(!has_toast(excluded));
        click(recipient, "TOAST-ACTION");
        assert!(!has_toast(recipient));
    }
}

#[gpui::test]
fn a_failure_waits_for_activation_if_the_toast_deadline_passes_without_an_active_window(
    cx: &mut TestAppContext,
) {
    let ext = setup(cx);
    let mut visual = open_window(cx);
    visual.deactivate_window();
    assert!(!visual.update(|window, _| window.is_window_active()));
    let (_, done) = hold(cx, &ext, "Failure while inactive");
    finish(
        done,
        JobResult::Failed(std::io::Error::other("private error").into()),
    );
    frame(cx, &mut visual, 500);
    assert!(!has_toast(&mut visual));
    visual.update(|window, _| window.activate_window());
    frame(cx, &mut visual, 200);
    frame(cx, &mut visual, 200);
    assert!(has_toast(&mut visual));
    click(&mut visual, "TOAST-ACTION");
    assert!(!has_toast(&mut visual));
}

#[gpui::test]
fn keyboard_show_jobs_from_toast_restores_body_focus_on_escape(cx: &mut TestAppContext) {
    let ext = setup(cx);
    cx.update(|app| {
        ext.register(app, "jobs-test.card", &[], |_, _, _, cx| {
            cx.new(|_| FocusCard).into()
        });
        ext.place_root(app, "root", "yard.row");
        ext.place(app, "original", "jobs-test.card", "root", "children");
    });
    let mut visual = open_window(cx);
    let original = visual.update(|window, app| {
        let focus = yard_shell::node_focus_handle(app, "original").unwrap();
        focus.focus(window, app);
        focus
    });
    let (_, done) = hold(cx, &ext, "Failure");
    finish(
        done,
        JobResult::Failed(std::io::Error::other("private error").into()),
    );
    frame(cx, &mut visual, 500);
    frame(cx, &mut visual, 200);
    visual.update(|window, app| window.dispatch_action(Box::new(yard_shell::FocusToast), app));
    draw(&mut visual);
    assert!(!visual.update(|window, _| original.is_focused(window)));
    visual.simulate_keystrokes("enter");
    draw(&mut visual);
    bounds(&mut visual, HEADING);
    assert!(!has_toast(&mut visual));
    visual.simulate_keystrokes("escape");
    draw(&mut visual);
    assert!(visual.debug_bounds(HEADING).is_none());
    assert!(visual.update(|window, _| original.is_focused(window)));
}

struct ExtensionPopup(FocusHandle);

impl gpui::EventEmitter<gpui::DismissEvent> for ExtensionPopup {}
impl gpui::Focusable for ExtensionPopup {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.0.clone()
    }
}
impl gpui::Render for ExtensionPopup {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        use gpui::InteractiveElement;
        gpui::div()
            .id("extension-popup")
            .track_focus(&self.0)
            .w(px(180.))
            .h(px(80.))
    }
}

#[gpui::test]
fn jobs_progress_keeps_an_extension_status_popup_open_and_focused(cx: &mut TestAppContext) {
    let ext = setup(cx);
    cx.update(|app| {
        ext.register_item(
            app,
            Item::new("extension-status")
                .at(Bar::Status(Side::Left))
                .text("Extension status")
                .on_click(Click::popup(|_, cx| {
                    cx.new(|cx| ExtensionPopup(cx.focus_handle())).into()
                })),
        );
    });
    let mut visual = open_window(cx);
    let ((_, done), mut context) = hold_with_context(cx, &ext, "Index files");
    let context = context.try_recv().unwrap().unwrap();
    frame(cx, &mut visual, 0);
    click(&mut visual, "yard-item-extension-status");
    bounds(&mut visual, "yard-popup-extension-status");
    let original = visual.update(|window, app| window.focused(app).unwrap());
    report(&context, 20.);
    frame(cx, &mut visual, 100);
    assert_eq!(text(&mut visual, LABEL), "Index files 50%");
    bounds(&mut visual, "yard-popup-extension-status");
    assert!(visual.update(|window, _| original.is_focused(window)));
    visual.simulate_keystrokes("escape");
    draw(&mut visual);
    assert!(visual.debug_bounds("yard-popup-extension-status").is_none());
    finish(done, JobResult::Ok(()));
    frame(cx, &mut visual, 0);
}

#[gpui::test]
fn truncated_title_and_cancel_control_show_their_full_text_on_hover(cx: &mut TestAppContext) {
    let ext = setup(cx);
    let mut visual = open_window(cx);
    visual.simulate_resize(size(px(320.), px(450.)));
    let title = "A long job title that has to be truncated in the cancel control ".repeat(2);
    let (job, done) = hold(cx, &ext, &title);
    dispatch_command(&mut visual);
    let row = bounds(&mut visual, selector("row", &job));
    visual.simulate_mouse_move(
        gpui::point(row.center().x, row.top() + px(8.)),
        None,
        Default::default(),
    );
    frame(cx, &mut visual, 600);
    draw(&mut visual);
    assert_eq!(text(&mut visual, selector("title-tooltip", &job)), title);
    let cancel = selector("cancel", &job);
    let label = text(&mut visual, cancel);
    assert!(label.starts_with("Cancel ") && label.ends_with('…'));
    let point = bounds(&mut visual, cancel).center();
    visual.simulate_mouse_move(point, None, Default::default());
    frame(cx, &mut visual, 600);
    assert_eq!(
        text(&mut visual, selector("cancel-tooltip", &job)),
        format!("Cancel {title}")
    );
    finish(done, JobResult::Ok(()));
    frame(cx, &mut visual, 0);
}

#[gpui::test]
fn vietnamese_jobs_item_uses_the_localized_name(cx: &mut TestAppContext) {
    let ext = setup_uninstalled(cx);
    cx.update(|app| {
        yard_i18n::set_system_locale_for_tests(app, Some("vi"));
        yard_shell::install_background_jobs_status(app);
    });
    let mut visual = open_window(cx);
    let (_, done) = hold(cx, &ext, "Vietnamese item");
    finish(done, JobResult::Ok(()));
    frame(cx, &mut visual, 0);
    assert_eq!(text(&mut visual, LABEL), "Tác vụ nền");
    visual.update(|window, app| {
        let tree = background_jobs_debug_a11y_snapshot(window, app);
        assert!(tree.nodes.iter().any(|(_, node)| {
            node.role() == Role::Button && node.label() == Some("Tác vụ nền")
        }));
    });
}

#[gpui::test]
fn status_work_keeps_private_titles_and_errors_out_of_both_logs(cx: &mut TestAppContext) {
    const TITLE: &str = "PRIVATE_STATUS_TITLE_c1c63e32";
    const ERROR: &str = "PRIVATE_STATUS_ERROR_fd2395c7";
    let ext = setup(cx);
    let mut visual = open_window(cx);
    yard_test::capture_logs(|trace| {
        let (job, done) = hold(cx, &ext, TITLE);
        frame(cx, &mut visual, 0);
        click(&mut visual, ITEM);
        let cancel = selector("cancel", &job);
        visual.update(|window, app| {
            let name = format!("Cancel {TITLE}");
            assert!(
                background_jobs_debug_a11y_snapshot(window, app)
                    .nodes
                    .iter()
                    .any(|(_, node)| node.role() == Role::Button && node.label() == Some(&name))
            );
        });
        click(&mut visual, cancel);
        visual.simulate_keystrokes("escape");
        draw(&mut visual);
        finish(done, JobResult::Failed(std::io::Error::other(ERROR).into()));
        frame(cx, &mut visual, 500);
        frame(cx, &mut visual, 200);
        click(&mut visual, "TOAST-ACTION");
        assert!(trace.group("item-popup").is_some());
        assert!(trace.group("toast-show").is_some());
        assert!(
            trace
                .records()
                .iter()
                .any(|record| record.message.contains("background job"))
        );
        let lifecycle = format!("{:?}\n{:?}", trace.groups(), trace.lines());
        let diagnostic = format!("{:?}", trace.records());
        for private in [TITLE, ERROR] {
            assert!(!lifecycle.contains(private));
            assert!(!diagnostic.contains(private));
        }
    });
}
