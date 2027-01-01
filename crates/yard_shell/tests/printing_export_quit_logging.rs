//! Lifecycle trace, diagnostic log, and privacy tests for PDF exports as
//! background jobs and exports at quit.
//!
//! # Logging contract
//! - `docs/src/development/prompt-and-close-guard.md` ("Logging"):
//!   Export emits the background jobs engine's groups (`job-submit`, `job-run`,
//!   `job-cancel`, `job-quit-check`) with no path, folder name, or file name.
//! - `docs/src/development/background-jobs.md` ("Logging"):
//!   - `job-submit{extension, operation, result}` (`INFO`; `"queued"` or `"quitting"` with `INFO` `"refused"`)
//!   - `job-run{extension, operation, job}` (`INFO`; ends with `DEBUG` `result`)
//!   - `job-cancel{job, state}` (`INFO`)
//!   - `job-quit-check{jobs, answer}` (`INFO`; ends with `DEBUG` `outcome`)
//!   - No job title, file name, folder name, path, or document text in any line.

#[path = "support/export_quit_platform.rs"]
mod platform;

use futures::channel::oneshot;
use gpui::{AnyWindowHandle, TestAppContext, WindowHandle};
use platform::{
    CANCEL_AND_QUIT, EXPORT_JOB_TITLE, Gate, HookWriter, JOBS_PROMPT_TITLE, KEEP_OPEN,
    ManualChooser, WAIT_AND_QUIT, init_production_shell, next_prompt_with_timeout,
    open_shell_window, run_app, start_export, yield_foreground,
};
use std::{cell::RefCell, fs, rc::Rc, time::Duration};
use tempfile::TempDir;
use tracing::Level;
use yard_log_capture::{Trace, TraceGroup, TraceLine, group_and_descendants};
use yard_shell::{
    Extension, JobResult, JobSpec, PdfDestination, PdfExportResult, Quit, Shell,
    install_background_jobs_status, set_pdf_chooser, set_pdf_writer,
};
use yard_ui::{
    RichText,
    print_layout::{PrintDocument, PrintOptions, layout},
};

yard_log_capture::install_before_main!();

const PROMPT_TIMEOUT: Duration = Duration::from_millis(500);

const CANARY_FOLDER: &str = "canary-export-quit-vault-a91c";
const CANARY_FILE_SAVED: &str = "canary-quit-saved-11a1.pdf";
const CANARY_FILE_REFUSED: &str = "canary-quit-refused-22b2.pdf";
const CANARY_FILE_DIALOG: &str = "canary-quit-dialog-33c3.pdf";
const CANARY_FILE_WAIT: &str = "canary-quit-wait-44d4.pdf";
const CANARY_FILE_CANCEL_BEFORE: &str = "canary-quit-cancel-before-55e5.pdf";
const CANARY_FILE_CANCEL_AFTER: &str = "canary-quit-cancel-after-66f6.pdf";
const CANARY_BODY: &str = "canaryexportquitbody77g7";

const STATIC_CANARIES: &[&str] = &[
    ".yard-pdf-",
    CANARY_FOLDER,
    CANARY_FILE_SAVED,
    CANARY_FILE_REFUSED,
    CANARY_FILE_DIALOG,
    CANARY_FILE_WAIT,
    CANARY_FILE_CANCEL_BEFORE,
    CANARY_FILE_CANCEL_AFTER,
    "canary-quit-saved-11a1",
    "canary-quit-refused-22b2",
    "canary-quit-dialog-33c3",
    "canary-quit-wait-44d4",
    "canary-quit-cancel-before-55e5",
    "canary-quit-cancel-after-66f6",
    CANARY_BODY,
    EXPORT_JOB_TITLE,
];

fn field<'a>(
    fields: &'a std::collections::BTreeMap<String, String>,
    name: &str,
) -> Option<&'a str> {
    fields.get(name).map(|v| v.trim_matches('"'))
}

struct CaptureResult {
    groups: Vec<TraceGroup>,
    lines: Vec<TraceLine>,
    records: Vec<yard_log_capture::DiagnosticRecord>,
}

