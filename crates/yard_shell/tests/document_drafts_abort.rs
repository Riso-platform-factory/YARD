//! Child-process abort and kill tests for C3 batch 6 (`c3-drafts`, YARD #172 item 2):
//! - process 1 tracks a dirty document with drafts enabled, waits until the row is
//!   written to `data.sqlite`, then aborts (`std::process::abort()`) or is killed
//!   (`Child::kill()`);
//! - process 2 on the same home receives the exact bytes and title via
//!   `Extension::on_recovered_drafts`, then discards the draft;
//! - process 3 on the same home receives nothing.
//!
//! Follows `crates/yard_log/tests/unclean_exit_marker.rs`.

use gpui::{AnyWindowHandle, App, Task, TestAppContext, WindowOptions, px, size};
use std::{
    cell::{Cell, RefCell},
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    rc::Rc,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use yard_shell::{self as shell, Extension, RecoveredDraft, SaveResult, rusqlite};

const SCENARIO_ENV: &str = "YARD_TEST_DRAFTS_SCENARIO";
const HOME_DIR_ENV: &str = "YARD_TEST_DRAFTS_HOME";
const DRAFTS_TABLE: &str = "yard.unsaved_drafts";
const EXT_NAME: &str = "notes";
const DOC_KEY: &str = "crash-note";
const DOC_TITLE: &str = "Crash Recovery Note";
const DOC_BYTES: &[u8] = b"unsaved draft body before crash\nline 2";
const QUIET_DELAY: Duration = Duration::from_millis(500);
const CHILD_TIMEOUT: Duration = Duration::from_secs(15);

fn init_app(cx: &mut App, data_file: std::path::PathBuf) {
    yard_settings::init(cx);
    yard_i18n::init(cx);
    yard_i18n::set_system_locale_for_tests(cx, Some("en"));
    yard_ui::init(cx);
    shell::init(cx);
    shell::bind_default_keys(cx);
    shell::handle_quit(cx);
    shell::set_data_file(cx, data_file);
    shell::install_recent_documents_for_tests(cx);
}

fn draft_row_count(data_file: &Path) -> Option<i64> {
    let conn = rusqlite::Connection::open(data_file).ok()?;
    let _ = conn.busy_timeout(Duration::from_millis(50));
    let exists = conn
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [DRAFTS_TABLE],
            |row| row.get::<_, i64>(0),
        )
        .ok()?;
    if exists == 0 {
        return Some(0);
    }
    conn.query_row(
        &format!(r#"SELECT count(*) FROM "{DRAFTS_TABLE}""#),
        [],
        |row| row.get::<_, i64>(0),
    )
    .ok()
}

fn wait_for_row_count(app: &mut TestAppContext, data_file: &Path, expected: i64) {
    let deadline = Instant::now() + CHILD_TIMEOUT;
    loop {
        app.run_until_parked();
        if draft_row_count(data_file) == Some(expected) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {DRAFTS_TABLE} row count == {expected}, got {:?}",
            draft_row_count(data_file)
        );
        thread::sleep(Duration::from_millis(10));
    }
}

fn write_dirty_draft(data_file: &Path) -> TestAppContext {
    let mut cx = TestAppContext::single();
    cx.executor().allow_parking();
    let notes = cx.update(|app| {
        init_app(app, data_file.to_path_buf());
        let ext = Extension::new(app, EXT_NAME).unwrap();
        shell::extensions_loaded(app);
        shell::files_ready(app);
        ext
    });
    let window = {
        let open = cx.update(|app| app.open_window(WindowOptions::default(), shell::new_shell));
        let slot = Rc::new(RefCell::new(None));
        let out = slot.clone();
        cx.update(|cx| {
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(open.await);
            })
            .detach();
        });
        cx.run_until_parked();
        slot.borrow_mut().take().unwrap().unwrap()
    };
    cx.simulate_window_resize(window.into(), size(px(800.), px(600.)));
    let doc = AnyWindowHandle::from(window)
        .update(&mut cx, |_, window, app| {
            let doc = notes.track_document(window, app, DOC_TITLE, |_, _| {
                Task::ready(SaveResult::Saved)
            });
            doc.keep_drafts(app, DOC_KEY, |_| DOC_BYTES.to_vec());
            let _ = doc.set_dirty(app);
            doc
        })
        .unwrap();
    let _ = doc;
    cx.executor()
        .advance_clock(QUIET_DELAY + Duration::from_millis(50));
    wait_for_row_count(&mut cx, data_file, 1);
    cx
}

