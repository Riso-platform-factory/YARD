//! Acceptance tests for #81 part C: PDF exports at quit.
//!
//! Contract (`docs/src/development/prompt-and-close-guard.md`, "Exports at quit"):
//! - A PDF export is a background job from layout start until its result is
//!   delivered: it appears in `background_jobs_snapshot` as `"Export PDF"` with
//!   `Progress::Indeterminate`.
//! - The save dialog phase (`PdfDestination::Choose`) is not a job: it is not
//!   counted by quit, and closing its window cancels it as today.
//! - Quitting with an export running asks the background jobs prompt
//!   (**Keep Open**, **Cancel Jobs and Quit**, **Wait and Quit**).
//! - **Keep Open** keeps the window and running export alive.
//! - **Cancel Jobs and Quit** before publication ends the export `Cancelled`
//!   with no destination file and no staging folder left, then quits.
//! - **Cancel Jobs and Quit** once publishing has begun waits for publication,
//!   delivers the real `Saved` or `Failed` result, cleans up staging, then quits.
//! - **Wait and Quit** waits for `Saved` to be delivered, then quits.
//! - While a quit asks about jobs, new exports are refused as `Unavailable`;
//!   after **Keep Open**, exports are allowed again.
//! - Closing the last window behaves the same as quit when it would end the
//!   application, and does not prompt when closing would not end the application.
//! - `ext.print` is unchanged: it is not a background job and an open print is
//!   settled `Cancelled` at quit.

#[path = "support/export_quit_platform.rs"]
mod platform;

use futures::{StreamExt as _, channel::oneshot};
use gpui::{AnyWindowHandle, PromptLevel, TestAppContext, WindowHandle};
use platform::{
    CANCEL_AND_QUIT, EXPORT_JOB_TITLE, Gate, HookWriter, JOBS_PROMPT_TITLE, KEEP_OPEN,
    ManualChooser, WAIT_AND_QUIT, assert_reopens_with_lopdf, dir_entries, has_staging_dir,
    init_production_shell, next_prompt_with_timeout, open_shell_window, run_app, sample_document,
    start_export, yield_foreground,
};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{Arc, Mutex, atomic::Ordering},
    time::Duration,
};
use tempfile::TempDir;
use yard_shell::{
    Extension, JobResult, JobSnapshot, JobSpec, JobState, LastWindowPolicy, PdfChooserOutcome,
    PdfDestination, PdfExportFailure, PdfExportResult, PdfWriteError, PrintBackend, PrintJob,
    PrintOutcome, PrintResult, PrintSeam, PrintSystem, Progress, Quit, Shell,
    background_jobs_snapshot, install_background_jobs_status, set_last_window_policy,
    set_pdf_chooser, set_pdf_writer, set_print_seam, set_print_system,
};
use yard_ui::print_layout::{PrintOptions, layout};

const PROMPT_TIMEOUT: Duration = Duration::from_millis(500);

fn active_jobs(snapshots: &[JobSnapshot]) -> Vec<JobSnapshot> {
    snapshots
        .iter()
        .filter(|job| {
            matches!(
                job.state,
                JobState::Queued | JobState::Running | JobState::Cancelling
            )
        })
        .cloned()
        .collect()
}

fn export_jobs(snapshots: &[JobSnapshot]) -> Vec<JobSnapshot> {
    snapshots
        .iter()
        .filter(|job| job.title.as_ref() == EXPORT_JOB_TITLE)
        .cloned()
        .collect()
}

fn assert_jobs_prompt(prompt: &platform::PendingPrompt, expected_count: usize) {
    assert_eq!(prompt.level, PromptLevel::Warning);
    assert_eq!(prompt.message, JOBS_PROMPT_TITLE);
    assert_eq!(
        prompt.labels(),
        vec![
            KEEP_OPEN.to_owned(),
            CANCEL_AND_QUIT.to_owned(),
            WAIT_AND_QUIT.to_owned(),
        ]
    );
    assert!(
        prompt.answers[0].is_cancel(),
        "Keep Open must carry the cancel role"
    );
    let detail = prompt.detail.as_deref().unwrap_or("");
    let count = expected_count.to_string();
    assert!(
        detail.split_whitespace().any(|word| word == count),
        "jobs prompt detail should mention {expected_count} job(s), got: {detail:?}"
    );
}

#[derive(Clone, Default)]
struct ManualPrintSeam {
    pending: Arc<Mutex<Vec<oneshot::Sender<PrintOutcome>>>>,
    notified: Arc<Mutex<Option<oneshot::Sender<()>>>>,
}

impl ManualPrintSeam {
    fn new() -> (Arc<Self>, oneshot::Receiver<()>) {
        let (tx, rx) = oneshot::channel();
        let seam = Arc::new(Self {
            pending: Arc::new(Mutex::new(Vec::new())),
            notified: Arc::new(Mutex::new(Some(tx))),
        });
        (seam, rx)
    }

    fn take_pending(&self) -> Option<oneshot::Sender<PrintOutcome>> {
        self.pending.lock().unwrap().pop()
    }
}

impl PrintSeam for ManualPrintSeam {
    fn print(&self, _job: PrintJob) -> oneshot::Receiver<PrintOutcome> {
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().push(tx);
        if let Some(notify) = self.notified.lock().unwrap().take() {
            let _ = notify.send(());
        }
        rx
    }
}