impl CaptureResult {
    fn from_trace(trace: &Trace) -> Self {
        Self {
            groups: trace.groups(),
            lines: trace.lines(),
            records: trace.records(),
        }
    }

    fn groups(&self, name: &str) -> Vec<&TraceGroup> {
        self.groups
            .iter()
            .filter(|span| span.target.starts_with("yard_shell") && span.name == name)
            .collect()
    }

    fn events_in(&self, span: &TraceGroup) -> Vec<&TraceLine> {
        let ids = group_and_descendants(&self.groups, span.id);
        self.lines
            .iter()
            .filter(|event| event.group.is_some_and(|id| ids.contains(&id)))
            .collect()
    }

    fn assert_no_warns_or_errors(&self) {
        let bad_events: Vec<_> = self
            .lines
            .iter()
            .filter(|event| {
                event.target.starts_with("yard_")
                    && matches!(event.level, Level::WARN | Level::ERROR)
            })
            .collect();
        assert!(
            bad_events.is_empty(),
            "unexpected WARN/ERROR tracing events: {bad_events:#?}"
        );
        let bad_diagnostics: Vec<_> = self
            .records
            .iter()
            .filter(|record| {
                record.target.starts_with("yard_")
                    && matches!(record.level, log::Level::Warn | log::Level::Error)
            })
            .collect();
        assert!(
            bad_diagnostics.is_empty(),
            "unexpected WARN/ERROR diagnostic records: {bad_diagnostics:#?}"
        );
    }

    fn assert_privacy(&self, extra_canaries: &[String]) {
        let mut canaries: Vec<&str> = STATIC_CANARIES.to_vec();
        for extra in extra_canaries {
            if !extra.is_empty() {
                canaries.push(extra.as_str());
            }
        }
        for span in &self.groups {
            let rendered = format!("{} {} {:?}", span.target, span.name, span.fields);
            for canary in &canaries {
                assert!(
                    !rendered.contains(canary),
                    "tracing span leaked {canary:?}: {rendered}"
                );
            }
        }
        for event in &self.lines {
            let rendered = format!("{} {} {:?}", event.target, event.message, event.fields);
            for canary in &canaries {
                assert!(
                    !rendered.contains(canary),
                    "tracing event leaked {canary:?}: {rendered}"
                );
            }
        }
        for record in &self.records {
            let rendered = format!("{:?} {} {}", record.level, record.target, record.message);
            for canary in &canaries {
                assert!(
                    !rendered.contains(canary),
                    "diagnostic log leaked {canary:?}: {rendered}"
                );
            }
        }
    }
}

fn capture_all_threads<R>(run: impl FnOnce() -> R) -> (R, CaptureResult) {
    yard_log_capture::capture_logs_on_all_threads(|trace| {
        let output = run();
        (output, CaptureResult::from_trace(trace))
    })
}

fn canary_document(tag: &str) -> PrintDocument {
    let rich = RichText::new()
        .bold(format!("{CANARY_BODY}-{tag}"))
        .text(format!("\n{CANARY_BODY} line for export logging.\n"));
    PrintDocument::from_rich_text(&rich)
}

fn assert_export_job_submit(span: &TraceGroup, expected_result: &str) {
    assert_eq!(span.level, Level::INFO, "{span:#?}");
    assert_eq!(span.fields.len(), 3, "{span:#?}");
    let ext = field(&span.fields, "extension").unwrap_or("");
    assert!(
        ext == "notes" || ext == "yard",
        "unexpected export job extension {ext:?}: {span:#?}"
    );
    let op = field(&span.fields, "operation").unwrap_or("");
    assert!(
        op.contains("export"),
        "export job operation must name export, got {op:?}: {span:#?}"
    );
    assert_eq!(
        field(&span.fields, "result"),
        Some(expected_result),
        "{span:#?}"
    );
}

