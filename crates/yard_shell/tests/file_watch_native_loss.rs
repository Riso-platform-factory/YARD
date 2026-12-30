//! #58: the seam translates real notify values with the production translator.
//! Native delivery itself requires the macOS/Windows/Linux smoke runners.
#[path = "support/file_watch.rs"]
#[allow(dead_code)]
mod support;

use gpui::TestAppContext;
use notify::{
    Event, EventKind,
    event::{Flag, RemoveKind},
};
use std::{cell::RefCell, path::PathBuf, rc::Rc, sync::Arc, time::Duration};
use support::{FakeWatchBackend, ManualWatchClock, WAIT, present, wait_until};
use yard_shell::{
    self as shell, Extension, FileWatchEvent, FileWatchProbe, RawWatchEvent,
    file_watch_translate_native_for_tests,
};

type Batches = Rc<RefCell<Vec<Vec<FileWatchEvent>>>>;

#[test]
fn unscoped_native_loss_becomes_rescan_and_removed_root_is_preserved() {
    let loss = Event::new(EventKind::Other).set_flag(Flag::Rescan);
    assert!(matches!(
        file_watch_translate_native_for_tests(Ok(loss)).as_slice(),
        [RawWatchEvent::Rescan { folder: None }]
    ));
    let root = std::env::temp_dir().join("yard-native-root");
    let removed = Event::new(EventKind::Remove(RemoveKind::Folder)).add_path(root.clone());
    assert!(
        matches!(file_watch_translate_native_for_tests(Ok(removed)).as_slice(), [RawWatchEvent::Removed(path)] if path.as_path() == root.as_path())
    );
}

#[gpui::test]
async fn native_loss_reaches_subscriber_as_rescan_and_removed_root_ends_watch(
    cx: &mut TestAppContext,
) {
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
    let root: PathBuf = std::env::temp_dir().join("yard-native-loss");
    let file = root.join("document.note");
    backend.set_probe(&file, present(4, 1));
    let batches: Batches = Rc::new(RefCell::new(Vec::new()));
    let sink = batches.clone();
    let sub = app.update(|cx| {
        ext.watch_file(cx, file.clone(), move |events, _| {
            sink.borrow_mut().push(events.to_vec())
        })
        .unwrap()
    });
    let deadline = std::time::Instant::now() + WAIT;
    while !app.read(|cx| shell::file_watch_ready_for_tests(cx, &sub)) {
        app.run_until_parked();
        assert!(
            std::time::Instant::now() < deadline,
            "watch did not become ready"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    backend.wait_for_watch_count(&root, 1, WAIT);
    clock.wait_for_polled_sleep(WAIT);
    for raw in file_watch_translate_native_for_tests(Ok(
        Event::new(EventKind::Other).set_flag(Flag::Rescan)
    )) {
        backend.emit(raw);
    }
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || !batches.borrow().is_empty());
    assert_eq!(batches.borrow()[0], [FileWatchEvent::Rescan]);
    backend.set_probe(&file, FileWatchProbe::FolderMissing);
    for raw in file_watch_translate_native_for_tests(Ok(Event::new(EventKind::Remove(
        RemoveKind::Folder,
    ))
    .add_path(root.clone())))
    {
        backend.emit(raw);
    }
    clock.wait_for_polled_sleep_matching(WAIT, |d| d <= Duration::from_millis(200));
    clock.advance(Duration::from_millis(100));
    wait_until(&mut app, WAIT, || batches.borrow().len() == 2);
    assert_eq!(batches.borrow()[1], [FileWatchEvent::FolderRemoved]);
    // FolderRemoved no longer ends the watch: recreating the root re-registers and sends Rescan.
    backend.wait_for_unwatch_count(&root, 1, WAIT);
    backend.set_probe(&file, present(8, 2));
    clock.wait_for_polled_sleep(WAIT);
    clock.advance(Duration::from_secs(5));
    backend.wait_for_watch_count(&root, 2, WAIT);
    wait_until(&mut app, WAIT, || batches.borrow().len() == 3);
    assert_eq!(batches.borrow()[2], [FileWatchEvent::Rescan]);
    drop(sub);
    app.quit();
    app.run_until_parked();
}