#[test]
fn running_export_shows_as_export_pdf_job_with_indeterminate_progress() {
    let temp_dir = TempDir::new().unwrap();
    let given_target = temp_dir.path().join("running-given.pdf");
    let chosen_target = temp_dir.path().join("running-chosen.pdf");
    let options = PrintOptions::default();

    let given_doc = sample_document("RUNNING-GIVEN");
    let given_pages = layout(&given_doc, options).unwrap().page_count();
    let chosen_doc = sample_document("RUNNING-CHOSEN");
    let chosen_pages = layout(&chosen_doc, options).unwrap().page_count();

    let (writer, writer_state) = HookWriter::new();
    let (given_gate, given_arrived, given_release) = Gate::new();
    let (chosen_gate, chosen_arrived, chosen_release) = Gate::new();
    let chooser = ManualChooser::new(true);
    let mut chooser_rx = chooser.take_receiver();

    let snapshots_during_given = Arc::new(Mutex::new(Vec::new()));
    let snapshots_after_given = Arc::new(Mutex::new(Vec::new()));
    let snapshots_during_dialog = Arc::new(Mutex::new(Vec::new()));
    let snapshots_during_chosen = Arc::new(Mutex::new(Vec::new()));
    let snapshots_after_chosen = Arc::new(Mutex::new(Vec::new()));
    let given_results_out = Arc::new(Mutex::new(Vec::new()));
    let chosen_results_out = Arc::new(Mutex::new(Vec::new()));

    let s_dg = snapshots_during_given.clone();
    let s_ag = snapshots_after_given.clone();
    let s_dd = snapshots_during_dialog.clone();
    let s_dc = snapshots_during_chosen.clone();
    let s_ac = snapshots_after_chosen.clone();
    let r_g = given_results_out.clone();
    let r_c = chosen_results_out.clone();
    let g_target = given_target.clone();
    let c_target = chosen_target.clone();

    let control = run_app(move |cx, control| {
        let ext = init_production_shell(cx);
        set_pdf_writer(cx, writer);
        set_pdf_chooser(cx, Box::new(chooser));
        let __open_1 = open_shell_window(cx);
        cx.spawn(async move |cx| {
            let window = __open_1.await;

            control.register_gate(given_gate.clone());
            control.register_gate(chosen_gate.clone());
            writer_state.lock().unwrap().write_gate_after = Some(given_gate);

            let (given_res, given_done) = cx.update(|cx| {
                start_export(
                    &ext,
                    window,
                    cx,
                    given_doc,
                    options,
                    PdfDestination::Path(g_target),
                )
            });

            cx.spawn(async move |cx| {
                given_arrived.await.expect("given export reached writer");
                *s_dg.lock().unwrap() = cx.update(|cx| background_jobs_snapshot(cx));
                given_release.release();

                let res = given_done.await.expect("given export delivered result");
                r_g.lock().unwrap().push(res);
                yield_foreground(cx, 3).await;
                *s_ag.lock().unwrap() = cx.update(|cx| background_jobs_snapshot(cx));
                assert_eq!(*given_res.lock().unwrap(), vec![res]);

                // Now verify Choose: dialog phase is NOT a job; write phase IS a job.
                writer_state.lock().unwrap().write_gate_after = Some(chosen_gate);
                let (_chosen_res, chosen_done) = cx.update(|cx| {
                    start_export(
                        &ext,
                        window,
                        cx,
                        chosen_doc,
                        options,
                        PdfDestination::Choose,
                    )
                });

                let dialog_tx = chooser_rx
                    .next()
                    .await
                    .expect("save dialog opened for Choose");
                yield_foreground(cx, 2).await;
                *s_dd.lock().unwrap() = cx.update(|cx| background_jobs_snapshot(cx));

                dialog_tx
                    .send(PdfChooserOutcome::Chosen(c_target))
                    .expect("chooser waiting");
                chosen_arrived.await.expect("chosen export reached writer");
                *s_dc.lock().unwrap() = cx.update(|cx| background_jobs_snapshot(cx));
                chosen_release.release();

                let res = chosen_done.await.expect("chosen export delivered result");
                r_c.lock().unwrap().push(res);
                yield_foreground(cx, 3).await;
                *s_ac.lock().unwrap() = cx.update(|cx| background_jobs_snapshot(cx));
                control.finish();
            })
            .detach();
        })
        .detach();
    });

    assert_eq!(control.quit_calls(), 0);
    assert_eq!(
        *given_results_out.lock().unwrap(),
        vec![PdfExportResult::Saved { pages: given_pages }]
    );
    assert_eq!(
        *chosen_results_out.lock().unwrap(),
        vec![PdfExportResult::Saved {
            pages: chosen_pages
        }]
    );

    // 1. Given-path export running shows as "Export PDF" with no progress fraction.
    let during_given = active_jobs(&snapshots_during_given.lock().unwrap());
    assert_eq!(
        during_given.len(),
        1,
        "running Path export must appear as one active background job"
    );
    assert_eq!(during_given[0].title.as_ref(), EXPORT_JOB_TITLE);
    assert_eq!(during_given[0].state, JobState::Running);
    assert_eq!(during_given[0].progress, Progress::Indeterminate);

    let after_given = snapshots_after_given.lock().unwrap();
    assert!(
        active_jobs(&after_given).is_empty(),
        "no active jobs may remain after export finishes"
    );
    let finished_given = export_jobs(&after_given);
    assert_eq!(finished_given.len(), 1);
    assert_eq!(finished_given[0].state, JobState::Succeeded);
    assert_eq!(finished_given[0].progress, Progress::Indeterminate);

    // 2. Save dialog phase is NOT an active job (nor a second finished job).
    let during_dialog = snapshots_during_dialog.lock().unwrap();
    assert!(
        active_jobs(&during_dialog).is_empty(),
        "an export waiting on the save dialog must NOT appear as an active job"
    );
    assert_eq!(
        export_jobs(&during_dialog).len(),
        1,
        "save dialog must not add an Export PDF job before a path is chosen"
    );

    // 3. Once a path is chosen and export runs, it shows as "Export PDF".
    let during_chosen = active_jobs(&snapshots_during_chosen.lock().unwrap());
    assert_eq!(
        during_chosen.len(),
        1,
        "running Choose export after path selection must appear as one active job"
    );
    assert_eq!(during_chosen[0].title.as_ref(), EXPORT_JOB_TITLE);
    assert_eq!(during_chosen[0].state, JobState::Running);
    assert_eq!(during_chosen[0].progress, Progress::Indeterminate);

    let after_chosen = snapshots_after_chosen.lock().unwrap();
    assert!(active_jobs(&after_chosen).is_empty());
    let finished_chosen = export_jobs(&after_chosen);
    assert_eq!(finished_chosen.len(), 2);
    assert!(
        finished_chosen
            .iter()
            .all(|job| job.state == JobState::Succeeded && job.progress == Progress::Indeterminate)
    );

    assert_reopens_with_lopdf(&given_target, given_pages, "RUNNING-GIVEN");
    assert_reopens_with_lopdf(&chosen_target, chosen_pages, "RUNNING-CHOSEN");
    assert_eq!(
        dir_entries(temp_dir.path()),
        vec![chosen_target, given_target]
    );
}

#[test]
fn save_dialog_phase_is_not_a_job_does_not_block_quit_and_closes_as_today() {
    let temp_dir = TempDir::new().unwrap();

    // Case A: Quitting while the save dialog is open does NOT ask the jobs prompt.
    {
        let chooser = ManualChooser::new(true);
        let mut chooser_rx = chooser.take_receiver();
        let snapshots_during_dialog = Arc::new(Mutex::new(Vec::new()));
        let s_dd = snapshots_during_dialog.clone();

        let control = run_app(move |cx, control| {
            let ext = init_production_shell(cx);
            set_pdf_chooser(cx, Box::new(chooser));
            let __open_1 = open_shell_window(cx);
            cx.spawn(async move |cx| {
                let window = __open_1.await;

                let _ = cx.update(|cx| {
                    start_export(
                        &ext,
                        window,
                        cx,
                        sample_document("DIALOG-QUIT"),
                        PrintOptions::default(),
                        PdfDestination::Choose,
                    )
                });

                cx.spawn(async move |cx| {
                    let _dialog_tx = chooser_rx.next().await.expect("save dialog opened");
                    yield_foreground(cx, 2).await;
                    *s_dd.lock().unwrap() = cx.update(|cx| background_jobs_snapshot(cx));
                    cx.update(|cx| yard_shell::dispatch_action(cx, &Quit));
                    // Wait briefly in case a broken implementation shows a prompt instead of quitting.
                    yield_foreground(cx, 6).await;
                    control.finish();
                })
                .detach();
            })
            .detach();
        });

        assert!(
            active_jobs(&snapshots_during_dialog.lock().unwrap()).is_empty(),
            "save dialog phase must not create an active job"
        );
        assert!(
            control.recorded_prompts().is_empty(),
            "quitting during the save dialog must NOT show the jobs prompt, saw: {:?}",
            control.recorded_prompts()
        );
        assert_eq!(
            control.quit_calls(),
            1,
            "quitting during the save dialog must commit quit without asking about jobs"
        );
    }

    // Case B: Closing the last window while the save dialog is open does NOT ask
    // the jobs prompt and cancels the export as today.
    {
        let chooser = ManualChooser::new(true);
        let mut chooser_rx = chooser.take_receiver();
        let late_target = temp_dir.path().join("late-after-close.pdf");
        let results_out = Arc::new(Mutex::new(Vec::new()));
        let r_out = results_out.clone();
        let target_in_app = late_target.clone();

        let control = run_app(move |cx, control| {
            let ext = init_production_shell(cx);
            set_last_window_policy(cx, LastWindowPolicy::Quit);
            set_pdf_chooser(cx, Box::new(chooser));
            let __open_1 = open_shell_window(cx);
            cx.spawn(async move |cx| {
                let window = __open_1.await;

                let (results, done_rx) = cx.update(|cx| {
                    start_export(
                        &ext,
                        window,
                        cx,
                        sample_document("DIALOG-CLOSE"),
                        PrintOptions::default(),
                        PdfDestination::Choose,
                    )
                });

                cx.spawn(async move |cx| {
                    let dialog_tx = chooser_rx.next().await.expect("save dialog opened");
                    assert!(
                        !control.simulate_close(window.into()),
                        "YARD owns the window close"
                    );
                    let result = done_rx.await.expect("closing window cancels dialog export");
                    r_out.lock().unwrap().push(result);
                    let _ = dialog_tx.send(PdfChooserOutcome::Chosen(target_in_app));
                    yield_foreground(cx, 6).await;
                    *r_out.lock().unwrap() = results.lock().unwrap().clone();
                    control.finish();
                })
                .detach();
            })
            .detach();
        });

        assert!(
            control.recorded_prompts().is_empty(),
            "closing the window during save dialog must not show the jobs prompt"
        );
        assert_eq!(
            *results_out.lock().unwrap(),
            vec![PdfExportResult::Cancelled],
            "closing the window during save dialog must cancel the export once"
        );
        assert!(
            !late_target.exists(),
            "late dialog answer must write nothing"
        );
        assert_eq!(control.quit_calls(), 1);
    }
}

