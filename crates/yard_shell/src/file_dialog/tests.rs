use super::finish_dialog;
use futures::channel::oneshot;
use gpui::TestAppContext;
use std::{cell::RefCell, path::PathBuf, rc::Rc};
use yard_ui::FileDialogError;

const CALLBACK_TARGET: &str = "file_dialog_unit_test_callback";
type PathsReceived = Rc<RefCell<Vec<Result<Option<Vec<PathBuf>>, FileDialogError>>>>;

yard_log_capture::install_before_main!();

fn events_in_file_dialog(trace: &yard_log_capture::Trace) -> Vec<yard_log_capture::TraceLine> {
    let group = trace
        .group("file-dialog")
        .expect("a file-dialog span was created");
    trace
        .lines_in(&group)
        .into_iter()
        .filter(|line| {
            (line.target.starts_with("yard_shell") || line.target == CALLBACK_TARGET)
                && line.level != tracing::Level::TRACE
        })
        .collect()
}

fn with_trace(run: impl FnOnce(&yard_log_capture::Trace)) {
    yard_log_capture::capture_trace(|trace| {
        run(trace);
        assert!(
            trace.groups().iter().all(|group| group.closed),
            "every entered span exited cleanly"
        );
    });
}
#[gpui::test]
fn finish_dialog_delivers_the_dialog_failure_once(cx: &mut TestAppContext) {
    with_trace(|trace| {
        let (tx, rx) = oneshot::channel::<gpui::Result<Option<Vec<PathBuf>>>>();
        let received: PathsReceived = Rc::new(RefCell::new(Vec::new()));
        let sink = received.clone();

        cx.update(|cx| {
            let span = tracing::info_span!(
                "file-dialog",
                extension = "tour",
                kind = "open",
                files = true,
                directories = false,
                multiple = false,
            );
            finish_dialog(rx, span, Vec::as_slice, cx, move |paths, _| {
                tracing::debug!(target: CALLBACK_TARGET, "callback ran");
                sink.borrow_mut().push(paths);
            });
        });

        cx.run_until_parked();
        assert!(
            received.borrow().is_empty(),
            "the callback must not run before the dialog finishes"
        );

        tx.send(Err(std::io::Error::other("no portal").into()))
            .expect("receiver is waiting");
        cx.run_until_parked();

        assert_eq!(
            *received.borrow(),
            vec![Err(FileDialogError::Failed)],
            "a platform error delivers Err(Failed) once"
        );
        cx.run_until_parked();
        assert_eq!(received.borrow().len(), 1, "the callback runs exactly once");

        let events = events_in_file_dialog(trace);
        assert!(
            events.iter().any(|event| event.target == CALLBACK_TARGET),
            "the callback runs inside the file-dialog group: {events:#?}"
        );
    });
}

#[gpui::test]
fn finish_dialog_delivers_none_and_logs_info_when_the_sender_drops(cx: &mut TestAppContext) {
    with_trace(|trace| {
        let (tx, rx) = oneshot::channel::<gpui::Result<Option<Vec<PathBuf>>>>();
        let received: PathsReceived = Rc::new(RefCell::new(Vec::new()));
        let sink = received.clone();

        cx.update(|cx| {
            let span = tracing::info_span!(
                "file-dialog",
                extension = "tour",
                kind = "open",
                files = true,
                directories = false,
                multiple = false,
            );
            finish_dialog(rx, span, Vec::as_slice, cx, move |paths, _| {
                tracing::debug!(target: CALLBACK_TARGET, "callback ran");
                sink.borrow_mut().push(paths);
            });
        });

        cx.run_until_parked();
        assert!(
            received.borrow().is_empty(),
            "the callback must not run while the sender is still alive"
        );

        drop(tx);
        cx.run_until_parked();

        assert_eq!(
            *received.borrow(),
            vec![Ok(None)],
            "a dropped sender delivers Ok(None) once"
        );
        cx.run_until_parked();
        assert_eq!(received.borrow().len(), 1, "the callback runs exactly once");

        let events = events_in_file_dialog(trace);
        let info = events
            .iter()
            .position(|event| {
                event.target.starts_with("yard_shell")
                    && event.level == tracing::Level::INFO
                    && !event.message.is_empty()
            })
            .unwrap_or_else(|| {
                panic!("expected an INFO line inside the file-dialog group: {events:#?}")
            });
        let callback = events
            .iter()
            .position(|event| event.target == CALLBACK_TARGET)
            .unwrap_or_else(|| {
                panic!("expected callback inside the file-dialog group: {events:#?}")
            });
        assert!(
            info < callback,
            "expected INFO line before callback inside the file-dialog group: {events:#?}"
        );
    });
}

#[gpui::test]
fn finish_dialog_delivers_an_empty_selection_unchanged(cx: &mut TestAppContext) {
    with_trace(|trace| {
        let (tx, rx) = oneshot::channel::<gpui::Result<Option<Vec<PathBuf>>>>();
        let received: PathsReceived = Rc::new(RefCell::new(Vec::new()));
        let sink = received.clone();

        cx.update(|cx| {
            let span = tracing::info_span!(
                "file-dialog",
                extension = "tour",
                kind = "open",
                files = true,
                directories = false,
                multiple = true,
            );
            finish_dialog(rx, span, Vec::as_slice, cx, move |paths, _| {
                tracing::debug!(target: CALLBACK_TARGET, "callback ran");
                sink.borrow_mut().push(paths);
            });
        });

        tx.send(Ok(Some(Vec::new()))).expect("receiver is waiting");
        cx.run_until_parked();

        assert_eq!(
            *received.borrow(),
            vec![Ok(Some(Vec::new()))],
            "Ok(Some(vec![])) reaches the callback unchanged, once"
        );
        cx.run_until_parked();
        assert_eq!(received.borrow().len(), 1, "the callback runs exactly once");

        let events = events_in_file_dialog(trace);
        assert!(
            events.iter().any(|event| event.target == CALLBACK_TARGET),
            "the callback runs inside the file-dialog group: {events:#?}"
        );
    });
}