fn spawn_child(scenario: &str, home: &Path, stdin: Stdio, stdout: Stdio, stderr: Stdio) -> Child {
    fs::create_dir_all(home).unwrap();
    Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "child_runner", "--nocapture", "--test-threads=1"])
        .env(SCENARIO_ENV, scenario)
        .env(HOME_DIR_ENV, home)
        .stdin(stdin)
        .stdout(stdout)
        .stderr(stderr)
        .spawn()
        .unwrap()
}

fn wait_for_child(child: &mut Child, scenario: &str) -> ExitStatus {
    let deadline = Instant::now() + CHILD_TIMEOUT;
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        if Instant::now() >= deadline {
            child.kill().ok();
            child.wait().ok();
            panic!("child scenario {scenario:?} timed out after {CHILD_TIMEOUT:?}");
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn assert_aborted(status: ExitStatus, context: &str) {
    assert!(
        !status.success(),
        "expected process to abort, got success ({status}): {context}"
    );
    assert_ne!(
        status.code(),
        Some(101),
        "expected abort rather than normal Rust unwind exit 101 ({status}): {context}"
    );
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(
            status.signal(),
            Some(libc::SIGABRT),
            "expected SIGABRT on Unix ({status}): {context}"
        );
    }
}

#[test]
fn child_runner() {
    let Ok(scenario) = std::env::var(SCENARIO_ENV) else {
        return;
    };
    let home = Path::new(&std::env::var_os(HOME_DIR_ENV).unwrap()).to_path_buf();
    let data_file = yard_paths::Paths::under(&home).data_file();

    match scenario.as_str() {
        "write_then_abort" => {
            let _cx = write_dirty_draft(&data_file);
            std::process::abort();
        }
        "write_then_wait_for_kill" => {
            let _cx = write_dirty_draft(&data_file);
            let mut stdout = std::io::stdout().lock();
            writeln!(stdout, "ready").unwrap();
            stdout.flush().unwrap();
            let mut buf = [0u8; 1];
            let _ = std::io::stdin().read(&mut buf);
        }
        "recover_and_discard" => {
            let mut cx = TestAppContext::single();
            cx.executor().allow_parking();
            let calls = Rc::new(Cell::new(0usize));
            let drafts: Rc<RefCell<Vec<RecoveredDraft>>> = Rc::new(RefCell::new(Vec::new()));
            let calls_cb = calls.clone();
            let drafts_cb = drafts.clone();
            cx.update(|app| {
                init_app(app, data_file.clone());
                let notes = Extension::new(app, EXT_NAME).unwrap();
                notes.on_recovered_drafts(app, move |incoming, _| {
                    calls_cb.set(calls_cb.get() + 1);
                    drafts_cb.borrow_mut().extend(incoming);
                });
                shell::extensions_loaded(app);
                shell::files_ready(app);
            });
            let deadline = Instant::now() + CHILD_TIMEOUT;
            while calls.get() == 0 && Instant::now() < deadline {
                cx.executor().advance_clock(Duration::from_millis(50));
                cx.run_until_parked();
                thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(calls.get(), 1, "expected exactly one recovery callback");
            let mut list = drafts.borrow_mut();
            assert_eq!(list.len(), 1, "expected exactly one recovered draft");
            let draft = list.pop().unwrap();
            assert_eq!(draft.key(), DOC_KEY);
            assert_eq!(draft.title(), DOC_TITLE);
            assert_eq!(draft.bytes(), DOC_BYTES);
            cx.update(|app| draft.discard(app));
            wait_for_row_count(&mut cx, &data_file, 0);
            cx.quit();
            cx.run_until_parked();
        }
        "expect_empty" => {
            let cx = TestAppContext::single();
            cx.executor().allow_parking();
            let calls = Rc::new(Cell::new(0usize));
            let received = Rc::new(Cell::new(0usize));
            let calls_cb = calls.clone();
            let received_cb = received.clone();
            cx.update(|app| {
                init_app(app, data_file.clone());
                let notes = Extension::new(app, EXT_NAME).unwrap();
                notes.on_recovered_drafts(app, move |incoming, _| {
                    calls_cb.set(calls_cb.get() + 1);
                    received_cb.set(received_cb.get() + incoming.len());
                });
                shell::extensions_loaded(app);
                shell::files_ready(app);
            });
            let deadline = Instant::now() + Duration::from_millis(500);
            while Instant::now() < deadline {
                cx.executor().advance_clock(Duration::from_millis(50));
                cx.run_until_parked();
                thread::sleep(Duration::from_millis(10));
            }
            assert!(
                calls.get() <= 1,
                "recovery handler must be called at most once, got {}",
                calls.get()
            );
            assert_eq!(
                received.get(),
                0,
                "expected no recovered drafts after discard"
            );
            assert_eq!(draft_row_count(&data_file), Some(0));
            cx.quit();
            cx.run_until_parked();
        }
        other => panic!("unknown drafts abort scenario {other:?}"),
    }
}

fn verify_recover_then_empty(dir: &Path, home: &Path) {
    let stderr_two = dir.join("run2.stderr");
    let mut run2 = spawn_child(
        "recover_and_discard",
        home,
        Stdio::null(),
        Stdio::null(),
        Stdio::from(fs::File::create(&stderr_two).unwrap()),
    );
    let status2 = wait_for_child(&mut run2, "recover_and_discard");
    let stderr2 = fs::read_to_string(&stderr_two).unwrap_or_default();
    assert!(status2.success(), "run2 failed ({status2}):\n{stderr2}");

    let stderr_three = dir.join("run3.stderr");
    let mut run3 = spawn_child(
        "expect_empty",
        home,
        Stdio::null(),
        Stdio::null(),
        Stdio::from(fs::File::create(&stderr_three).unwrap()),
    );
    let status3 = wait_for_child(&mut run3, "expect_empty");
    let stderr3 = fs::read_to_string(&stderr_three).unwrap_or_default();
    assert!(status3.success(), "run3 failed ({status3}):\n{stderr3}");
}

#[test]
fn abort_recovers_exact_draft_then_discard_leaves_none() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let stderr_one = dir.path().join("run1.stderr");
    let mut run1 = spawn_child(
        "write_then_abort",
        &home,
        Stdio::null(),
        Stdio::null(),
        Stdio::from(fs::File::create(&stderr_one).unwrap()),
    );
    let status1 = wait_for_child(&mut run1, "write_then_abort");
    let stderr1 = fs::read_to_string(&stderr_one).unwrap_or_default();
    assert_aborted(status1, &stderr1);

    verify_recover_then_empty(dir.path(), &home);
}

#[test]
fn kill_recovers_exact_draft_then_discard_leaves_none() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let mut run1 = spawn_child(
        "write_then_wait_for_kill",
        &home,
        Stdio::piped(),
        Stdio::piped(),
        Stdio::null(),
    );
    let stdout = run1.stdout.take().unwrap();
    let (ready_tx, ready_rx) = mpsc::channel();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(text) = line else {
                break;
            };
            let trimmed = text
                .strip_prefix("test child_runner ... ")
                .unwrap_or(&text)
                .trim();
            if trimmed == "ready" {
                ready_tx.send(()).ok();
                break;
            }
        }
    });
    ready_rx
        .recv_timeout(CHILD_TIMEOUT)
        .expect("timed out waiting for child ready line");

    let _ = run1.kill();
    let _ = wait_for_child(&mut run1, "write_then_wait_for_kill");

    verify_recover_then_empty(dir.path(), &home);
}