#[test]
fn quit_with_running_export_asks_jobs_prompt_and_keep_open_keeps_everything() {
    let temp_dir = TempDir::new().unwrap();
    let target = temp_dir.path().join("keep-open.pdf");
    let options = PrintOptions::default();
    let doc = sample_document("KEEP-OPEN-EXPORT");
    let expected_pages = layout(&doc, options).unwrap().page_count();

    let (writer, writer_state) = HookWriter::new();
    let (gate, arrived, release) = Gate::new();
    let results_out = Arc::new(Mutex::new(Vec::new()));
    let still_running_after_keep = Arc::new(Mutex::new(false));
    let window_open_after_keep = Arc::new(Mutex::new(false));
    let final_jobs = Arc::new(Mutex::new(Vec::new()));

    let r_out = results_out.clone();
    let running_flag = still_running_after_keep.clone();
    let window_flag = window_open_after_keep.clone();
    let f_jobs = final_jobs.clone();
    let target_in_app = target.clone();

    let control = run_app(move |cx, control| {
        let ext = init_production_shell(cx);
        set_pdf_writer(cx, writer);
        let __open_1 = open_shell_window(cx);
        cx.spawn(async move |cx| {
            let window = __open_1.await;

            let mut prompts = control.take_prompt_receiver();

            control.register_gate(gate.clone());
            writer_state.lock().unwrap().write_gate_after = Some(gate);

            let (results, done_rx) = cx.update(|cx| {
                start_export(
                    &ext,
                    window,
                    cx,
                    doc,
                    options,
                    PdfDestination::Path(target_in_app),
                )
            });

            cx.spawn(async move |cx| {
                arrived.await.expect("export reached write_temp gate");
                cx.update(|cx| yard_shell::dispatch_action(cx, &Quit));

                let prompt = next_prompt_with_timeout(&mut prompts, cx, PROMPT_TIMEOUT)
                    .await
                    .expect("quitting with a running export must ask the jobs prompt");
                assert_jobs_prompt(&prompt, 1);
                assert_eq!(control.quit_calls(), 0);

                prompt.answer_label(KEEP_OPEN);
                yield_foreground(cx, 5).await;

                assert_eq!(control.quit_calls(), 0, "Keep Open must not quit");
                assert!(
                    results.lock().unwrap().is_empty(),
                    "export is still paused at the writer gate"
                );
                *window_flag.lock().unwrap() =
                    cx.update(|cx| cx.windows() == vec![AnyWindowHandle::from(window)]);
                let snap = cx.update(|cx| background_jobs_snapshot(cx));
                *running_flag.lock().unwrap() = active_jobs(&snap).iter().any(|job| {
                    job.title.as_ref() == EXPORT_JOB_TITLE && job.state == JobState::Running
                });

                release.release();
                let result = done_rx.await.expect("export finishes after Keep Open");
                r_out.lock().unwrap().push(result);
                yield_foreground(cx, 4).await;
                *f_jobs.lock().unwrap() = cx.update(|cx| background_jobs_snapshot(cx));
                control.finish();
            })
            .detach();
        })
        .detach();
    });

    assert_eq!(
        control.recorded_prompts().len(),
        1,
        "quitting with a running export must ask the jobs prompt"
    );
    assert_eq!(control.quit_calls(), 0, "Keep Open must keep the app open");
    assert!(
        *window_open_after_keep.lock().unwrap(),
        "Keep Open must keep the window open"
    );
    assert!(
        *still_running_after_keep.lock().unwrap(),
        "Keep Open must leave the Export PDF job running"
    );
    assert_eq!(
        *results_out.lock().unwrap(),
        vec![PdfExportResult::Saved {
            pages: expected_pages
        }]
    );
    let jobs = export_jobs(&final_jobs.lock().unwrap());
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].state, JobState::Succeeded);
    assert_reopens_with_lopdf(&target, expected_pages, "KEEP-OPEN-EXPORT");
    assert_eq!(dir_entries(temp_dir.path()), vec![target]);
}

#[test]
fn quit_cancel_before_publication_ends_cancelled_with_no_file_or_staging() {
    let temp_dir = TempDir::new().unwrap();
    let target = temp_dir.path().join("cancel-before-publish.pdf");
    let (writer, writer_state) = HookWriter::new();
    let (gate, arrived, release) = Gate::new();
    writer_state.lock().unwrap().write_gate_after = Some(gate.clone());

    let results_at_quit = Arc::new(Mutex::new(Vec::new()));
    let jobs_at_quit = Arc::new(Mutex::new(Vec::new()));
    let cancelling_before_release = Arc::new(Mutex::new(false));
    let staging_existed_before_cancel = Arc::new(Mutex::new(false));

    let r_quit = results_at_quit.clone();
    let j_quit = jobs_at_quit.clone();
    let c_before = cancelling_before_release.clone();
    let s_existed = staging_existed_before_cancel.clone();
    let target_in_app = target.clone();
    let dir_path = temp_dir.path().to_path_buf();

    let control = run_app(move |cx, control| {
        let ext = init_production_shell(cx);
        set_pdf_writer(cx, writer);
        let __open_1 = open_shell_window(cx);
        cx.spawn(async move |cx| {
            let window = __open_1.await;

            let mut prompts = control.take_prompt_receiver();

            control.register_gate(gate);

            let (results, _done_rx) = cx.update(|cx| {
                start_export(
                    &ext,
                    window,
                    cx,
                    sample_document("CANCEL-BEFORE-PUBLISH"),
                    PrintOptions::default(),
                    PdfDestination::Path(target_in_app),
                )
            });

            let results_for_quit_hook = results.clone();
            control.on_platform_quit(move || {
                *r_quit.lock().unwrap() = results_for_quit_hook.lock().unwrap().clone();
            });
            cx.update(|cx| {
                cx.on_app_quit(move |cx| {
                    *j_quit.lock().unwrap() = background_jobs_snapshot(cx);
                    std::future::ready(())
                })
                .detach();
            });

            cx.spawn(async move |cx| {
                arrived.await.expect("export reached write_temp gate");
                *s_existed.lock().unwrap() = has_staging_dir(&dir_path);

                cx.update(|cx| yard_shell::dispatch_action(cx, &Quit));
                let prompt = next_prompt_with_timeout(&mut prompts, cx, PROMPT_TIMEOUT)
                    .await
                    .expect("quitting with a running export must ask the jobs prompt");
                assert_jobs_prompt(&prompt, 1);

                prompt.answer_label(CANCEL_AND_QUIT);
                yield_foreground(cx, 4).await;
                assert_eq!(
                    control.quit_calls(),
                    0,
                    "Cancel Jobs and Quit must wait until the export stops and cleans up"
                );
                let snap = cx.update(|cx| background_jobs_snapshot(cx));
                *c_before.lock().unwrap() = active_jobs(&snap).iter().any(|job| {
                    job.title.as_ref() == EXPORT_JOB_TITLE && job.state == JobState::Cancelling
                });

                release.release();
            })
            .detach();
        })
        .detach();
    });

    assert_eq!(
        control.recorded_prompts().len(),
        1,
        "quitting with a running export must ask the jobs prompt"
    );
    assert!(
        *staging_existed_before_cancel.lock().unwrap(),
        "staging folder must exist on disk while paused after write_temp"
    );
    assert!(
        *cancelling_before_release.lock().unwrap(),
        "Export PDF job must enter Cancelling after Cancel Jobs and Quit"
    );
    assert_eq!(
        control.quit_calls(),
        1,
        "app must quit once cancelled export finishes"
    );
    assert_eq!(
        *results_at_quit.lock().unwrap(),
        vec![PdfExportResult::Cancelled],
        "Cancelled must be delivered before the app quits"
    );
    assert_eq!(
        writer_state
            .lock()
            .unwrap()
            .commit_calls
            .load(Ordering::SeqCst),
        0,
        "commit_temp must never run when cancelled before publication"
    );
    assert!(!target.exists(), "no destination file may exist on cancel");
    assert!(
        dir_entries(temp_dir.path()).is_empty(),
        "no staging folder may remain after Cancel Jobs and Quit"
    );
    let quit_jobs = jobs_at_quit.lock().unwrap();
    assert!(active_jobs(&quit_jobs).is_empty());
    let finished = export_jobs(&quit_jobs);
    assert_eq!(finished.len(), 1);
    assert_eq!(finished[0].state, JobState::Cancelled);
}