fn assert_export_job_run(
    capture: &CaptureResult,
    span: &TraceGroup,
    expected_result: &str,
) -> String {
    assert_eq!(span.level, Level::INFO, "{span:#?}");
    assert_eq!(span.fields.len(), 3, "{span:#?}");
    let ext = field(&span.fields, "extension").unwrap_or("");
    assert!(
        ext == "notes" || ext == "yard",
        "unexpected export job extension {ext:?}: {span:#?}"
    );
    let op = field(&span.fields, "operation").unwrap_or("");
    assert!(
        op.contains("export"),
        "export job-run operation must name export, got {op:?}: {span:#?}"
    );
    let job_id = field(&span.fields, "job")
        .expect("job-run must carry numeric job id")
        .to_owned();
    job_id
        .parse::<u64>()
        .expect("job-run `job` field must be numeric");

    let results: Vec<_> = capture
        .events_in(span)
        .into_iter()
        .filter(|event| event.fields.contains_key("result"))
        .collect();
    assert_eq!(
        results.len(),
        1,
        "job-run must end with one result: {results:#?}"
    );
    assert_eq!(results[0].level, Level::DEBUG);
    assert_eq!(
        field(&results[0].fields, "result"),
        Some(expected_result),
        "{results:#?}"
    );
    job_id
}

fn assert_quit_check(
    capture: &CaptureResult,
    span: &TraceGroup,
    expected_answer: &str,
    expected_outcome: &str,
) {
    assert_eq!(span.level, Level::INFO, "{span:#?}");
    assert_eq!(span.fields.len(), 2, "{span:#?}");
    assert_eq!(field(&span.fields, "jobs"), Some("1"));
    assert_eq!(
        field(&span.fields, "answer"),
        Some(expected_answer),
        "{span:#?}"
    );
    let outcomes: Vec<_> = capture
        .events_in(span)
        .into_iter()
        .filter(|event| event.fields.contains_key("outcome"))
        .collect();
    assert_eq!(outcomes.len(), 1, "{outcomes:#?}");
    assert_eq!(outcomes[0].level, Level::DEBUG);
    assert_eq!(
        field(&outcomes[0].fields, "outcome"),
        Some(expected_outcome)
    );
}

