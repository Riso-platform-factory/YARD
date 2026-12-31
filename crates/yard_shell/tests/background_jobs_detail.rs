use futures::channel::oneshot;
use gpui::{
    Bounds, FocusHandle, Pixels, Role, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext,
    point, px, size,
};
use std::time::Duration;
use yard_shell::{
    Extension, Job, JobContext, JobResult, JobSnapshot, JobSpec, JobState, Progress,
    background_jobs_debug_a11y_snapshot, background_jobs_debug_visible_text,
    background_jobs_snapshot,
};

yard_test::install_before_main!();

const ITEM: &str = "yard-item-background-jobs";
const LABEL: &str = "background-jobs-status-label";
const POPUP: &str = "yard-popup-background-jobs";
const HEADING: &str = "background-jobs-heading";
const CLEAR: &str = "background-jobs-clear-finished";
const NAME: &str = "Background jobs";

fn setup(cx: &mut TestAppContext) -> Extension {
    cx.update(|app| {
        yard_settings::init(app);
        yard_i18n::init(app);
        yard_i18n::set_system_locale_for_tests(app, Some("en"));
        yard_ui::init(app);
        app.set_reduce_motion(true);
        yard_shell::bind_default_keys(app);
        yard_shell::install_background_jobs_status(app);
        Extension::new(app, "jobs-detail-test").unwrap()
    })
}

fn open_window(cx: &mut TestAppContext, width: f32, height: f32) -> VisualTestContext {
    let window = {
        let open = cx.update(|app| app.open_window(Default::default(), yard_shell::new_shell));
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let out = slot.clone();
        cx.update(|app| {
            app.spawn(async move |_| {
                *out.borrow_mut() = Some(open.await);
            })
            .detach();
        });
        cx.run_until_parked();
        slot.borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    cx.simulate_window_resize(window.into(), size(px(width), px(height)));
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

fn frame(cx: &TestAppContext, visual: &mut VisualTestContext, millis: u64) {
    cx.run_until_parked();
    if millis > 0 {
        cx.executor().advance_clock(Duration::from_millis(millis));
        cx.run_until_parked();
    }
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

fn selector(part: &str, job: &Job<()>) -> &'static str {
    // GPUI's VisualTestContext requires a static selector.
    format!("background-jobs-{part}-{}", job.id()).leak()
}

fn text(visual: &mut VisualTestContext, selector: &str) -> String {
    visual.update(|window, app| {
        background_jobs_debug_visible_text(selector, window, app)
            .unwrap_or_else(|| panic!("missing text for {selector}"))
            .to_string()
    })
}

fn maybe_text(visual: &mut VisualTestContext, selector: &str) -> Option<String> {
    visual.update(|window, app| {
        background_jobs_debug_visible_text(selector, window, app).map(|value| value.to_string())
    })
}

fn status_tooltip_text(visual: &mut VisualTestContext, job: &Job<()>) -> String {
    text(
        visual,
        &format!("background-jobs-status-tooltip-{}", job.id()),
    )
}

fn open_popup(visual: &mut VisualTestContext) {
    visual.update(|window, app| {
        let command = window
            .available_actions(app)
            .into_iter()
            .find(|action| action.name().rsplit("::").next() == Some("ShowBackgroundJobs"))
            .expect("Show Background Jobs command");
        window.dispatch_action(command, app);
    });
    draw(visual);
    bounds(visual, HEADING);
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
        let expected = if selector == ITEM {
            NAME.to_owned()
        } else if selector.starts_with("background-jobs-copy-") {
            "Copy message".to_owned()
        } else {
            background_jobs_debug_visible_text(selector, window, app)
                .expect("name of focused control")
                .to_string()
        };
        assert_eq!(node.label(), Some(expected.as_str()));
        window.focused(app).expect("focused control")
    })
}

fn snapshot(cx: &TestAppContext, id: u64) -> JobSnapshot {
    cx.read(|app| {
        background_jobs_snapshot(app)
            .into_iter()
            .find(|row| row.id == id)
            .expect("job in registry")
    })
}

fn row_description(visual: &mut VisualTestContext, title: &str) -> String {
    visual.update(|window, app| {
        let tree = background_jobs_debug_a11y_snapshot(window, app);
        tree.nodes
            .iter()
            .find_map(|(_, node)| {
                (node.role() == Role::Group && node.label() == Some(title))
                    .then(|| node.description().expect("row description").to_owned())
            })
            .unwrap_or_else(|| panic!("missing row group for {title:?}"))
    })
}

fn assert_state_then_detail(description: &str, state: &str, detail: &str, forbidden: &[&str]) {
    assert!(
        description.starts_with(state),
        "expected {description:?} to start with {state:?}"
    );
    assert!(
        description.ends_with(detail),
        "expected {description:?} to end with {detail:?}"
    );
    assert!(
        description.len() > state.len() + detail.len(),
        "expected separator between {state:?} and {detail:?} in {description:?}"
    );
    for text in forbidden {
        assert!(
            !description.contains(text),
            "description {description:?} unexpectedly contained {text:?}"
        );
    }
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
    while cx.executor().tick() {
        let published = announcements(visual);
        if !published.is_empty() {
            return published;
        }
    }
    panic!("the active list did not publish an announcement");
}