#[test]
fn quit_cancel_after_publication_waits_and_delivers_saved_then_quits() {
    let temp_dir = TempDir::new().unwrap();
    let target = temp_dir.path().join("cancel-after-publish-saved.pdf");
    let options = PrintOptions::default();
    let doc = sample_document("CANCEL-AFTER-PUBLISH-SAVED");
    let expected_pages = layout(&doc, options).unwrap().page_count();

    let (writer, writer_state) = HookWriter::new();
    let (gate, arrived, release) = Gate::new();
    writer_state.lock().unwrap().commit_gate_before = Some(gate.clone());

    let results_at_quit = Arc::new(Mutex::new(Vec::new()));
    let jobs_at_quit = Arc::new(Mutex::new(Vec::new()));
    let r_quit = results_at_quit.clone();
    let j_quit = jobs_at_quit.clone();
    let target_in_app = target.clone();

    let control = run_app(move |cx, control| {
        let ext = init_production_shell(cx);
        set_pdf_writer(cx, writer);
        let __open_1 = open_shell_window(cx);
        cx.spawn(async move |cx| {
            let window = __open_1.await;

            let mut prompts = control.take_prompt_receiver();

            control.register_gate(gate);

            let (results, _done_rx) = cx.update(|cx| {
                start_export(
                    &ext,
                    window,
                    cx,
                    doc,
                    options,
                    PdfDestination::Path(target_in_app),
                )
            });

            let results_for_quit_hook = results.clone();
            control.on_platform_quit(move || {
                *r_quit.lock().unwrap() = results_for_quit_hook.lock().unwrap().clone();
            });
            cx.update(|cx| {
                cx.on_app_quit(move |cx| {
                    *j_quit.lock().unwrap() = background_jobs_snapshot(cx);
                    std::future::ready(())
                })
                .detach();
            });

            cx.spawn(async move |cx| {
                arrived
                    .await
                    .expect("export claimed publication and reached commit_temp");

                cx.update(|cx| yard_shell::dispatch_action(cx, &Quit));
                let prompt = next_prompt_with_timeout(&mut prompts, cx, PROMPT_TIMEOUT)
                    .await
                    .expect("quitting during publication must ask the jobs prompt");
                assert_jobs_prompt(&prompt, 1);

                prompt.answer_label(CANCEL_AND_QUIT);
                yield_foreground(cx, 4).await;
                assert_eq!(
                    control.quit_calls(),
                    0,
                    "Cancel Jobs and Quit must wait for an in-progress publication"
                );
                assert!(results.lock().unwrap().is_empty());

                release.release();
            })
            .detach();
        })
        .detach();
    });

    assert_eq!(
        control.recorded_prompts().len(),
        1,
        "quitting during publication must ask the jobs prompt"
    );
    assert_eq!(
        control.quit_calls(),
        1,
        "app must quit after publication completes and Saved is delivered"
    );
    assert_eq!(
        *results_at_quit.lock().unwrap(),
        vec![PdfExportResult::Saved {
            pages: expected_pages
        }],
        "real Saved result must be delivered before the app quits"
    );
    assert_eq!(
        writer_state
            .lock()
            .unwrap()
            .commit_calls
            .load(Ordering::SeqCst),
        1
    );
    assert_reopens_with_lopdf(&target, expected_pages, "CANCEL-AFTER-PUBLISH-SAVED");
    assert_eq!(
        dir_entries(temp_dir.path()),
        vec![target],
        "no staging folder may remain after publication"
    );
    let quit_jobs = jobs_at_quit.lock().unwrap();
    assert!(active_jobs(&quit_jobs).is_empty());
    let finished = export_jobs(&quit_jobs);
    assert_eq!(finished.len(), 1);
    assert_eq!(finished[0].state, JobState::Succeeded);
}

#[test]
fn quit_cancel_after_publication_waits_and_delivers_failed_then_quits() {
    let temp_dir = TempDir::new().unwrap();
    let target = temp_dir.path().join("cancel-after-publish-failed.pdf");
    let (writer, writer_state) = HookWriter::new();
    let (gate, arrived, release) = Gate::new();

    let results_at_quit = Arc::new(Mutex::new(Vec::new()));
    let jobs_at_quit = Arc::new(Mutex::new(Vec::new()));
    let r_quit = results_at_quit.clone();
    let j_quit = jobs_at_quit.clone();
    let target_in_app = target.clone();

    let control = run_app(move |cx, control| {
        let ext = init_production_shell(cx);
        set_pdf_writer(cx, writer);
        let __open_1 = open_shell_window(cx);
        cx.spawn(async move |cx| {
            let window = __open_1.await;

            let mut prompts = control.take_prompt_receiver();

            control.register_gate(gate.clone());
            {
                let mut state = writer_state.lock().unwrap();
                state.commit_gate_before = Some(gate);
                state.fail_commit = Some(PdfWriteError::Failed(PdfExportFailure::Move));
            }

            let (results, _done_rx) = cx.update(|cx| {
                start_export(
                    &ext,
                    window,
                    cx,
                    sample_document("CANCEL-AFTER-PUBLISH-FAILED"),
                    PrintOptions::default(),
                    PdfDestination::Path(target_in_app),
                )
            });

            let results_for_quit_hook = results.clone();
            control.on_platform_quit(move || {
                *r_quit.lock().unwrap() = results_for_quit_hook.lock().unwrap().clone();
            });
            cx.update(|cx| {
                cx.on_app_quit(move |cx| {
                    *j_quit.lock().unwrap() = background_jobs_snapshot(cx);
                    std::future::ready(())
                })
                .detach();
            });

            cx.spawn(async move |cx| {
                arrived
                    .await
                    .expect("export claimed publication and reached commit_temp");

                cx.update(|cx| yard_shell::dispatch_action(cx, &Quit));
                let prompt = next_prompt_with_timeout(&mut prompts, cx, PROMPT_TIMEOUT)
                    .await
                    .expect("quitting during publication must ask the jobs prompt");
                assert_jobs_prompt(&prompt, 1);

                prompt.answer_label(CANCEL_AND_QUIT);
                yield_foreground(cx, 4).await;
                assert_eq!(control.quit_calls(), 0);
                assert!(results.lock().unwrap().is_empty());

                release.release();
            })
            .detach();
        })
        .detach();
    });

    assert_eq!(
        control.recorded_prompts().len(),
        1,
        "quitting during publication must ask the jobs prompt"
    );
    assert_eq!(control.quit_calls(), 1);
    assert_eq!(
        *results_at_quit.lock().unwrap(),
        vec![PdfExportResult::Failed(PdfExportFailure::Move)],
        "once publishing began, cancel must wait and deliver the real Failed result, not Cancelled"
    );
    assert!(!target.exists());
    assert!(
        dir_entries(temp_dir.path()).is_empty(),
        "staging folder must be cleaned up after a failed publish"
    );
    let quit_jobs = jobs_at_quit.lock().unwrap();
    assert!(active_jobs(&quit_jobs).is_empty());
    let finished = export_jobs(&quit_jobs);
    assert_eq!(finished.len(), 1);
    assert_eq!(finished[0].state, JobState::Failed);
}