#[gpui::test]
fn export_job_logging_for_saved_refused_and_save_dialog_without_paths(cx: &mut TestAppContext) {
    let temp_dir = TempDir::new().unwrap();
    let canary_dir = temp_dir.path().join(CANARY_FOLDER);
    fs::create_dir_all(&canary_dir).unwrap();
    let saved_path = canary_dir.join(CANARY_FILE_SAVED);
    let refused_path = canary_dir.join(CANARY_FILE_REFUSED);
    let dialog_path = canary_dir.join(CANARY_FILE_DIALOG);
    let extra_canaries = vec![
        canary_dir.to_string_lossy().into_owned(),
        saved_path.to_string_lossy().into_owned(),
        refused_path.to_string_lossy().into_owned(),
        dialog_path.to_string_lossy().into_owned(),
    ];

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

    let options = PrintOptions::default();

    // 1. Successful Path export logs job-submit + job-run + pdf-export without paths.
    let saved_doc = canary_document("saved");
    let saved_pages = layout(&saved_doc, options).unwrap().page_count();
    let (saved_results, saved_capture) = capture_all_threads(|| {
        let results = Rc::new(RefCell::new(Vec::new()));
        let sink = results.clone();
        AnyWindowHandle::from(window)
            .update(cx, |_, window, app| {
                ext.export_pdf(
                    saved_doc,
                    options,
                    PdfDestination::Path(saved_path.clone()),
                    window,
                    app,
                    move |res, _| sink.borrow_mut().push(res),
                );
            })
            .unwrap();
        cx.run_until_parked();
        results.borrow().clone()
    });
    assert_eq!(
        saved_results,
        vec![PdfExportResult::Saved { pages: saved_pages }]
    );

    let submits = saved_capture.groups("job-submit");
    assert_eq!(
        submits.len(),
        1,
        "export must emit one job-submit: {submits:#?}"
    );
    assert_export_job_submit(submits[0], "queued");
    let runs = saved_capture.groups("job-run");
    assert_eq!(runs.len(), 1, "export must emit one job-run: {runs:#?}");
    assert_export_job_run(&saved_capture, runs[0], "succeeded");
    assert_eq!(saved_capture.groups("pdf-export").len(), 1);
    saved_capture.assert_no_warns_or_errors();
    saved_capture.assert_privacy(&extra_canaries);

    // 2. Export refused while quit asks about jobs logs job-submit{result=quitting}
    //    with INFO "refused" and no job-run.
    let (refused_results, refused_capture) = capture_all_threads(|| {
        let (finish_held, gate) = oneshot::channel();
        let _held = cx.update(|app| {
            ext.start_job(app, JobSpec::new("hold-logging", "Held"), |_| async {
                gate.await.unwrap();
                JobResult::Ok(())
            })
            .unwrap()
        });
        cx.update(|app| yard_shell::dispatch_action(app, &Quit));
        cx.run_until_parked();
        assert_eq!(cx.pending_prompt().unwrap().0, JOBS_PROMPT_TITLE);

        let results = Rc::new(RefCell::new(Vec::new()));
        let sink = results.clone();
        AnyWindowHandle::from(window)
            .update(cx, |_, window, app| {
                ext.export_pdf(
                    canary_document("refused"),
                    options,
                    PdfDestination::Path(refused_path.clone()),
                    window,
                    app,
                    move |res, _| sink.borrow_mut().push(res),
                );
            })
            .unwrap();
        cx.run_until_parked();

        cx.simulate_prompt_answer(KEEP_OPEN);
        cx.run_until_parked();
        finish_held.send(()).unwrap();
        cx.run_until_parked();
        results.borrow().clone()
    });
    assert_eq!(refused_results, vec![PdfExportResult::Unavailable]);

    let export_submits: Vec<_> = refused_capture
        .groups("job-submit")
        .into_iter()
        .filter(|span| {
            span.fields
                .get("operation")
                .is_some_and(|op| op.contains("export"))
        })
        .collect();
    assert_eq!(
        export_submits.len(),
        1,
        "refused export during quit must log one export job-submit: {export_submits:#?}"
    );
    assert_export_job_submit(export_submits[0], "quitting");
    assert!(
        refused_capture
            .events_in(export_submits[0])
            .iter()
            .any(|event| event.level == Level::INFO && event.message == "refused"),
        "quitting refusal must log INFO refused"
    );
    let export_runs: Vec<_> = refused_capture
        .groups("job-run")
        .into_iter()
        .filter(|span| {
            span.fields
                .get("operation")
                .is_some_and(|op| op.contains("export"))
        })
        .collect();
    assert!(
        export_runs.is_empty(),
        "refused export must never log job-run: {export_runs:#?}"
    );
    refused_capture.assert_no_warns_or_errors();
    refused_capture.assert_privacy(&extra_canaries);

    // 3. Save dialog cancelled by window close logs NO job-submit and NO job-run.
    let closing_window: WindowHandle<Shell> = {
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
    let chooser = ManualChooser::new(true);
    let mut chooser_rx = chooser.take_receiver();
    cx.update(|app| set_pdf_chooser(app, Box::new(chooser)));

    let (dialog_results, dialog_capture) = capture_all_threads(|| {
        let results = Rc::new(RefCell::new(Vec::new()));
        let sink = results.clone();
        AnyWindowHandle::from(closing_window)
            .update(cx, |_, window, app| {
                ext.export_pdf(
                    canary_document("dialog"),
                    options,
                    PdfDestination::Choose,
                    window,
                    app,
                    move |res, _| sink.borrow_mut().push(res),
                );
            })
            .unwrap();
        cx.run_until_parked();
        let _pending = chooser_rx.try_recv().expect("save dialog pending");
        AnyWindowHandle::from(closing_window)
            .update(cx, |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();
        results.borrow().clone()
    });
    assert_eq!(dialog_results, vec![PdfExportResult::Cancelled]);
    assert!(
        dialog_capture.groups("job-submit").is_empty(),
        "save dialog phase must not submit a job"
    );
    assert!(
        dialog_capture.groups("job-run").is_empty(),
        "save dialog phase must not run a job"
    );
    dialog_capture.assert_no_warns_or_errors();
    dialog_capture.assert_privacy(&extra_canaries);
}

#[test]
fn export_quit_logging_for_keep_open_wait_and_cancel_without_paths() {
    let temp_dir = TempDir::new().unwrap();
    let canary_dir = temp_dir.path().join(CANARY_FOLDER);
    fs::create_dir_all(&canary_dir).unwrap();
    let wait_path = canary_dir.join(CANARY_FILE_WAIT);
    let cancel_before_path = canary_dir.join(CANARY_FILE_CANCEL_BEFORE);
    let cancel_after_path = canary_dir.join(CANARY_FILE_CANCEL_AFTER);
    let extra_canaries = vec![
        canary_dir.to_string_lossy().into_owned(),
        wait_path.to_string_lossy().into_owned(),
        cancel_before_path.to_string_lossy().into_owned(),
        cancel_after_path.to_string_lossy().into_owned(),
    ];
    let options = PrintOptions::default();

    // 1. Keep Open -> Wait and Quit
    {
        let (writer, writer_state) = HookWriter::new();
        let (gate, arrived, release) = Gate::new();
        let path_in_app = wait_path.clone();

        let (control, capture) = capture_all_threads(|| {
            run_app(move |cx, control| {
                let ext = init_production_shell(cx);
                set_pdf_writer(cx, writer);
                let __open_1 = open_shell_window(cx);
                cx.spawn(async move |cx| {
                    let window = __open_1.await;

                    let mut prompts = control.take_prompt_receiver();

                    control.register_gate(gate.clone());
                    writer_state.lock().unwrap().write_gate_after = Some(gate);
                    let _ = cx.update(|cx| {
                        start_export(
                            &ext,
                            window,
                            cx,
                            canary_document("wait"),
                            options,
                            PdfDestination::Path(path_in_app),
                        )
                    });

                    cx.spawn(async move |cx| {
                        arrived.await.expect("export reached write gate");
                        cx.update(|cx| yard_shell::dispatch_action(cx, &Quit));
                        let prompt = next_prompt_with_timeout(&mut prompts, cx, PROMPT_TIMEOUT)
                            .await
                            .expect("quit prompt for Keep Open");
                        prompt.answer_label(KEEP_OPEN);
                        yield_foreground(cx, 5).await;

                        cx.update(|cx| yard_shell::dispatch_action(cx, &Quit));
                        let prompt = next_prompt_with_timeout(&mut prompts, cx, PROMPT_TIMEOUT)
                            .await
                            .expect("quit prompt for Wait and Quit");
                        prompt.answer_label(WAIT_AND_QUIT);
                        yield_foreground(cx, 4).await;
                        release.release();
                    })
                    .detach();
                })
                .detach();
            })
        });

        assert_eq!(control.quit_calls(), 1);
        let submits = capture.groups("job-submit");
        assert_eq!(submits.len(), 1, "{submits:#?}");
        assert_export_job_submit(submits[0], "queued");
        let runs = capture.groups("job-run");
        assert_eq!(runs.len(), 1, "{runs:#?}");
        assert_export_job_run(&capture, runs[0], "succeeded");
        let checks = capture.groups("job-quit-check");
        assert_eq!(checks.len(), 2, "{checks:#?}");
        assert_quit_check(&capture, checks[0], "keep-open", "kept-open");
        assert_quit_check(&capture, checks[1], "wait-and-quit", "quit");
        capture.assert_no_warns_or_errors();
        capture.assert_privacy(&extra_canaries);
    }

    // 2. Cancel Jobs and Quit before publication
    {
        let (writer, writer_state) = HookWriter::new();
        let (gate, arrived, release) = Gate::new();
        let path_in_app = cancel_before_path.clone();

        let (control, capture) = capture_all_threads(|| {
            run_app(move |cx, control| {
                let ext = init_production_shell(cx);
                set_pdf_writer(cx, writer);
                let __open_1 = open_shell_window(cx);
                cx.spawn(async move |cx| {
                    let window = __open_1.await;

                    let mut prompts = control.take_prompt_receiver();

                    control.register_gate(gate.clone());
                    writer_state.lock().unwrap().write_gate_after = Some(gate);
                    let _ = cx.update(|cx| {
                        start_export(
                            &ext,
                            window,
                            cx,
                            canary_document("cancel-before"),
                            options,
                            PdfDestination::Path(path_in_app),
                        )
                    });

                    cx.spawn(async move |cx| {
                        arrived.await.expect("export reached write gate");
                        cx.update(|cx| yard_shell::dispatch_action(cx, &Quit));
                        let prompt = next_prompt_with_timeout(&mut prompts, cx, PROMPT_TIMEOUT)
                            .await
                            .expect("quit prompt for Cancel before publish");
                        prompt.answer_label(CANCEL_AND_QUIT);
                        yield_foreground(cx, 4).await;
                        release.release();
                    })
                    .detach();
                })
                .detach();
            })
        });

        assert_eq!(control.quit_calls(), 1);
        let submits = capture.groups("job-submit");
        assert_eq!(submits.len(), 1, "{submits:#?}");
        assert_export_job_submit(submits[0], "queued");
        let runs = capture.groups("job-run");
        assert_eq!(runs.len(), 1, "{runs:#?}");
        let job_id = assert_export_job_run(&capture, runs[0], "cancelled");
        let cancels = capture.groups("job-cancel");
        assert_eq!(cancels.len(), 1, "{cancels:#?}");
        assert_eq!(cancels[0].level, Level::INFO);
        assert_eq!(cancels[0].fields.len(), 2);
        assert_eq!(field(&cancels[0].fields, "job"), Some(job_id.as_str()));
        assert_eq!(field(&cancels[0].fields, "state"), Some("running"));
        let checks = capture.groups("job-quit-check");
        assert_eq!(checks.len(), 1, "{checks:#?}");
        assert_quit_check(&capture, checks[0], "cancel-jobs-and-quit", "quit");
        capture.assert_no_warns_or_errors();
        capture.assert_privacy(&extra_canaries);
    }

    // 3. Cancel Jobs and Quit after publication began (Saved)
    {
        let (writer, writer_state) = HookWriter::new();
        let (gate, arrived, release) = Gate::new();
        let path_in_app = cancel_after_path.clone();

        let (control, capture) = capture_all_threads(|| {
            run_app(move |cx, control| {
                let ext = init_production_shell(cx);
                set_pdf_writer(cx, writer);
                let __open_1 = open_shell_window(cx);
                cx.spawn(async move |cx| {
                    let window = __open_1.await;

                    let mut prompts = control.take_prompt_receiver();

                    control.register_gate(gate.clone());
                    writer_state.lock().unwrap().commit_gate_before = Some(gate);
                    let _ = cx.update(|cx| {
                        start_export(
                            &ext,
                            window,
                            cx,
                            canary_document("cancel-after"),
                            options,
                            PdfDestination::Path(path_in_app),
                        )
                    });

                    cx.spawn(async move |cx| {
                        arrived.await.expect("export reached commit gate");
                        cx.update(|cx| yard_shell::dispatch_action(cx, &Quit));
                        let prompt = next_prompt_with_timeout(&mut prompts, cx, PROMPT_TIMEOUT)
                            .await
                            .expect("quit prompt for Cancel after publish");
                        prompt.answer_label(CANCEL_AND_QUIT);
                        yield_foreground(cx, 4).await;
                        release.release();
                    })
                    .detach();
                })
                .detach();
            })
        });

        assert_eq!(control.quit_calls(), 1);
        let runs = capture.groups("job-run");
        assert_eq!(runs.len(), 1, "{runs:#?}");
        let job_id = assert_export_job_run(&capture, runs[0], "succeeded");
        let cancels = capture.groups("job-cancel");
        assert_eq!(cancels.len(), 1, "{cancels:#?}");
        assert_eq!(field(&cancels[0].fields, "job"), Some(job_id.as_str()));
        assert_eq!(field(&cancels[0].fields, "state"), Some("running"));
        let checks = capture.groups("job-quit-check");
        assert_eq!(checks.len(), 1, "{checks:#?}");
        assert_quit_check(&capture, checks[0], "cancel-jobs-and-quit", "quit");
        capture.assert_no_warns_or_errors();
        capture.assert_privacy(&extra_canaries);
    }
}