fn clipboard_text(cx: &TestAppContext) -> Option<String> {
    cx.read(|app| app.read_from_clipboard().and_then(|item| item.text()))
}

fn set_clipboard(cx: &TestAppContext, text: &str) {
    cx.update(|app| app.write_to_clipboard(gpui::ClipboardItem::new_string(text.to_owned())));
}

fn has_toast(visual: &mut VisualTestContext) -> bool {
    visual.update(|window, app| yard_shell::has_toast(window, app))
}

type Finish = oneshot::Sender<JobResult<()>>;

fn hold_with_context(
    cx: &TestAppContext,
    ext: &Extension,
    title: &str,
) -> (Job<()>, Finish, Option<JobContext>) {
    let (finish, done) = oneshot::channel();
    let (started, mut receiver) = oneshot::channel();
    let job = cx.update(|app| {
        ext.start_job(
            app,
            JobSpec::new("detail-test", title.to_owned()),
            move |context| async move {
                let _ = started.send(context);
                done.await.expect("test retains completion sender")
            },
        )
        .unwrap()
    });
    cx.run_until_parked();
    let context = receiver.try_recv().unwrap();
    (job, finish, context)
}

fn finish(sender: Finish, result: JobResult<()>) {
    sender.send(result).unwrap();
}

#[gpui::test]
fn status_shows_replaces_clears_and_throttles_without_losing_the_last_value(
    cx: &mut TestAppContext,
) {
    let ext = setup(cx);
    let mut visual = open_window(cx, 800., 600.);
    let (job, done, context) = hold_with_context(cx, &ext, "Upload archive");
    let context = context.expect("running job context");
    let status_sel = selector("status-text", &job);
    let state_sel = selector("state", &job);
    open_popup(&mut visual);

    assert_eq!(snapshot(cx, job.id()).status, None);
    assert!(visual.debug_bounds(status_sel).is_none());

    context.status("Uploading 3 of 12");
    frame(cx, &mut visual, 100);
    assert_eq!(
        snapshot(cx, job.id()).status.as_deref(),
        Some("Uploading 3 of 12")
    );
    assert_eq!(text(&mut visual, status_sel), "Uploading 3 of 12");
    let state_bounds = bounds(&mut visual, state_sel);
    let status_bounds = bounds(&mut visual, status_sel);
    assert!(
        status_bounds.left() >= state_bounds.right() - px(1.)
            || status_bounds.top() >= state_bounds.bottom() - px(1.),
        "status {status_bounds:?} must appear after state {state_bounds:?}"
    );
    assert_state_then_detail(
        &row_description(&mut visual, "Upload archive"),
        "Running",
        "Uploading 3 of 12",
        &[],
    );

    context.status("Uploading 4 of 12");
    frame(cx, &mut visual, 100);
    assert_eq!(
        snapshot(cx, job.id()).status.as_deref(),
        Some("Uploading 4 of 12")
    );
    assert_eq!(text(&mut visual, status_sel), "Uploading 4 of 12");

    context.status("Burst 1");
    frame(cx, &mut visual, 50);
    assert_eq!(
        snapshot(cx, job.id()).status.as_deref(),
        Some("Uploading 4 of 12")
    );
    assert_eq!(text(&mut visual, status_sel), "Uploading 4 of 12");

    context.status("Burst 2");
    frame(cx, &mut visual, 49);
    assert_eq!(
        snapshot(cx, job.id()).status.as_deref(),
        Some("Uploading 4 of 12")
    );
    assert_eq!(text(&mut visual, status_sel), "Uploading 4 of 12");

    frame(cx, &mut visual, 1);
    assert_eq!(snapshot(cx, job.id()).status.as_deref(), Some("Burst 2"));
    assert_eq!(text(&mut visual, status_sel), "Burst 2");

    context.status("Pause 1");
    context.status("Pause 2");
    context.status("Pause 3");
    frame(cx, &mut visual, 100);
    assert_eq!(snapshot(cx, job.id()).status.as_deref(), Some("Pause 3"));
    assert_eq!(text(&mut visual, status_sel), "Pause 3");
    frame(cx, &mut visual, 500);
    assert_eq!(snapshot(cx, job.id()).status.as_deref(), Some("Pause 3"));
    assert_eq!(text(&mut visual, status_sel), "Pause 3");

    context.status("");
    frame(cx, &mut visual, 100);
    assert_eq!(snapshot(cx, job.id()).status, None);
    assert!(visual.debug_bounds(status_sel).is_none());
    assert_eq!(maybe_text(&mut visual, status_sel), None);
    assert_eq!(row_description(&mut visual, "Upload archive"), "Running");

    finish(done, JobResult::Ok(()));
    frame(cx, &mut visual, 0);
}