#[test]
fn quit_wait_and_quit_waits_for_saved_then_quits() {
    let temp_dir = TempDir::new().unwrap();
    let target = temp_dir.path().join("wait-and-quit.pdf");
    let options = PrintOptions::default();
    let doc = sample_document("WAIT-AND-QUIT-SAVED");
    let expected_pages = layout(&doc, options).unwrap().page_count();

    let (writer, writer_state) = HookWriter::new();
    let (gate, arrived, release) = Gate::new();

    let results_at_quit = Arc::new(Mutex::new(Vec::new()));
    let jobs_at_quit = Arc::new(Mutex::new(Vec::new()));
    let r_quit = results_at_quit.clone();
    let j_quit = jobs_at_quit.clone();
    let target_in_app = target.clone();

    let control = run_app(move |cx, control| {
        let ext = init_production_shell(cx);
        set_pdf_writer(cx, writer);
        let __open_1 = open_shell_window(cx);
        cx.spawn(async move |cx| {
            let window = __open_1.await;

            let mut prompts = control.take_prompt_receiver();

            control.register_gate(gate.clone());
            writer_state.lock().unwrap().write_gate_after = Some(gate);

            let (results, _done_rx) = cx.update(|cx| {
                start_export(
                    &ext,
                    window,
                    cx,
                    doc,
                    options,
                    PdfDestination::Path(target_in_app),
                )
            });

            let results_for_quit_hook = results.clone();
            control.on_platform_quit(move || {
                *r_quit.lock().unwrap() = results_for_quit_hook.lock().unwrap().clone();
            });
            cx.update(|cx| {
                cx.on_app_quit(move |cx| {
                    *j_quit.lock().unwrap() = background_jobs_snapshot(cx);
                    std::future::ready(())
                })
                .detach();
            });

            cx.spawn(async move |cx| {
                arrived.await.expect("export reached write_temp gate");

                cx.update(|cx| yard_shell::dispatch_action(cx, &Quit));
                let prompt = next_prompt_with_timeout(&mut prompts, cx, PROMPT_TIMEOUT)
                    .await
                    .expect("quitting with a running export must ask the jobs prompt");
                assert_jobs_prompt(&prompt, 1);

                prompt.answer_label(WAIT_AND_QUIT);
                yield_foreground(cx, 4).await;
                assert_eq!(
                    control.quit_calls(),
                    0,
                    "Wait and Quit must wait until the export completes"
                );
                let snap = cx.update(|cx| background_jobs_snapshot(cx));
                assert!(
                    active_jobs(&snap)
                        .iter()
                        .any(|job| job.title.as_ref() == EXPORT_JOB_TITLE
                            && job.state == JobState::Running),
                    "Wait and Quit must leave the export running"
                );

                release.release();
            })
            .detach();
        })
        .detach();
    });

    assert_eq!(
        control.recorded_prompts().len(),
        1,
        "quitting with a running export must ask the jobs prompt"
    );
    assert_eq!(control.quit_calls(), 1);
    assert_eq!(
        *results_at_quit.lock().unwrap(),
        vec![PdfExportResult::Saved {
            pages: expected_pages
        }],
        "Wait and Quit must deliver Saved before quitting"
    );
    assert_reopens_with_lopdf(&target, expected_pages, "WAIT-AND-QUIT-SAVED");
    assert_eq!(dir_entries(temp_dir.path()), vec![target]);
    let quit_jobs = jobs_at_quit.lock().unwrap();
    assert!(active_jobs(&quit_jobs).is_empty());
    let finished = export_jobs(&quit_jobs);
    assert_eq!(finished.len(), 1);
    assert_eq!(finished[0].state, JobState::Succeeded);
}

#[test]
fn new_export_refused_as_unavailable_while_export_quit_asks_and_allowed_after_keep_open() {
    let temp_dir = TempDir::new().unwrap();
    let first_target = temp_dir.path().join("first-running.pdf");
    let refused_path_target = temp_dir.path().join("refused-path.pdf");
    let refused_choose_target = temp_dir.path().join("refused-choose.pdf");
    let allowed_target = temp_dir.path().join("allowed-after-keep.pdf");
    let options = PrintOptions::default();

    let first_doc = sample_document("FIRST-EXPORT");
    let first_pages = layout(&first_doc, options).unwrap().page_count();
    let allowed_doc = sample_document("ALLOWED-AFTER-KEEP");
    let allowed_pages = layout(&allowed_doc, options).unwrap().page_count();

    let (writer, writer_state) = HookWriter::new();
    let (gate, arrived, release) = Gate::new();
    let chooser = ManualChooser::new(false);
    chooser.push(PdfChooserOutcome::Chosen(refused_choose_target.clone()));

    let refused_path_res = Arc::new(Mutex::new(Vec::new()));
    let refused_choose_res = Arc::new(Mutex::new(Vec::new()));
    let allowed_res = Arc::new(Mutex::new(Vec::new()));
    let first_res_out = Arc::new(Mutex::new(Vec::new()));

    let rp = refused_path_res.clone();
    let rc = refused_choose_res.clone();
    let ra = allowed_res.clone();
    let rf = first_res_out.clone();
    let f_target = first_target.clone();
    let rp_target = refused_path_target.clone();
    let a_target = allowed_target.clone();

    let control = run_app(move |cx, control| {
        let ext = init_production_shell(cx);
        set_pdf_writer(cx, writer);
        set_pdf_chooser(cx, Box::new(chooser));
        let __open_1 = open_shell_window(cx);
        cx.spawn(async move |cx| {
            let window = __open_1.await;

            let mut prompts = control.take_prompt_receiver();

            control.register_gate(gate.clone());
            writer_state.lock().unwrap().write_gate_after = Some(gate);

            let (_first_results, first_done) = cx.update(|cx| {
                start_export(
                    &ext,
                    window,
                    cx,
                    first_doc,
                    options,
                    PdfDestination::Path(f_target),
                )
            });

            cx.spawn(async move |cx| {
                arrived.await.expect("first export reached write_temp gate");
                cx.update(|cx| yard_shell::dispatch_action(cx, &Quit));

                let prompt = next_prompt_with_timeout(&mut prompts, cx, PROMPT_TIMEOUT)
                    .await
                    .expect("quitting with a running export must ask the jobs prompt");
                assert_jobs_prompt(&prompt, 1);

                // While quit asks about jobs, new exports must be refused as Unavailable.
                let (_, rx_path) = cx.update(|cx| {
                    start_export(
                        &ext,
                        window,
                        cx,
                        sample_document("REFUSED-PATH"),
                        options,
                        PdfDestination::Path(rp_target),
                    )
                });
                let res = rx_path.await.expect("refused path export delivered result");
                rp.lock().unwrap().push(res);

                let (_, rx_choose) = cx.update(|cx| {
                    start_export(
                        &ext,
                        window,
                        cx,
                        sample_document("REFUSED-CHOOSE"),
                        options,
                        PdfDestination::Choose,
                    )
                });
                let res = rx_choose
                    .await
                    .expect("refused choose export delivered result");
                rc.lock().unwrap().push(res);

                // Answer Keep Open -> exports are allowed again.
                prompt.answer_label(KEEP_OPEN);
                yield_foreground(cx, 4).await;
                release.release();

                let res = first_done.await.expect("first export finished");
                rf.lock().unwrap().push(res);

                let (_, rx_allowed) = cx.update(|cx| {
                    start_export(
                        &ext,
                        window,
                        cx,
                        allowed_doc,
                        options,
                        PdfDestination::Path(a_target),
                    )
                });
                let res = rx_allowed.await.expect("allowed export finished");
                ra.lock().unwrap().push(res);
                control.finish();
            })
            .detach();
        })
        .detach();
    });

    assert_eq!(
        control.recorded_prompts().len(),
        1,
        "quitting with a running export must ask the jobs prompt before refusing new exports"
    );
    assert_eq!(control.quit_calls(), 0, "Keep Open must not quit");
    assert_eq!(
        *refused_path_res.lock().unwrap(),
        vec![PdfExportResult::Unavailable],
        "new Path export while quit asks about jobs must be refused as Unavailable"
    );
    assert_eq!(
        *refused_choose_res.lock().unwrap(),
        vec![PdfExportResult::Unavailable],
        "new Choose export while quit asks about jobs must be refused as Unavailable"
    );
    assert!(!refused_path_target.exists());
    assert!(!refused_choose_target.exists());
    assert_eq!(
        *first_res_out.lock().unwrap(),
        vec![PdfExportResult::Saved { pages: first_pages }]
    );
    assert_eq!(
        *allowed_res.lock().unwrap(),
        vec![PdfExportResult::Saved {
            pages: allowed_pages
        }]
    );
    assert_reopens_with_lopdf(&allowed_target, allowed_pages, "ALLOWED-AFTER-KEEP");
}

