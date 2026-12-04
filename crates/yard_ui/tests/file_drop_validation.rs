#![cfg(feature = "dev")]

#[path = "support/file_drop.rs"]
mod support;

use futures::channel::oneshot;
use gpui::{TestAppContext, px, size};
use std::{
    fs, io,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use support::{CHOOSE, LABEL, Target, draw, enter, init, status_text, submit};
use yard_ui::drag_drop::FileDropTarget;

#[gpui::test]
fn hover_and_oversized_drop_never_probe_metadata(cx: &mut TestAppContext) {
    init(cx);
    let calls = Arc::new(AtomicUsize::new(0));
    let probe_calls = calls.clone();
    let target = Target::new(
        cx,
        FileDropTarget::new("artwork", LABEL)
            .with_suffixes([".png"])
            .with_metadata_probe(move |path| {
                probe_calls.fetch_add(1, Ordering::SeqCst);
                Box::pin(async move { fs::metadata(path) })
            }),
    );
    let fixture = tempfile::tempdir().unwrap();
    let paths: Vec<_> = (0..257)
        .map(|index| fixture.path().join(format!("{index}.png")))
        .collect();
    let mut visual = target.show(cx);
    enter(&mut visual, &paths[..1]);
    assert_eq!(status_text(&target, &mut visual), "Release to drop files");
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    visual.simulate_event(gpui::FileDropEvent::Exited);
    draw(&mut visual);

    enter(&mut visual, &paths);
    submit(&mut visual);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(target.batches.borrow().is_empty());
    assert_eq!(status_text(&target, &mut visual), "Too many files");
}

#[gpui::test]
fn pending_background_validation_allows_redraw_and_times_out(cx: &mut TestAppContext) {
    init(cx);
    let deadline = Duration::from_secs(1);
    let fixture = tempfile::tempdir().unwrap();
    let path = fixture.path().join("picture.png");
    fs::write(&path, []).unwrap();
    let metadata = fs::metadata(&path).unwrap();
    let (release, held) = oneshot::channel();
    let held = Arc::new(Mutex::new(Some(held)));
    let started = Arc::new(AtomicUsize::new(0));
    let probe_started = started.clone();
    let app = cx.background_executor.clone();
    let target = Target::new(
        cx,
        FileDropTarget::new("artwork", LABEL)
            .with_validation_timeout(deadline)
            .with_metadata_probe(move |_| {
                assert!(
                    !app.is_main_thread(),
                    "metadata probe started on the UI queue"
                );
                let response = held.lock().unwrap().take().expect("one metadata lookup");
                let started = probe_started.clone();
                let app = app.clone();
                Box::pin(async move {
                    assert!(!app.is_main_thread(), "metadata probe ran on the UI queue");
                    started.fetch_add(1, Ordering::SeqCst);
                    response.await.map_err(io::Error::other)
                })
            }),
    );
    let mut visual = target.show(cx);
    enter(&mut visual, &[path]);
    assert_eq!(started.load(Ordering::SeqCst), 0, "hover did no lookup");
    submit(&mut visual);
    assert_eq!(started.load(Ordering::SeqCst), 1);
    assert!(target.batches.borrow().is_empty());

    let new_size = size(px(380.), px(240.));
    visual.simulate_resize(new_size);
    draw(&mut visual);
    assert_eq!(visual.update(|window, _| window.viewport_size()), new_size);
    assert!(visual.debug_bounds(CHOOSE).is_some());

    cx.background_executor.advance_clock(deadline / 2);
    assert_ne!(
        status_text(&target, &mut visual),
        "File validation timed out"
    );
    cx.background_executor.advance_clock(deadline);
    draw(&mut visual);
    let refusal = "File validation timed out";
    assert_eq!(status_text(&target, &mut visual), refusal);
    assert!(target.batches.borrow().is_empty());

    let _ = release.send(metadata);
    draw(&mut visual);
    assert_eq!(status_text(&target, &mut visual), refusal);
    assert!(target.batches.borrow().is_empty());
}