#[gpui::test]
fn queued_job_shows_no_status_and_status_goes_on_every_end_state(cx: &mut TestAppContext) {
    let ext = setup(cx);
    let mut visual = open_window(cx, 800., 600.);

    let (r1, done_r1, _) = hold_with_context(cx, &ext, "Blocker 1");
    let (r2, done_r2, _) = hold_with_context(cx, &ext, "Blocker 2");
    let (queued, _done_queued, queued_ctx) = hold_with_context(cx, &ext, "Waiting job");
    assert!(queued_ctx.is_none());
    assert_eq!(snapshot(cx, queued.id()).state, JobState::Queued);
    open_popup(&mut visual);
    assert_eq!(snapshot(cx, queued.id()).status, None);
    assert!(
        visual
            .debug_bounds(selector("status-text", &queued))
            .is_none()
    );
    assert_eq!(row_description(&mut visual, "Waiting job"), "Waiting");
    queued.cancel();
    frame(cx, &mut visual, 100);
    assert_eq!(snapshot(cx, queued.id()).state, JobState::Cancelled);
    assert_eq!(snapshot(cx, queued.id()).status, None);
    assert!(
        visual
            .debug_bounds(selector("status-text", &queued))
            .is_none()
    );
    finish(done_r1, JobResult::Ok(()));
    finish(done_r2, JobResult::Ok(()));
    frame(cx, &mut visual, 0);
    let _ = (r1, r2);

    // Succeeded, failed, and cancelled jobs clear both flushed and pending statuses.
    for (title, outcome) in [
        ("End ok", "ok"),
        ("End fail", "fail"),
        ("End cancel", "cancel"),
    ] {
        let (job, done, context) = hold_with_context(cx, &ext, title);
        let context = context.expect("running job context");
        let status_sel = selector("status-text", &job);
        context.status("Flushed status");
        frame(cx, &mut visual, 100);
        assert_eq!(text(&mut visual, status_sel), "Flushed status");
        context.status("Pending status");
        match outcome {
            "ok" => finish(done, JobResult::Ok(())),
            "fail" => finish(
                done,
                JobResult::Failed(std::io::Error::other("raw error").into()),
            ),
            "cancel" => {
                job.cancel();
                finish(done, JobResult::Cancelled);
            }
            _ => unreachable!(),
        }
        frame(cx, &mut visual, 0);
        assert_eq!(snapshot(cx, job.id()).status, None, "{title}");
        assert!(visual.debug_bounds(status_sel).is_none(), "{title}");
        assert_eq!(maybe_text(&mut visual, status_sel), None, "{title}");
        frame(cx, &mut visual, 100);
        assert_eq!(snapshot(cx, job.id()).status, None, "{title} after timer");
        assert!(
            visual.debug_bounds(status_sel).is_none(),
            "{title} after timer"
        );
    }

    let (release, gate) = oneshot::channel::<()>();
    let (started, mut started_rx) = oneshot::channel();
    let panicked = cx.update(|app| {
        ext.start_job(
            app,
            JobSpec::new("detail-panic", "End panic"),
            move |context| async move {
                context.status("Flushed panic status");
                let _ = started.send(());
                gate.await.unwrap();
                context.status("Pending panic status");
                panic!("PRIVATE_PANIC_PAYLOAD_a441");
            },
        )
        .unwrap()
    });
    cx.run_until_parked();
    assert_eq!(started_rx.try_recv().unwrap(), Some(()));
    let panic_status = selector("status-text", &panicked);
    frame(cx, &mut visual, 100);
    assert_eq!(text(&mut visual, panic_status), "Flushed panic status");
    release.send(()).unwrap();
    frame(cx, &mut visual, 0);
    assert_eq!(snapshot(cx, panicked.id()).state, JobState::Failed);
    assert_eq!(snapshot(cx, panicked.id()).status, None);
    assert!(visual.debug_bounds(panic_status).is_none());
    frame(cx, &mut visual, 100);
    assert_eq!(snapshot(cx, panicked.id()).status, None);
    assert!(visual.debug_bounds(panic_status).is_none());
}