#[gpui::test]
fn new_export_refused_while_other_job_quit_prompt_is_open_and_allowed_after_keep_open(
    cx: &mut TestAppContext,
) {
    let ext = cx.update(|app| {
        yard_settings::init(app);
        yard_i18n::init(app);
        yard_i18n::set_system_locale_for_tests(app, Some("en"));
        yard_ui::init(app);
        yard_shell::bind_default_keys(app);
        yard_shell::handle_quit(app);
        install_background_jobs_status(app);
        Extension::new(app, "notes").unwrap()
    });
    let window: WindowHandle<Shell> = {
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
    AnyWindowHandle::from(window)
        .update(cx, |_, window, app| {
            window.activate_window();
            window.draw(app).clear(app);
        })
        .unwrap();
    cx.run_until_parked();

    let temp_dir = TempDir::new().unwrap();
    let refused_path = temp_dir.path().join("refused-during-job-quit.pdf");
    let refused_chosen = temp_dir.path().join("refused-chosen-during-job-quit.pdf");
    let allowed_path = temp_dir.path().join("allowed-after-job-keep-open.pdf");
    let options = PrintOptions::default();

    let chooser = ManualChooser::new(false);
    chooser.push(PdfChooserOutcome::Chosen(refused_chosen.clone()));
    cx.update(|app| set_pdf_chooser(app, Box::new(chooser)));

    let (finish_held, gate) = oneshot::channel();
    let _held = cx.update(|app| {
        ext.start_job(app, JobSpec::new("held", "Held job"), |_| async {
            gate.await.unwrap();
            JobResult::Ok(())
        })
        .unwrap()
    });

    cx.update(|app| yard_shell::dispatch_action(app, &Quit));
    cx.run_until_parked();
    assert_eq!(cx.pending_prompt().unwrap().0, JOBS_PROMPT_TITLE);

    let run_export = |cx: &mut TestAppContext,
                      doc: yard_ui::print_layout::PrintDocument,
                      dest: PdfDestination| {
        let results = Rc::new(RefCell::new(Vec::new()));
        let sink = results.clone();
        AnyWindowHandle::from(window)
            .update(cx, |_, window, app| {
                ext.export_pdf(doc, options, dest, window, app, move |res, _| {
                    sink.borrow_mut().push(res);
                });
            })
            .unwrap();
        cx.run_until_parked();
        results.borrow().clone()
    };

    assert_eq!(
        run_export(
            cx,
            sample_document("REFUSED-BY-HELD-JOB-QUIT"),
            PdfDestination::Path(refused_path.clone()),
        ),
        vec![PdfExportResult::Unavailable],
        "Path export must be refused as Unavailable while quit asks about another job"
    );
    assert_eq!(
        run_export(
            cx,
            sample_document("REFUSED-CHOOSE-BY-HELD-JOB-QUIT"),
            PdfDestination::Choose,
        ),
        vec![PdfExportResult::Unavailable],
        "Choose export must be refused as Unavailable while quit asks about another job"
    );
    assert!(!refused_path.exists());
    assert!(!refused_chosen.exists());

    cx.simulate_prompt_answer(KEEP_OPEN);
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());

    let allowed_doc = sample_document("ALLOWED-AFTER-JOB-KEEP-OPEN");
    let expected_pages = layout(&allowed_doc, options).unwrap().page_count();
    assert_eq!(
        run_export(cx, allowed_doc, PdfDestination::Path(allowed_path.clone())),
        vec![PdfExportResult::Saved {
            pages: expected_pages
        }],
        "exports must be allowed again after Keep Open"
    );
    assert_reopens_with_lopdf(&allowed_path, expected_pages, "ALLOWED-AFTER-JOB-KEEP-OPEN");

    finish_held.send(()).unwrap();
    cx.run_until_parked();
}

