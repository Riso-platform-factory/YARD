#[path = "support/all_threads_lock.rs"]
mod all_threads_lock;

use futures::channel::oneshot;
use gpui::{TestAppContext, VisualTestContext, px, size};
use std::time::Duration;
use tracing::Level;
use yard_shell::{Extension, Job, JobContext, JobResult, JobSpec, JobState};
use yard_test::{Trace, TraceGroup, capture_logs_on_all_threads};

yard_test::install_before_main!();

const SUCCESS_TITLE: &str = "PRIVATE_DETAIL_SUCCESS_TITLE_11aa";
const SUCCESS_STATUS: &str = "PRIVATE_DETAIL_SUCCESS_STATUS_22bb";
const SUCCESS_MESSAGE: &str = "PRIVATE_DETAIL_SUCCESS_MESSAGE_33cc";

const FAIL_TITLE: &str = "PRIVATE_DETAIL_FAIL_TITLE_44dd";
const FAIL_ERROR: &str = "PRIVATE_DETAIL_FAIL_ERROR_55ee";
const FAIL_STATUS: &str = "PRIVATE_DETAIL_FAIL_STATUS_66ff";
const FAIL_MESSAGE: &str = "PRIVATE_DETAIL_FAIL_MESSAGE_7700";

const CANCEL_TITLE: &str = "PRIVATE_DETAIL_CANCEL_TITLE_8811";
const CANCEL_STATUS: &str = "PRIVATE_DETAIL_CANCEL_STATUS_9922";
const CANCEL_MESSAGE: &str = "PRIVATE_DETAIL_CANCEL_MESSAGE_aa33";

const PANIC_TITLE: &str = "PRIVATE_DETAIL_PANIC_TITLE_bb44";
const PANIC_PAYLOAD: &str = "PRIVATE_DETAIL_PANIC_PAYLOAD_cc55";
const PANIC_STATUS: &str = "PRIVATE_DETAIL_PANIC_STATUS_dd66";
const PANIC_MESSAGE: &str = "PRIVATE_DETAIL_PANIC_MESSAGE_ee77";

const ALL_MARKERS: [&str; 14] = [
    SUCCESS_TITLE,
    SUCCESS_STATUS,
    SUCCESS_MESSAGE,
    FAIL_TITLE,
    FAIL_ERROR,
    FAIL_STATUS,
    FAIL_MESSAGE,
    CANCEL_TITLE,
    CANCEL_STATUS,
    CANCEL_MESSAGE,
    PANIC_TITLE,
    PANIC_PAYLOAD,
    PANIC_STATUS,
    PANIC_MESSAGE,
];

fn setup(cx: &mut TestAppContext) -> Extension {
    cx.update(|app| {
        yard_settings::init(app);
        yard_i18n::init(app);
        yard_i18n::set_system_locale_for_tests(app, Some("en"));
        yard_ui::init(app);
        app.set_reduce_motion(true);
        yard_shell::bind_default_keys(app);
        yard_shell::install_background_jobs_status(app);
        Extension::new(app, "detail-logging").unwrap()
    })
}

fn open_window(cx: &mut TestAppContext) -> VisualTestContext {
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

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let point = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"))
        .center();
    visual.simulate_click(point, Default::default());
    draw(visual);
}

fn selector(part: &str, job: &Job<()>) -> &'static str {
    format!("background-jobs-{part}-{}", job.id()).leak()
}

fn hold_with_context(
    cx: &TestAppContext,
    ext: &Extension,
    operation: &'static str,
    title: &'static str,
) -> (Job<()>, oneshot::Sender<JobResult<()>>, JobContext) {
    let (finish, done) = oneshot::channel();
    let (started, mut receiver) = oneshot::channel();
    let job = cx.update(|app| {
        ext.start_job(
            app,
            JobSpec::new(operation, title),
            move |context| async move {
                let _ = started.send(context);
                done.await.expect("test retains completion sender")
            },
        )
        .unwrap()
    });
    cx.run_until_parked();
    (job, finish, receiver.try_recv().unwrap().expect("running"))
}

fn run_group(trace: &Trace, operation: &str, job: u64) -> TraceGroup {
    let id = job.to_string();
    let groups: Vec<_> = trace
        .groups()
        .into_iter()
        .filter(|group| {
            group.name == "job-run"
                && group.fields.get("operation").map(String::as_str) == Some(operation)
                && group.fields.get("job").map(String::as_str) == Some(id.as_str())
        })
        .collect();
    assert_eq!(groups.len(), 1, "{groups:#?}");
    groups.into_iter().next().unwrap()
}

fn clipboard_text(cx: &TestAppContext) -> Option<String> {
    cx.read(|app| app.read_from_clipboard().and_then(|item| item.text()))
}