#[gpui::test]
fn failure_message_shows_only_for_failed_and_panicked_jobs(cx: &mut TestAppContext) {
    let ext = setup(cx);
    let mut visual = open_window(cx, 800., 600.);
    open_popup(&mut visual);

    let (ok_job, done_ok, ok_ctx) = hold_with_context(cx, &ext, "Succeeding job");
    let ok_ctx = ok_ctx.expect("running");
    ok_ctx.failure_message("Hidden while running and after success");
    frame(cx, &mut visual, 100);
    assert!(visual.debug_bounds(selector("failure", &ok_job)).is_none());
    assert!(visual.debug_bounds(selector("copy", &ok_job)).is_none());
    assert_eq!(row_description(&mut visual, "Succeeding job"), "Running");
    finish(done_ok, JobResult::Ok(()));
    frame(cx, &mut visual, 0);
    assert_eq!(snapshot(cx, ok_job.id()).state, JobState::Succeeded);
    assert!(visual.debug_bounds(selector("failure", &ok_job)).is_none());
    assert!(visual.debug_bounds(selector("copy", &ok_job)).is_none());
    assert_eq!(row_description(&mut visual, "Succeeding job"), "Succeeded");

    let (cancel_job, done_cancel, cancel_ctx) = hold_with_context(cx, &ext, "Cancelled job");
    cancel_ctx
        .expect("running")
        .failure_message("Hidden after cancel");
    cancel_job.cancel();
    frame(cx, &mut visual, 100);
    assert!(
        visual
            .debug_bounds(selector("failure", &cancel_job))
            .is_none()
    );
    assert!(visual.debug_bounds(selector("copy", &cancel_job)).is_none());
    finish(done_cancel, JobResult::Cancelled);
    frame(cx, &mut visual, 0);
    assert_eq!(snapshot(cx, cancel_job.id()).state, JobState::Cancelled);
    assert!(
        visual
            .debug_bounds(selector("failure", &cancel_job))
            .is_none()
    );
    assert!(visual.debug_bounds(selector("copy", &cancel_job)).is_none());
    assert_eq!(row_description(&mut visual, "Cancelled job"), "Cancelled");

    // Set multiple failure messages just before returning Failed, with no 100 ms wait.
    let (go_fail, fail_gate) = oneshot::channel::<()>();
    let failed = cx.update(|app| {
        ext.start_job(
            app,
            JobSpec::new("detail-fail-now", "Immediate fail"),
            move |context| async move {
                fail_gate.await.unwrap();
                context.failure_message("First message");
                context.failure_message("Second message");
                context.failure_message("Final message");
                JobResult::<()>::Failed(std::io::Error::other("PRIVATE_RAW_ERR_123").into())
            },
        )
        .unwrap()
    });
    cx.run_until_parked();
    go_fail.send(()).unwrap();
    // Draw the very first frame where the failed row exists without advancing 100 ms.
    while snapshot(cx, failed.id()).state != JobState::Failed {
        assert!(cx.executor().tick(), "failed job must finish");
    }
    cx.run_until_parked();
    draw(&mut visual);
    let fail_sel = selector("failure", &failed);
    let copy_sel = selector("copy", &failed);
    assert_eq!(
        snapshot(cx, failed.id()).failure_message.as_deref(),
        Some("Final message")
    );
    let state_bounds = bounds(&mut visual, selector("state", &failed));
    let fail_bounds = bounds(&mut visual, fail_sel);
    assert!(
        fail_bounds.top() >= state_bounds.bottom() - px(1.),
        "failure message {fail_bounds:?} must appear under state {state_bounds:?}"
    );
    bounds(&mut visual, copy_sel);
    assert_eq!(text(&mut visual, fail_sel), "Final message");
    assert_state_then_detail(
        &row_description(&mut visual, "Immediate fail"),
        "Failed",
        "Final message",
        &["First message", "Second message", "PRIVATE_RAW_ERR_123"],
    );

    // Panic shows the message set before it, never the panic payload.
    let panicked = cx.update(|app| {
        ext.start_job(
            app,
            JobSpec::new("detail-panic-msg", "Panicked job"),
            |context| async move {
                context.failure_message("Saved before panic");
                panic!("PRIVATE_PANIC_PAYLOAD_b772");
            },
        )
        .unwrap()
    });
    frame(cx, &mut visual, 0);
    assert_eq!(snapshot(cx, panicked.id()).state, JobState::Failed);
    assert_eq!(
        snapshot(cx, panicked.id()).failure_message.as_deref(),
        Some("Saved before panic")
    );
    assert_eq!(
        text(&mut visual, selector("failure", &panicked)),
        "Saved before panic"
    );
    bounds(&mut visual, selector("copy", &panicked));
    assert_state_then_detail(
        &row_description(&mut visual, "Panicked job"),
        "Failed",
        "Saved before panic",
        &["PRIVATE_PANIC_PAYLOAD_b772"],
    );

    // A failed job without a failure message looks as today.
    let (plain_ok, done_plain_ok, _) = hold_with_context(cx, &ext, "Plain title");
    finish(done_plain_ok, JobResult::Ok(()));
    let (plain_fail, done_plain_fail, _) = hold_with_context(cx, &ext, "Plain title");
    finish(
        done_plain_fail,
        JobResult::Failed(std::io::Error::other("PRIVATE_RAW_ERR_456").into()),
    );
    frame(cx, &mut visual, 0);
    assert_eq!(snapshot(cx, plain_fail.id()).failure_message, None);
    assert!(
        visual
            .debug_bounds(selector("failure", &plain_fail))
            .is_none()
    );
    assert!(visual.debug_bounds(selector("copy", &plain_fail)).is_none());
    assert_eq!(text(&mut visual, selector("state", &plain_fail)), "Failed");
    let ok_height = bounds(&mut visual, selector("row", &plain_ok)).size.height;
    let fail_height = bounds(&mut visual, selector("row", &plain_fail))
        .size
        .height;
    assert_eq!(fail_height, ok_height);
}