#[test]
fn last_window_close_with_export_matches_quit_when_it_would_end_app() {
    let options = PrintOptions::default();

    // 1. LastWindowPolicy::Quit + Keep Open
    {
        let temp_dir = TempDir::new().unwrap();
        let target = temp_dir.path().join("last-window-keep-open.pdf");
        let doc = sample_document("LAST-WINDOW-KEEP-OPEN");
        let expected_pages = layout(&doc, options).unwrap().page_count();
        let (writer, writer_state) = HookWriter::new();
        let (gate, arrived, release) = Gate::new();
        let results_out = Arc::new(Mutex::new(Vec::new()));
        let window_stayed_open = Arc::new(Mutex::new(false));
        let r_out = results_out.clone();
        let w_open = window_stayed_open.clone();
        let target_in_app = target.clone();

        let control = run_app(move |cx, control| {
            let ext = init_production_shell(cx);
            set_last_window_policy(cx, LastWindowPolicy::Quit);
            set_pdf_writer(cx, writer);
            let __open_1 = open_shell_window(cx);
            cx.spawn(async move |cx| {
                let window = __open_1.await;

                let mut prompts = control.take_prompt_receiver();

                control.register_gate(gate.clone());
                writer_state.lock().unwrap().write_gate_after = Some(gate);
                let (_res, done_rx) = cx.update(|cx| {
                    start_export(
                        &ext,
                        window,
                        cx,
                        doc,
                        options,
                        PdfDestination::Path(target_in_app),
                    )
                });

                cx.spawn(async move |cx| {
                    arrived.await.expect("export reached write gate");
                    assert!(!control.simulate_close(window.into()));

                    let prompt = next_prompt_with_timeout(&mut prompts, cx, PROMPT_TIMEOUT)
                        .await
                        .expect("closing last window with Quit policy must ask the jobs prompt");
                    assert_jobs_prompt(&prompt, 1);
                    prompt.answer_label(KEEP_OPEN);
                    yield_foreground(cx, 5).await;

                    *w_open.lock().unwrap() =
                        cx.update(|cx| cx.windows() == vec![AnyWindowHandle::from(window)]);
                    release.release();
                    let res = done_rx.await.expect("export finished");
                    r_out.lock().unwrap().push(res);
                    yield_foreground(cx, 3).await;
                    control.finish();
                })
                .detach();
            })
            .detach();
        });

        assert_eq!(
            control.recorded_prompts().len(),
            1,
            "closing the last window with Quit policy must ask the jobs prompt"
        );
        assert_eq!(control.quit_calls(), 0, "Keep Open must not quit");
        assert!(*window_stayed_open.lock().unwrap());
        assert_eq!(
            *results_out.lock().unwrap(),
            vec![PdfExportResult::Saved {
                pages: expected_pages
            }]
        );
        assert_reopens_with_lopdf(&target, expected_pages, "LAST-WINDOW-KEEP-OPEN");
    }

    // 2. LastWindowPolicy::Quit + Cancel Jobs and Quit (before publication)
    {
        let temp_dir = TempDir::new().unwrap();
        let target = temp_dir.path().join("last-window-cancel-before.pdf");
        let (writer, writer_state) = HookWriter::new();
        let (gate, arrived, release) = Gate::new();
        let results_at_quit = Arc::new(Mutex::new(Vec::new()));
        let r_quit = results_at_quit.clone();
        let target_in_app = target.clone();

        let control = run_app(move |cx, control| {
            let ext = init_production_shell(cx);
            set_last_window_policy(cx, LastWindowPolicy::Quit);
            set_pdf_writer(cx, writer);
            let __open_1 = open_shell_window(cx);
            cx.spawn(async move |cx| {
                let window = __open_1.await;

                let mut prompts = control.take_prompt_receiver();

                control.register_gate(gate.clone());
                writer_state.lock().unwrap().write_gate_after = Some(gate);
                let (results, _done_rx) = cx.update(|cx| {
                    start_export(
                        &ext,
                        window,
                        cx,
                        sample_document("LAST-WINDOW-CANCEL-BEFORE"),
                        options,
                        PdfDestination::Path(target_in_app),
                    )
                });
                let results_for_hook = results.clone();
                control.on_platform_quit(move || {
                    *r_quit.lock().unwrap() = results_for_hook.lock().unwrap().clone();
                });

                cx.spawn(async move |cx| {
                    arrived.await.expect("export reached write gate");
                    assert!(!control.simulate_close(window.into()));

                    let prompt = next_prompt_with_timeout(&mut prompts, cx, PROMPT_TIMEOUT)
                        .await
                        .expect("closing last window with Quit policy must ask the jobs prompt");
                    assert_jobs_prompt(&prompt, 1);
                    prompt.answer_label(CANCEL_AND_QUIT);
                    yield_foreground(cx, 4).await;
                    assert_eq!(control.quit_calls(), 0);
                    release.release();
                })
                .detach();
            })
            .detach();
        });

        assert_eq!(
            control.recorded_prompts().len(),
            1,
            "closing the last window with Quit policy must ask the jobs prompt"
        );
        assert_eq!(control.quit_calls(), 1);
        assert_eq!(
            *results_at_quit.lock().unwrap(),
            vec![PdfExportResult::Cancelled]
        );
        assert!(!target.exists());
        assert!(dir_entries(temp_dir.path()).is_empty());
    }

    // 3. LastWindowPolicy::Quit + Cancel Jobs and Quit (after publication began)
    {
        let temp_dir = TempDir::new().unwrap();
        let target = temp_dir.path().join("last-window-cancel-after.pdf");
        let doc = sample_document("LAST-WINDOW-CANCEL-AFTER");
        let expected_pages = layout(&doc, options).unwrap().page_count();
        let (writer, writer_state) = HookWriter::new();
        let (gate, arrived, release) = Gate::new();
        let results_at_quit = Arc::new(Mutex::new(Vec::new()));
        let r_quit = results_at_quit.clone();
        let target_in_app = target.clone();

        let control = run_app(move |cx, control| {
            let ext = init_production_shell(cx);
            set_last_window_policy(cx, LastWindowPolicy::Quit);
            set_pdf_writer(cx, writer);
            let __open_1 = open_shell_window(cx);
            cx.spawn(async move |cx| {
                let window = __open_1.await;

                let mut prompts = control.take_prompt_receiver();

                control.register_gate(gate.clone());
                writer_state.lock().unwrap().commit_gate_before = Some(gate);
                let (results, _done_rx) = cx.update(|cx| {
                    start_export(
                        &ext,
                        window,
                        cx,
                        doc,
                        options,
                        PdfDestination::Path(target_in_app),
                    )
                });
                let results_for_hook = results.clone();
                control.on_platform_quit(move || {
                    *r_quit.lock().unwrap() = results_for_hook.lock().unwrap().clone();
                });

                cx.spawn(async move |cx| {
                    arrived.await.expect("export reached commit gate");
                    assert!(!control.simulate_close(window.into()));

                    let prompt = next_prompt_with_timeout(&mut prompts, cx, PROMPT_TIMEOUT)
                        .await
                        .expect("closing last window during publish must ask the jobs prompt");
                    assert_jobs_prompt(&prompt, 1);
                    prompt.answer_label(CANCEL_AND_QUIT);
                    yield_foreground(cx, 4).await;
                    assert_eq!(control.quit_calls(), 0);
                    release.release();
                })
                .detach();
            })
            .detach();
        });

        assert_eq!(
            control.recorded_prompts().len(),
            1,
            "closing the last window during publish must ask the jobs prompt"
        );
        assert_eq!(control.quit_calls(), 1);
        assert_eq!(
            *results_at_quit.lock().unwrap(),
            vec![PdfExportResult::Saved {
                pages: expected_pages
            }]
        );
        assert_reopens_with_lopdf(&target, expected_pages, "LAST-WINDOW-CANCEL-AFTER");
        assert_eq!(dir_entries(temp_dir.path()), vec![target]);
    }

    // 4. LastWindowPolicy::Quit + Wait and Quit
    {
        let temp_dir = TempDir::new().unwrap();
        let target = temp_dir.path().join("last-window-wait.pdf");
        let doc = sample_document("LAST-WINDOW-WAIT");
        let expected_pages = layout(&doc, options).unwrap().page_count();
        let (writer, writer_state) = HookWriter::new();
        let (gate, arrived, release) = Gate::new();
        let results_at_quit = Arc::new(Mutex::new(Vec::new()));
        let window_open_while_waiting = Arc::new(Mutex::new(false));
        let r_quit = results_at_quit.clone();
        let w_open = window_open_while_waiting.clone();
        let target_in_app = target.clone();

        let control = run_app(move |cx, control| {
            let ext = init_production_shell(cx);
            set_last_window_policy(cx, LastWindowPolicy::Quit);
            set_pdf_writer(cx, writer);
            let __open_1 = open_shell_window(cx);
            cx.spawn(async move |cx| {
                let window = __open_1.await;

                let mut prompts = control.take_prompt_receiver();

                control.register_gate(gate.clone());
                writer_state.lock().unwrap().write_gate_after = Some(gate);
                let (results, _done_rx) = cx.update(|cx| {
                    start_export(
                        &ext,
                        window,
                        cx,
                        doc,
                        options,
                        PdfDestination::Path(target_in_app),
                    )
                });
                let results_for_hook = results.clone();
                control.on_platform_quit(move || {
                    *r_quit.lock().unwrap() = results_for_hook.lock().unwrap().clone();
                });

                cx.spawn(async move |cx| {
                    arrived.await.expect("export reached write gate");
                    assert!(!control.simulate_close(window.into()));

                    let prompt = next_prompt_with_timeout(&mut prompts, cx, PROMPT_TIMEOUT)
                        .await
                        .expect("closing last window with Quit policy must ask the jobs prompt");
                    assert_jobs_prompt(&prompt, 1);
                    prompt.answer_label(WAIT_AND_QUIT);
                    yield_foreground(cx, 4).await;
                    assert_eq!(control.quit_calls(), 0);
                    *w_open.lock().unwrap() =
                        cx.update(|cx| cx.windows() == vec![AnyWindowHandle::from(window)]);
                    release.release();
                })
                .detach();
            })
            .detach();
        });

        assert_eq!(
            control.recorded_prompts().len(),
            1,
            "closing the last window with Quit policy must ask the jobs prompt"
        );
        assert!(*window_open_while_waiting.lock().unwrap());
        assert_eq!(control.quit_calls(), 1);
        assert_eq!(
            *results_at_quit.lock().unwrap(),
            vec![PdfExportResult::Saved {
                pages: expected_pages
            }]
        );
        assert_reopens_with_lopdf(&target, expected_pages, "LAST-WINDOW-WAIT");
        assert_eq!(dir_entries(temp_dir.path()), vec![target]);
    }

    // 5. Closing would NOT end the application: KeepAlive, keep_alive=true, and
    //    closing the non-exporting window when two windows are open.
    for (policy, keep_alive) in [
        (LastWindowPolicy::KeepAlive, false),
        (LastWindowPolicy::Quit, true),
    ] {
        let temp_dir = TempDir::new().unwrap();
        let target = temp_dir.path().join("stay-alive.pdf");
        let (writer, writer_state) = HookWriter::new();
        let (gate, arrived, release) = Gate::new();
        let windows_after_close = Arc::new(Mutex::new(usize::MAX));
        let w_after = windows_after_close.clone();

        let control = run_app(move |cx, control| {
            let ext = init_production_shell(cx);
            set_last_window_policy(cx, policy);
            ext.set_keep_alive(keep_alive, cx);
            set_pdf_writer(cx, writer);
            let __open_1 = open_shell_window(cx);
            cx.spawn(async move |cx| {
                let window = __open_1.await;

                control.register_gate(gate.clone());
                writer_state.lock().unwrap().write_gate_after = Some(gate);
                let (_res, done_rx) = cx.update(|cx| {
                    start_export(
                        &ext,
                        window,
                        cx,
                        sample_document("STAY-ALIVE"),
                        options,
                        PdfDestination::Path(target),
                    )
                });

                cx.spawn(async move |cx| {
                    arrived.await.expect("export reached write gate");
                    assert!(!control.simulate_close(window.into()));
                    yield_foreground(cx, 5).await;
                    *w_after.lock().unwrap() = cx.update(|cx| cx.windows().len());
                    release.release();
                    let _ = done_rx.await;
                    yield_foreground(cx, 3).await;
                    control.finish();
                })
                .detach();
            })
            .detach();
        });

        assert!(
            control.recorded_prompts().is_empty(),
            "last-window close must not prompt when policy={policy:?}, keep_alive={keep_alive}"
        );
        assert_eq!(control.quit_calls(), 0);
        assert_eq!(*windows_after_close.lock().unwrap(), 0);
    }

    // Closing one of two windows does not prompt and leaves the other window's export running.
    {
        let temp_dir = TempDir::new().unwrap();
        let target = temp_dir.path().join("two-windows.pdf");
        let doc = sample_document("TWO-WINDOWS-EXPORT");
        let expected_pages = layout(&doc, options).unwrap().page_count();
        let (writer, writer_state) = HookWriter::new();
        let (gate, arrived, release) = Gate::new();
        let results_out = Arc::new(Mutex::new(Vec::new()));
        let r_out = results_out.clone();
        let target_in_app = target.clone();

        let control = run_app(move |cx, control| {
            let ext = init_production_shell(cx);
            set_last_window_policy(cx, LastWindowPolicy::Quit);
            set_pdf_writer(cx, writer);
            let __open_1 = open_shell_window(cx);
            let __open_2 = open_shell_window(cx);
            cx.spawn(async move |cx| {
                let exporting = __open_1.await;
                let other = __open_2.await;

                control.register_gate(gate.clone());
                writer_state.lock().unwrap().write_gate_after = Some(gate);
                let (_res, done_rx) = cx.update(|cx| {
                    start_export(
                        &ext,
                        exporting,
                        cx,
                        doc,
                        options,
                        PdfDestination::Path(target_in_app),
                    )
                });

                cx.spawn(async move |cx| {
                    arrived.await.expect("export reached write gate");
                    assert!(!control.simulate_close(other.into()));
                    yield_foreground(cx, 5).await;
                    assert_eq!(
                        cx.update(|cx| cx.windows()),
                        vec![AnyWindowHandle::from(exporting)]
                    );
                    release.release();
                    let res = done_rx.await.expect("export finished");
                    r_out.lock().unwrap().push(res);
                    yield_foreground(cx, 3).await;
                    control.finish();
                })
                .detach();
            })
            .detach();
        });

        assert!(control.recorded_prompts().is_empty());
        assert_eq!(control.quit_calls(), 0);
        assert_eq!(
            *results_out.lock().unwrap(),
            vec![PdfExportResult::Saved {
                pages: expected_pages
            }]
        );
        assert_reopens_with_lopdf(&target, expected_pages, "TWO-WINDOWS-EXPORT");
    }
}

