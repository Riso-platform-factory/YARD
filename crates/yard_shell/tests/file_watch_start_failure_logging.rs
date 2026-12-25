//! #58: one watch-start failure emits one WARN in its own logging binary.
#[path = "support/file_watch.rs"]
#[allow(dead_code)]
mod support;

use gpui::TestAppContext;
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{Arc, Mutex},
};
use support::{FakeWatchBackend, ManualWatchClock, WAIT, present, wait_until};
use yard_shell::{self as shell, Extension, FileWatchEvent, FileWatchRefusal};

type Records = Vec<(log::Level, String)>;
type Batches = Rc<RefCell<Vec<Vec<FileWatchEvent>>>>;
static RECORDS: Mutex<Records> = Mutex::new(Vec::new());
#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&Logger).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

struct Logger;
impl log::Log for Logger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.target().starts_with("yard_shell")
    }
    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            RECORDS
                .lock()
                .unwrap()
                .push((record.level(), record.args().to_string()));
        }
    }
    fn flush(&self) {}
}

#[gpui::test]
async fn unwatchable_path_warns_once_and_ends_subscription(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let mut app = cx.new_app();
    let backend = Arc::new(FakeWatchBackend::new());
    let clock = Arc::new(ManualWatchClock::new());
    let ext = app.update(|cx| {
        yard_settings::init(cx);
        yard_i18n::init(cx);
        yard_ui::init(cx);
        shell::init(cx);
        shell::set_file_watch_for_tests(cx, backend.clone(), clock.clone());
        Extension::new(cx, "notes").unwrap()
    });
    let root = std::env::temp_dir().join("yard-unwatchable-private-root");
    let file = root.join("private-document.note");
    backend.set_probe(&file, present(4, 1));
    backend.fail_watch_with_notify_error(
        &root,
        FileWatchRefusal::Unavailable,
        "WatchStartFailed: private-document.note".to_owned(),
    );
    let batches: Batches = Rc::new(RefCell::new(Vec::new()));
    let sink = batches.clone();
    let sub = app.update(|cx| {
        ext.watch_file(cx, file, move |events, _| {
            sink.borrow_mut().push(events.to_vec())
        })
        .unwrap()
    });
    wait_until(&mut app, WAIT, || !batches.borrow().is_empty());
    assert!(matches!(
        batches.borrow()[0].as_slice(),
        [FileWatchEvent::Rescan] | [FileWatchEvent::Refused(FileWatchRefusal::Unavailable)]
    ));
    assert!(!backend.is_watching(&root));
    drop(sub);
    app.quit();
    app.run_until_parked();
    backend.wait_for_worker_exit(WAIT);
    let records = RECORDS.lock().unwrap();
    let warnings: Vec<_> = records
        .iter()
        .filter(|(level, text)| *level == log::Level::Warn && text.contains("registration failed"))
        .collect();
    assert_eq!(
        warnings.len(),
        1,
        "watch-start failure must WARN once: {records:?}"
    );
    assert!(
        !records
            .iter()
            .any(|(level, text)| *level == log::Level::Error || text.contains("private-document"))
    );
}