#[gpui::test]
fn long_status_stays_on_one_line_with_full_tooltip_in_narrow_window(cx: &mut TestAppContext) {
    let ext = setup(cx);
    let mut visual = open_window(cx, 320., 450.);
    let long_status = "Uploading item from the deeply nested archive directory ".repeat(4);
    let (short_job, done_short, short_ctx) = hold_with_context(cx, &ext, "Short");
    let (long_job, done_long, long_ctx) = hold_with_context(cx, &ext, "Long");
    short_ctx.expect("running").status("Ready");
    long_ctx.expect("running").status(long_status.clone());
    open_popup(&mut visual);
    frame(cx, &mut visual, 100);

    let short_bounds = bounds(&mut visual, selector("status-text", &short_job));
    let long_sel = selector("status-text", &long_job);
    let long_bounds = bounds(&mut visual, long_sel);
    let row_bounds = bounds(&mut visual, selector("row", &long_job));
    assert!(
        (long_bounds.size.height - short_bounds.size.height).abs() <= px(1.),
        "long status height {:?} must stay one line like {:?}",
        long_bounds.size.height,
        short_bounds.size.height
    );
    assert!(long_bounds.right() <= row_bounds.right() + px(0.5));
    let shown = text(&mut visual, long_sel);
    let prefix = shown
        .strip_suffix('…')
        .or_else(|| shown.strip_suffix("..."))
        .expect("long status ends with an ellipsis");
    assert!(!prefix.is_empty() && long_status.starts_with(prefix));

    visual.simulate_mouse_move(long_bounds.center(), None, Default::default());
    frame(cx, &mut visual, 600);
    draw(&mut visual);
    assert_eq!(status_tooltip_text(&mut visual, &long_job), long_status);

    finish(done_short, JobResult::Ok(()));
    finish(done_long, JobResult::Ok(()));
    frame(cx, &mut visual, 0);
}

#[gpui::test]
fn long_failure_message_wraps_caps_at_four_lines_scrolls_and_keeps_copy_visible(
    cx: &mut TestAppContext,
) {
    let mut sentence = String::new();
    while sentence.len() < 488 {
        sentence.push_str("Network upload timed out while syncing records. ");
    }
    sentence.truncate(488);
    sentence.push_str(" END_MARKER!");
    assert_eq!(sentence.len(), 500);
    let unbroken = "w".repeat(500);

    for (label, message) in [("500-char sentence", sentence), ("unbroken word", unbroken)] {
        let mut app = cx.new_app();
        let ext = setup(&mut app);
        let mut visual = open_window(&mut app, 320., 450.);
        let (short_job, done_short, short_ctx) = hold_with_context(&app, &ext, "Short failure");
        short_ctx.expect("running").failure_message("One line.");
        finish(
            done_short,
            JobResult::Failed(std::io::Error::other("short").into()),
        );
        let (long_job, done_long, long_ctx) = hold_with_context(&app, &ext, "Long failure");
        long_ctx.expect("running").failure_message(message.clone());
        finish(
            done_long,
            JobResult::Failed(std::io::Error::other("long").into()),
        );
        frame(&app, &mut visual, 0);
        open_popup(&mut visual);

        let popup = bounds(&mut visual, POPUP);
        let row = bounds(&mut visual, selector("row", &long_job));
        let one_line = bounds(&mut visual, selector("failure", &short_job))
            .size
            .height;
        let fail_sel = selector("failure", &long_job);
        let copy_sel = selector("copy", &long_job);
        let failure = bounds(&mut visual, fail_sel);
        let copy = bounds(&mut visual, copy_sel);

        assert!(
            failure.left() >= row.left() - px(0.5) && failure.right() <= row.right() + px(0.5),
            "{label}: failure {failure:?} must wrap inside row {row:?}"
        );
        assert!(
            failure.right() <= popup.right() + px(0.5),
            "{label}: failure {failure:?} must stay inside popup {popup:?}"
        );
        assert!(
            failure.size.height > one_line * 2.,
            "{label}: expected wrapped message taller than two lines ({one_line:?}), got {:?}",
            failure.size.height
        );
        assert!(
            failure.size.height <= one_line * 4. + px(1.),
            "{label}: expected at most four lines (one_line={one_line:?}), got {:?}",
            failure.size.height
        );
        assert!(
            copy.size.width > px(0.)
                && copy.size.height > px(0.)
                && copy.left() >= px(0.)
                && copy.right() <= px(320.)
                && copy.left() >= row.left() - px(0.5)
                && copy.right() <= row.right() + px(0.5)
                && copy.top() >= popup.top() - px(0.5)
                && copy.bottom() <= popup.bottom() + px(0.5),
            "{label}: copy {copy:?} must remain visible inside 320px window and row {row:?}"
        );
        assert!(
            copy.left() >= failure.right() - px(0.5) || copy.top() >= failure.bottom() - px(0.5),
            "{label}: copy {copy:?} must not overlap failure {failure:?}"
        );

        let fail_text_sel = selector("failure-text", &long_job);
        let text_before = bounds(&mut visual, fail_text_sel);
        assert!(
            text_before.size.height > failure.size.height,
            "{label}: expected failure text height {:?} to exceed viewport height {:?}",
            text_before.size.height,
            failure.size.height
        );
        visual.simulate_event(ScrollEvent {
            position: failure.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(-40.))),
            ..Default::default()
        });
        draw(&mut visual);
        let text_after = bounds(&mut visual, fail_text_sel);
        let failure_after = bounds(&mut visual, fail_sel);
        let copy_after = bounds(&mut visual, copy_sel);
        let max_offset = (text_before.size.height - failure.size.height).max(px(0.));
        let expected_shift = max_offset.min(px(40.));
        let actual_shift = text_before.top() - text_after.top();
        assert!(
            (actual_shift - expected_shift).abs() <= px(1.),
            "{label}: expected failure text top to move up by {expected_shift:?}, moved {actual_shift:?}"
        );
        assert_eq!(
            failure_after, failure,
            "{label}: scrolling failure text must keep viewport bounds unchanged"
        );
        assert_eq!(
            copy_after, copy,
            "{label}: scrolling failure text must keep Copy button bounds unchanged"
        );

        visual.simulate_event(ScrollEvent {
            position: failure.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(-10_000.))),
            ..Default::default()
        });
        draw(&mut visual);
        let text_bottom = bounds(&mut visual, fail_text_sel);
        assert!(
            (text_bottom.bottom() - failure.bottom()).abs() <= px(1.),
            "{label}: expected scrolled text bottom {:?} to reach viewport bottom {:?}",
            text_bottom.bottom(),
            failure.bottom()
        );

        set_clipboard(&app, "previous clipboard");
        click(&mut visual, copy_sel);
        assert_eq!(clipboard_text(&app).as_deref(), Some(message.as_str()));
    }
}

