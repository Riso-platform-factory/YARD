use std::{
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use yard_log_capture::{capture_logs, capture_logs_on_all_threads};

#[test]
fn captures_worker_tracing_isolates_thread_stacks_tracks_close_and_stops_after_capture() {
    // capture_logs still ignores tracing from another thread.
    capture_logs(|trace| {
        let handle = thread::spawn(|| {
            let _g = tracing::info_span!(target: "all_threads::single", "other-single").entered();
            tracing::warn!(target: "all_threads::single", "ignored worker trace");
        });
        handle.join().unwrap();
        assert!(
            trace.group("other-single").is_none(),
            "capture_logs must not record another thread's spans"
        );
        assert!(trace.warnings().is_empty());
    });

    let (worker_open_tx, worker_open_rx) = mpsc::channel();
    let (main_open_tx, main_open_rx) = mpsc::channel();
    let (worker_nested_tx, worker_nested_rx) = mpsc::channel();
    let (release_worker_tx, release_worker_rx) = mpsc::channel();
    let (clone_check_tx, clone_check_rx) = mpsc::channel();
    let (drop_clone_tx, drop_clone_rx) = mpsc::channel();
    let (late_tx, late_rx) = mpsc::channel();
    let (late_done_tx, late_done_rx) = mpsc::channel();

    let worker_handle = capture_logs_on_all_threads(|trace| {
        let handle = thread::spawn(move || {
            let span = tracing::info_span!(
                target: "all_threads::worker",
                "worker-work",
                step = "one",
                outcome = tracing::field::Empty
            );
            let cloned = span.clone();
            {
                let _entered = span.enter();
                tracing::info!(target: "all_threads::worker", "worker inside");
                log::warn!(target: "all_threads::worker", "worker diagnostic");

                worker_open_tx.send(()).unwrap();
                main_open_rx.recv().unwrap();

                let _nested =
                    tracing::info_span!(target: "all_threads::worker", "worker-nested").entered();
                tracing::debug!(target: "all_threads::worker", "nested debug");
                worker_nested_tx.send(()).unwrap();
                release_worker_rx.recv().unwrap();
            }
            span.record("outcome", "done");
            drop(span);
            clone_check_tx.send(()).unwrap();
            drop_clone_rx.recv().unwrap();
            drop(cloned);

            // Wait until capture has ended before emitting late entries.
            late_rx.recv().unwrap();
            let _late =
                tracing::info_span!(target: "all_threads::late", "after-end-group").entered();
            tracing::error!(target: "all_threads::late", "after-end-trace");
            log::error!(target: "all_threads::late", "after-end-log");
            late_done_tx.send(()).unwrap();
        });

        worker_open_rx.recv().unwrap();
        let never_entered = tracing::info_span!(target: "all_threads::main", "never-entered");
        drop(never_entered);
        let main_span = tracing::info_span!(target: "all_threads::main", "main-work");
        let _main_entered = main_span.enter();
        main_open_tx.send(()).unwrap();
        worker_nested_rx.recv().unwrap();

        let main_nested = tracing::info_span!(target: "all_threads::main", "main-nested");
        let _main_nested_entered = main_nested.enter();
        release_worker_tx.send(()).unwrap();

        clone_check_rx.recv().unwrap();
        let worker_while_cloned = trace.group("worker-work").expect("worker-work group");
        assert!(
            !worker_while_cloned.closed,
            "group must stay open while a span clone is alive"
        );
        assert_eq!(
            worker_while_cloned
                .fields
                .get("outcome")
                .map(String::as_str),
            Some("done")
        );

        drop_clone_tx.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        let closed = loop {
            if trace.group("worker-work").is_some_and(|g| g.closed) {
                break true;
            }
            if Instant::now() >= deadline {
                break false;
            }
            thread::yield_now();
        };
        assert!(closed, "group must close once all clones drop");

        let main_group = trace.group("main-work").expect("main-work group");
        let main_nested_group = trace.group("main-nested").expect("main-nested group");
        let worker_group = trace.group("worker-work").expect("worker-work group");
        let worker_nested_group = trace.group("worker-nested").expect("worker-nested group");
        let never_entered_group = trace.group("never-entered").expect("never-entered group");

        assert!(
            !never_entered_group.entered,
            "a group made and dropped must not be marked entered"
        );
        assert!(
            main_group.entered,
            "a group entered on the calling thread must stay marked entered"
        );
        assert!(main_nested_group.entered);
        assert!(
            worker_group.entered,
            "a group entered on a worker thread must be marked entered"
        );
        assert!(worker_nested_group.entered);

        assert_eq!(main_group.parent, None, "worker group must not parent main");
        assert_eq!(
            worker_group.parent, None,
            "main group must not parent worker"
        );
        assert_eq!(main_nested_group.parent, Some(main_group.id));
        assert_eq!(worker_nested_group.parent, Some(worker_group.id));

        let worker_lines = trace.lines_in(&worker_group);
        assert_eq!(worker_lines.len(), 1);
        assert_eq!(worker_lines[0].message, "worker inside");

        let worker_records = trace.records_in(&worker_group);
        assert_eq!(worker_records.len(), 1);
        assert_eq!(worker_records[0].group, Some(worker_group.id));
        assert_eq!(worker_records[0].message, "worker diagnostic");

        assert!(trace.group("after-end-group").is_none());
        trace.assert_no_errors();

        handle
    });

    // After the capture ends, the still-running worker emits spans, events, and logs.
    late_tx.send(()).unwrap();
    late_done_rx.recv().unwrap();
    worker_handle.join().unwrap();

    capture_logs_on_all_threads(|trace| {
        assert!(trace.group("after-end-group").is_none());
        assert!(trace.errors().is_empty());
        assert!(trace.groups().is_empty());
        assert!(trace.lines().is_empty());
        assert!(trace.records().is_empty());
    });
}