#[gpui::test]
fn private_title_error_status_and_message_never_appear_in_logs_or_traces_and_clipboard_holds_only_message(
    cx: &mut TestAppContext,
) {
    all_threads_lock::run_locked_gpui(cx, |cx| {
        let ext = setup(cx);
        let mut visual = open_window(cx);
        capture_logs_on_all_threads(|trace| {
            let (ok_job, done_ok, ok_ctx) =
                hold_with_context(cx, &ext, "detail-log-ok", SUCCESS_TITLE);
            ok_ctx.status(SUCCESS_STATUS);
            ok_ctx.failure_message(SUCCESS_MESSAGE);
            frame(cx, &mut visual, 100);
            done_ok.send(JobResult::Ok(())).unwrap();
            frame(cx, &mut visual, 0);

            let (cancel_job, done_cancel, cancel_ctx) =
                hold_with_context(cx, &ext, "detail-log-cancel", CANCEL_TITLE);
            cancel_ctx.status(CANCEL_STATUS);
            cancel_ctx.failure_message(CANCEL_MESSAGE);
            frame(cx, &mut visual, 100);
            cancel_job.cancel();
            done_cancel.send(JobResult::Cancelled).unwrap();
            frame(cx, &mut visual, 0);

            let (fail_job, done_fail, fail_ctx) =
                hold_with_context(cx, &ext, "detail-log-fail", FAIL_TITLE);
            fail_ctx.status(FAIL_STATUS);
            fail_ctx.failure_message(FAIL_MESSAGE);
            frame(cx, &mut visual, 100);
            done_fail
                .send(JobResult::Failed(std::io::Error::other(FAIL_ERROR).into()))
                .unwrap();

            let (release_panic, panic_gate) = oneshot::channel::<()>();
            let panic_job = cx.update(|app| {
                ext.start_job(
                    app,
                    JobSpec::new("detail-log-panic", PANIC_TITLE),
                    move |context| async move {
                        context.status(PANIC_STATUS);
                        context.failure_message(PANIC_MESSAGE);
                        panic_gate.await.unwrap();
                        panic!("{PANIC_PAYLOAD}");
                    },
                )
                .unwrap()
            });
            frame(cx, &mut visual, 100);
            release_panic.send(()).unwrap();
            frame(cx, &mut visual, 200);

            assert!(visual.update(|window, app| yard_shell::has_toast(window, app)));
            click(&mut visual, "TOAST-ACTION");

            let rows = cx.read(yard_shell::background_jobs_snapshot);
            for (job, expected) in [
                (&ok_job, JobState::Succeeded),
                (&cancel_job, JobState::Cancelled),
                (&fail_job, JobState::Failed),
                (&panic_job, JobState::Failed),
            ] {
                assert_eq!(
                    rows.iter().find(|row| row.id == job.id()).unwrap().state,
                    expected
                );
            }

            // Copy holds only the message, none of the other markers.
            click(&mut visual, selector("copy", &fail_job));
            assert_eq!(clipboard_text(cx).as_deref(), Some(FAIL_MESSAGE));
            click(&mut visual, selector("copy", &panic_job));
            assert_eq!(clipboard_text(cx).as_deref(), Some(PANIC_MESSAGE));

            for (operation, id, result) in [
                ("detail-log-ok", ok_job.id(), "succeeded"),
                ("detail-log-cancel", cancel_job.id(), "cancelled"),
                ("detail-log-fail", fail_job.id(), "failed"),
                ("detail-log-panic", panic_job.id(), "panicked"),
            ] {
                let group = run_group(trace, operation, id);
                assert!(trace.lines_in(&group).iter().any(|line| {
                    line.level == Level::DEBUG
                        && line.fields.get("result").map(String::as_str) == Some(result)
                }));
            }
            assert_eq!(
                trace
                    .lines()
                    .iter()
                    .filter(|line| line.level == Level::ERROR)
                    .count(),
                2
            );
            assert_eq!(
                trace
                    .records()
                    .iter()
                    .filter(|record| record.level == log::Level::Error)
                    .count(),
                2
            );
            assert!(trace.group("toast-show").is_some());
            assert!(trace.group("item-popup").is_some());

            let lifecycle = format!("{:#?}\n{:#?}", trace.groups(), trace.lines());
            let diagnostic = format!("{:#?}", trace.records());
            for marker in ALL_MARKERS {
                assert!(
                    !lifecycle.contains(marker),
                    "lifecycle trace leaked {marker:?}"
                );
                assert!(
                    !diagnostic.contains(marker),
                    "diagnostic log leaked {marker:?}"
                );
            }
        });
    });
}