#[gpui::test]
fn copy_button_works_by_pointer_enter_and_space_and_keeps_list_and_row_open(
    cx: &mut TestAppContext,
) {
    let ext = setup(cx);
    let mut visual = open_window(cx, 320., 450.);
    let full_message = format!("START {} TAIL_END", "detail chunk ".repeat(45));
    assert!(full_message.len() > 500);
    let (job, done, context) = hold_with_context(cx, &ext, "Copy test");
    context
        .expect("running")
        .failure_message(full_message.clone());
    finish(
        done,
        JobResult::Failed(std::io::Error::other("PRIVATE_RAW_ERR_copy").into()),
    );
    frame(cx, &mut visual, 0);
    open_popup(&mut visual);

    let row_sel = selector("row", &job);
    let fail_sel = selector("failure", &job);
    let copy_sel = selector("copy", &job);
    visual.update(|window, app| {
        let tree = background_jobs_debug_a11y_snapshot(window, app);
        assert!(
            tree.nodes.iter().any(
                |(_, node)| node.role() == Role::Button && node.label() == Some("Copy message")
            )
        );
    });

    set_clipboard(cx, "previous clipboard");
    click(&mut visual, copy_sel);
    assert_eq!(clipboard_text(cx).as_deref(), Some(full_message.as_str()));
    bounds(&mut visual, POPUP);
    bounds(&mut visual, HEADING);
    bounds(&mut visual, row_sel);
    bounds(&mut visual, fail_sel);
    bounds(&mut visual, copy_sel);

    visual.simulate_keystrokes("tab");
    draw(&mut visual);
    focus_on(&mut visual, copy_sel);
    set_clipboard(cx, "before enter");
    visual.simulate_keystrokes("enter");
    draw(&mut visual);
    assert_eq!(clipboard_text(cx).as_deref(), Some(full_message.as_str()));
    bounds(&mut visual, POPUP);
    bounds(&mut visual, row_sel);

    set_clipboard(cx, "before space");
    visual.simulate_keystrokes("space");
    draw(&mut visual);
    assert_eq!(clipboard_text(cx).as_deref(), Some(full_message.as_str()));
    bounds(&mut visual, POPUP);
    bounds(&mut visual, row_sel);
}