#[test]
fn print_is_unchanged_and_settles_cancelled_at_quit() {
    let (seam, print_started) = ManualPrintSeam::new();
    let print_results = Arc::new(Mutex::new(Vec::new()));
    let jobs_during_print = Arc::new(Mutex::new(Vec::new()));

    let p_res = print_results.clone();
    let j_during = jobs_during_print.clone();
    let seam_in_app = seam.clone();

    let control = run_app(move |cx, control| {
        let ext = init_production_shell(cx);
        set_print_system(cx, PrintSystem::MacOs);
        set_print_seam(cx, PrintBackend::PdfKit, seam_in_app.clone());
        let __open_1 = open_shell_window(cx);
        cx.spawn(async move |cx| {
            let window = __open_1.await;

            let sink = p_res.clone();
            AnyWindowHandle::from(window)
                .update(cx, |_, window, cx| {
                    ext.print(
                        sample_document("PRINT-AT-QUIT"),
                        PrintOptions::default(),
                        window,
                        cx,
                        move |res, _| {
                            sink.lock().unwrap().push(res);
                        },
                    );
                })
                .unwrap();

            cx.spawn(async move |cx| {
                print_started.await.expect("print reached manual seam");
                yield_foreground(cx, 2).await;
                *j_during.lock().unwrap() = cx.update(|cx| background_jobs_snapshot(cx));
                cx.update(|cx| yard_shell::dispatch_action(cx, &Quit));
                yield_foreground(cx, 6).await;
                control.finish();
            })
            .detach();
        })
        .detach();
    });

    // Late answer from the print system after quit must not deliver a second result.
    if let Some(pending) = seam.take_pending() {
        let _ = pending.send(PrintOutcome::HandedOff);
    }

    assert!(
        jobs_during_print.lock().unwrap().is_empty(),
        "an open print must NOT appear as a background job"
    );
    assert!(
        control.recorded_prompts().is_empty(),
        "quitting with an open print must NOT show the jobs prompt"
    );
    assert_eq!(control.quit_calls(), 1);
    assert_eq!(
        *print_results.lock().unwrap(),
        vec![PrintResult::Cancelled],
        "an open print must still settle as Cancelled once at quit"
    );
}