#[gpui::test]
fn tab_reaches_copy_in_row_order_and_focus_recovers_when_rows_disappear(cx: &mut TestAppContext) {
    let ext = setup(cx);
    let mut visual = open_window(cx, 800., 600.);

    // Older failed job with message appears below newer failed job with message.
    let (old_fail, done_old, old_ctx) = hold_with_context(cx, &ext, "Old failure");
    old_ctx.expect("running").failure_message("Old reason");
    finish(
        done_old,
        JobResult::Failed(std::io::Error::other("old").into()),
    );
    cx.run_until_parked();

    let (_no_msg_fail, done_no_msg, _) = hold_with_context(cx, &ext, "No message failure");
    finish(
        done_no_msg,
        JobResult::Failed(std::io::Error::other("no msg").into()),
    );
    cx.run_until_parked();

    let (new_fail, done_new, new_ctx) = hold_with_context(cx, &ext, "New failure");
    new_ctx.expect("running").failure_message("New reason");
    finish(
        done_new,
        JobResult::Failed(std::io::Error::other("new").into()),
    );
    cx.run_until_parked();

    let (_ok_job, done_ok, _) = hold_with_context(cx, &ext, "Done job");
    finish(done_ok, JobResult::Ok(()));
    cx.run_until_parked();

    let (running, done_running, _) = hold_with_context(cx, &ext, "Running job");
    frame(cx, &mut visual, 0);
    open_popup(&mut visual);

    visual.simulate_keystrokes("tab");
    draw(&mut visual);
    focus_on(&mut visual, selector("cancel", &running));
    visual.simulate_keystrokes("tab");
    draw(&mut visual);
    focus_on(&mut visual, selector("copy", &new_fail));
    visual.simulate_keystrokes("tab");
    draw(&mut visual);
    focus_on(&mut visual, selector("copy", &old_fail));
    visual.simulate_keystrokes("tab");
    draw(&mut visual);
    focus_on(&mut visual, CLEAR);

    visual.simulate_keystrokes("shift-tab");
    draw(&mut visual);
    focus_on(&mut visual, selector("copy", &old_fail));
    click(&mut visual, CLEAR);
    assert!(visual.debug_bounds(selector("row", &old_fail)).is_none());
    assert!(visual.debug_bounds(selector("row", &new_fail)).is_none());
    focus_on(&mut visual, HEADING);
    finish(done_running, JobResult::Ok(()));
    frame(cx, &mut visual, 0);
    click(&mut visual, CLEAR);

    // Ten-row eviction drops the oldest finished row while its Copy button has focus.
    let (evicted, done_evicted, evicted_ctx) = hold_with_context(cx, &ext, "Evicted failure");
    evicted_ctx
        .expect("running")
        .failure_message("Will be evicted");
    finish(
        done_evicted,
        JobResult::Failed(std::io::Error::other("evicted").into()),
    );
    cx.run_until_parked();
    for index in 0..9 {
        let (_, done, _) = hold_with_context(cx, &ext, &format!("Filler {index}"));
        finish(done, JobResult::Ok(()));
        cx.run_until_parked();
    }
    frame(cx, &mut visual, 0);
    visual.simulate_keystrokes("tab");
    draw(&mut visual);
    focus_on(&mut visual, selector("copy", &evicted));

    let (_, done_tenth, _) = hold_with_context(cx, &ext, "Eleventh job");
    finish(done_tenth, JobResult::Ok(()));
    frame(cx, &mut visual, 0);
    assert!(visual.debug_bounds(selector("row", &evicted)).is_none());
    focus_on(&mut visual, HEADING);
}

#[gpui::test]
fn status_bar_toast_announcements_keep_todays_text_and_descriptions_order_state_then_detail(
    cx: &mut TestAppContext,
) {
    let ext = setup(cx);
    let mut visual = open_window(cx, 800., 600.);

    // Status bar item keeps today's text with status and failure message set.
    let (job, done, context) = hold_with_context(cx, &ext, "Index files");
    let context = context.expect("running");
    context.status("Uploading 3 of 12");
    context.failure_message("Disk is full");
    frame(cx, &mut visual, 100);
    assert_eq!(text(&mut visual, LABEL), "Index files Running");
    context.progress(Progress::Determinate {
        completed: 10.,
        total: 40.,
    });
    frame(cx, &mut visual, 100);
    assert_eq!(text(&mut visual, LABEL), "Index files 25%");

    // Open active list: status updates publish no announcement; cancel and end keep today's text.
    open_popup(&mut visual);
    context.status("Uploading 4 of 12");
    frame(cx, &mut visual, 100);
    assert!(announcements(&mut visual).is_empty());
    assert_state_then_detail(
        &row_description(&mut visual, "Index files"),
        "Running",
        "Uploading 4 of 12",
        &["Disk is full"],
    );

    job.cancel();
    let cancel_msg = next_announcement(cx, &mut visual);
    assert_eq!(cancel_msg, ["Cancellation requested for Index files"]);
    frame(cx, &mut visual, 100);
    assert!(announcements(&mut visual).is_empty());

    finish(
        done,
        JobResult::Failed(std::io::Error::other("PRIVATE_RAW_ERR_toast").into()),
    );
    let end_msg = next_announcement(cx, &mut visual);
    assert_eq!(end_msg, ["Index files: Failed"]);
    assert_state_then_detail(
        &row_description(&mut visual, "Index files"),
        "Failed",
        "Disk is full",
        &["Uploading 4 of 12", "PRIVATE_RAW_ERR_toast"],
    );
    assert_eq!(text(&mut visual, LABEL), NAME);

    // Failure toast (with popup closed) keeps today's action label.
    visual.simulate_keystrokes("escape");
    draw(&mut visual);
    let (_toast_job, done_toast, toast_ctx) = hold_with_context(cx, &ext, "Toast failure");
    let toast_ctx = toast_ctx.expect("running");
    toast_ctx.status("Hidden status");
    toast_ctx.failure_message("Hidden toast message");
    finish(
        done_toast,
        JobResult::Failed(std::io::Error::other("PRIVATE_RAW_ERR_hidden").into()),
    );
    frame(cx, &mut visual, 200);
    assert!(has_toast(&mut visual));
    assert_eq!(text(&mut visual, "TOAST-ACTION"), "Show Jobs");
}

#[gpui::test]
fn two_jobs_keep_own_texts_and_late_calls_after_end_do_not_change_or_panic(
    cx: &mut TestAppContext,
) {
    let ext = setup(cx);
    let mut visual = open_window(cx, 800., 600.);
    open_popup(&mut visual);

    let (a, done_a, ctx_a) = hold_with_context(cx, &ext, "Job A");
    let (b, done_b, ctx_b) = hold_with_context(cx, &ext, "Job B");
    let ctx_a = ctx_a.expect("running A");
    let ctx_b = ctx_b.expect("running B");

    ctx_a.status("Status A");
    ctx_a.failure_message("Failure A");
    ctx_b.status("Status B");
    ctx_b.failure_message("Failure B");
    frame(cx, &mut visual, 100);
    assert_eq!(snapshot(cx, a.id()).status.as_deref(), Some("Status A"));
    assert_eq!(snapshot(cx, b.id()).status.as_deref(), Some("Status B"));
    assert_eq!(text(&mut visual, selector("status-text", &a)), "Status A");
    assert_eq!(text(&mut visual, selector("status-text", &b)), "Status B");
    assert!(visual.debug_bounds(selector("failure", &a)).is_none());
    assert!(visual.debug_bounds(selector("failure", &b)).is_none());

    ctx_a.status("Status A2");
    frame(cx, &mut visual, 100);
    assert_eq!(snapshot(cx, a.id()).status.as_deref(), Some("Status A2"));
    assert_eq!(snapshot(cx, b.id()).status.as_deref(), Some("Status B"));
    assert_eq!(text(&mut visual, selector("status-text", &a)), "Status A2");
    assert_eq!(text(&mut visual, selector("status-text", &b)), "Status B");

    finish(
        done_a,
        JobResult::Failed(std::io::Error::other("err A").into()),
    );
    finish(done_b, JobResult::Ok(()));
    let (c, done_c, ctx_c) = hold_with_context(cx, &ext, "Job C");
    let ctx_c = ctx_c.expect("running C");
    finish(
        done_c,
        JobResult::Failed(std::io::Error::other("err C").into()),
    );
    let (d, done_d, ctx_d) = hold_with_context(cx, &ext, "Job D");
    let ctx_d = ctx_d.expect("running D");
    d.cancel();
    finish(done_d, JobResult::Cancelled);
    frame(cx, &mut visual, 0);

    // Late calls on ended jobs change nothing and do not panic.
    ctx_a.status("Late status A");
    ctx_a.failure_message("Late failure A");
    ctx_b.status("Late status B");
    ctx_b.failure_message("Late failure B");
    ctx_c.status("Late status C");
    ctx_c.failure_message("Late failure C");
    ctx_d.status("Late status D");
    ctx_d.failure_message("Late failure D");
    frame(cx, &mut visual, 100);

    assert_eq!(snapshot(cx, a.id()).status, None);
    assert_eq!(
        snapshot(cx, a.id()).failure_message.as_deref(),
        Some("Failure A")
    );
    assert_eq!(text(&mut visual, selector("failure", &a)), "Failure A");
    click(&mut visual, selector("copy", &a));
    assert_eq!(clipboard_text(cx).as_deref(), Some("Failure A"));

    assert_eq!(snapshot(cx, b.id()).status, None);
    assert!(visual.debug_bounds(selector("failure", &b)).is_none());
    assert!(visual.debug_bounds(selector("copy", &b)).is_none());

    assert_eq!(snapshot(cx, c.id()).status, None);
    assert_eq!(snapshot(cx, c.id()).failure_message, None);
    assert!(visual.debug_bounds(selector("failure", &c)).is_none());
    assert!(visual.debug_bounds(selector("copy", &c)).is_none());

    assert_eq!(snapshot(cx, d.id()).status, None);
    assert!(visual.debug_bounds(selector("failure", &d)).is_none());
    assert!(visual.debug_bounds(selector("copy", &d)).is_none());
}
