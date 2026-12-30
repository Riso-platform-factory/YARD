//! Real-filesystem symlink tests for C3 batch 4 (`c3-watch`, YARD #172 item 4).
//! Requires OS symlinks and real folder watching (`#[cfg(unix)]`).

#![cfg(unix)]

#[path = "support/file_watch.rs"]
#[allow(dead_code)]
mod support;

use gpui::{App, TestAppContext};
use std::{
    cell::RefCell,
    fs,
    os::unix::fs::symlink,
    path::PathBuf,
    rc::Rc,
    thread::{self, ThreadId},
    time::{Duration, Instant},
};
use support::{assert_stays, wait_until};
use yard_shell::{
    self as shell, Extension, FileWatchEvent, FileWatchRefusal, FileWatchSubscription,
};

type BatchLog = Rc<RefCell<Vec<(ThreadId, Vec<FileWatchEvent>)>>>;

/// Strictly shorter than both the 5-second retry/degraded check and the 30-second
/// healthy check so a passing wait proves native delivery on the target's folder.
const FAST_NATIVE_WAIT: Duration = Duration::from_secs(2);
const REAL_WAIT: Duration = Duration::from_secs(15);

fn init_shell_base(cx: &mut App) {
    yard_settings::init(cx);
    yard_i18n::init(cx);
    yard_i18n::set_system_locale_for_tests(cx, Some("en"));
    yard_ui::init(cx);
    yard_ui::bind_text_input_keys(cx);
    shell::init(cx);
    shell::bind_default_keys(cx);
}

fn watch_recording(
    ext: &Extension,
    cx: &mut App,
    path: PathBuf,
) -> (FileWatchSubscription, BatchLog) {
    let batches: BatchLog = Rc::new(RefCell::new(Vec::new()));
    let sink = batches.clone();
    let sub = ext
        .watch_file(cx, path, move |events, _| {
            sink.borrow_mut()
                .push((thread::current().id(), events.to_vec()));
        })
        .expect("watch registration must succeed");
    (sub, batches)
}

fn wait_until_ready(app: &mut TestAppContext, sub: &FileWatchSubscription, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    loop {
        app.run_until_parked();
        if app.read(|cx| shell::file_watch_ready_for_tests(cx, sub)) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for confirmed file-watch registration"
        );
        thread::sleep(Duration::from_millis(2));
    }
}

fn wait_until_quiet(
    app: &mut TestAppContext,
    batches: &BatchLog,
    quiet: Duration,
    timeout: Duration,
) -> usize {
    let deadline = Instant::now() + timeout;
    let mut count = batches.borrow().len();
    let mut quiet_since = Instant::now();
    loop {
        app.run_until_parked();
        let current = batches.borrow().len();
        if current != count {
            count = current;
            quiet_since = Instant::now();
        } else if quiet_since.elapsed() >= quiet {
            return count;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for file-watch batches to settle"
        );
        thread::sleep(Duration::from_millis(2));
    }
}

fn wait_until_all_ready(
    app: &mut TestAppContext,
    subs: &[FileWatchSubscription],
    timeout: Duration,
) {
    let deadline = Instant::now() + timeout;
    loop {
        app.run_until_parked();
        if app.read(|cx| {
            subs.iter()
                .all(|sub| shell::file_watch_ready_for_tests(cx, sub))
        }) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {} real file-watch subscriptions to confirm registration",
            subs.len()
        );
        thread::sleep(Duration::from_millis(2));
    }
}

fn expect_folder_limit_refused(app: &mut TestAppContext, ext: &Extension, path: PathBuf) {
    let batches: BatchLog = Rc::new(RefCell::new(Vec::new()));
    let sink = batches.clone();
    let result = app.update(|cx| {
        ext.watch_file(cx, path, move |events, _| {
            sink.borrow_mut()
                .push((thread::current().id(), events.to_vec()));
        })
    });
    match result {
        Err(err) => assert_eq!(err, FileWatchRefusal::FolderLimitReached),
        Ok(sub) => {
            wait_until(app, REAL_WAIT, || batches.borrow().len() == 1);
            assert_eq!(
                batches.borrow()[0].1,
                vec![FileWatchEvent::Refused(
                    FileWatchRefusal::FolderLimitReached
                )]
            );
            drop(sub);
        }
    }
}

#[gpui::test]
async fn symlink_target_edit_arrives_within_batch_window(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let temp = tempfile::tempdir().unwrap();
    let dir_a = temp.path().join("link-dir");
    let dir_b = temp.path().join("target-dir");
    fs::create_dir(&dir_a).unwrap();
    fs::create_dir(&dir_b).unwrap();

    let target = dir_b.join("real.note");
    fs::write(&target, b"initial").unwrap();
    let link = dir_a.join("alias.note");
    symlink(&target, &link).unwrap();

    let mut app = cx.new_app();
    let ext = app.update(|cx| {
        init_shell_base(cx);
        Extension::new(cx, "notes").unwrap()
    });

    let (sub, batches) = app.update(|cx| watch_recording(&ext, cx, link));
    wait_until_ready(&mut app, &sub, REAL_WAIT);
    let baseline = batches.borrow().len();

    // Editing the symlink target in another folder must arrive promptly, not on the safety check.
    fs::write(&target, b"updated-content-1").unwrap();
    wait_until(&mut app, FAST_NATIVE_WAIT, || {
        batches.borrow()[baseline..]
            .iter()
            .any(|(_, events)| events.contains(&FileWatchEvent::Changed))
    });

    let after_first = batches.borrow().len();
    fs::write(&target, b"updated-content-2").unwrap();
    wait_until(&mut app, FAST_NATIVE_WAIT, || {
        batches.borrow()[after_first..]
            .iter()
            .any(|(_, events)| events.contains(&FileWatchEvent::Changed))
    });

    drop(sub);
    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn retargeting_symlink_moves_target_watch_releases_old_and_delivers_new_at_once(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let temp = tempfile::tempdir().unwrap();
    let dir_a = temp.path().join("link-dir");
    let dir_b = temp.path().join("target-old");
    let dir_c = temp.path().join("target-new");
    fs::create_dir(&dir_a).unwrap();
    fs::create_dir(&dir_b).unwrap();
    fs::create_dir(&dir_c).unwrap();

    let target_b = dir_b.join("one.note");
    let target_c = dir_c.join("two.note");
    fs::write(&target_b, b"one").unwrap();
    fs::write(&target_c, b"two").unwrap();
    let link = dir_a.join("current.note");
    symlink(&target_b, &link).unwrap();

    let mut app = cx.new_app();
    let extensions = app.update(|cx| {
        init_shell_base(cx);
        [
            Extension::new(cx, "notes").unwrap(),
            Extension::new(cx, "rt-1").unwrap(),
            Extension::new(cx, "rt-2").unwrap(),
            Extension::new(cx, "rt-3").unwrap(),
            Extension::new(cx, "rt-4").unwrap(),
        ]
    });

    // Fill 254 other folders so `dir_a` + `dir_b` brings total physical folders to 256/256.
    let mut held = Vec::with_capacity(254);
    app.update(|cx| {
        for (ext_idx, ext) in extensions[1..].iter().enumerate() {
            let count = if ext_idx == 3 { 62 } else { 64 };
            for slot in 0..count {
                let dir = temp.path().join(format!("rt-pad-{ext_idx}-{slot}"));
                fs::create_dir(&dir).unwrap();
                let file = dir.join("pad.note");
                fs::write(&file, b"pad").unwrap();
                held.push(ext.watch_file(cx, file, |_, _| {}).unwrap());
            }
        }
    });
    wait_until_all_ready(&mut app, &held, REAL_WAIT);

    let (sub, batches) = app.update(|cx| watch_recording(&extensions[0], cx, link.clone()));
    wait_until_ready(&mut app, &sub, REAL_WAIT);
    let baseline = batches.borrow().len();

    fs::write(&target_b, b"one-edited").unwrap();
    wait_until(&mut app, FAST_NATIVE_WAIT, || {
        batches.borrow()[baseline..]
            .iter()
            .any(|(_, events)| events.contains(&FileWatchEvent::Changed))
    });

    // Retarget `link` from `target_b` (dir_b) to `target_c` (dir_c). Because we are at 256/256,
    // `dir_c` can only be natively watched promptly if `dir_b` was released.
    let tmp_link = dir_a.join(".current.note.tmp");
    symlink(&target_c, &tmp_link).unwrap();
    fs::rename(&tmp_link, &link).unwrap();
    let after_retarget_trigger = batches.borrow().len();
    wait_until(&mut app, FAST_NATIVE_WAIT, || {
        batches.borrow().len() > after_retarget_trigger
    });
    // Under load, FSEvents can split symlink creation and rename across callbacks.
    let settled = wait_until_quiet(&mut app, &batches, Duration::from_millis(300), REAL_WAIT);

    // Edits to the old target must no longer deliver events.
    fs::write(&target_b, b"old-target-ignored").unwrap();
    assert_stays(&mut app, Duration::from_millis(400), || {
        batches.borrow().len() == settled
    });

    // Edits to the new target must arrive within the normal batch window.
    fs::write(&target_c, b"new-target-edit").unwrap();
    wait_until(&mut app, FAST_NATIVE_WAIT, || {
        batches.borrow()[settled..]
            .iter()
            .any(|(_, events)| events.contains(&FileWatchEvent::Changed))
    });

    drop(sub);
    drop(held);
    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn cyclic_broken_and_deep_chain_symlinks_do_not_loop_or_crash_and_stay_alive(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("edge-links");
    let target_dir = temp.path().join("edge-targets");
    fs::create_dir(&dir).unwrap();
    fs::create_dir(&target_dir).unwrap();

    // 1. Cyclic symlink pair.
    let loop_a = dir.join("loop-a.note");
    let loop_b = dir.join("loop-b.note");
    symlink(&loop_b, &loop_a).unwrap();
    symlink(&loop_a, &loop_b).unwrap();

    // 2. Broken symlink.
    let broken_target = target_dir.join("missing.note");
    let broken_link = dir.join("broken.note");
    symlink(&broken_target, &broken_link).unwrap();

    // 3. Chain longer than 8 hops (10 hops).
    let final_file = target_dir.join("final.note");
    fs::write(&final_file, b"deep-initial").unwrap();
    let mut prev = final_file;
    for hop in (1..=10).rev() {
        let link_path = dir.join(format!("hop-{hop}.note"));
        symlink(&prev, &link_path).unwrap();
        prev = link_path;
    }
    let chain_head = prev;

    let mut app = cx.new_app();
    let ext = app.update(|cx| {
        init_shell_base(cx);
        Extension::new(cx, "notes").unwrap()
    });

    let (loop_sub, loop_batches) = app.update(|cx| watch_recording(&ext, cx, loop_a.clone()));
    let (broken_sub, broken_batches) =
        app.update(|cx| watch_recording(&ext, cx, broken_link.clone()));
    let (chain_sub, chain_batches) = app.update(|cx| watch_recording(&ext, cx, chain_head.clone()));

    wait_until_ready(&mut app, &loop_sub, REAL_WAIT);
    wait_until_ready(&mut app, &broken_sub, REAL_WAIT);
    wait_until_ready(&mut app, &chain_sub, REAL_WAIT);

    for batch_log in [&loop_batches, &broken_batches, &chain_batches] {
        assert!(batch_log.borrow().iter().all(|(_, events)| {
            !events.iter().any(|e| {
                matches!(
                    e,
                    FileWatchEvent::Refused(_) | FileWatchEvent::FolderRemoved
                )
            })
        }));
    }

    // Replacing the cyclic link with a real file proves the watch stayed alive.
    fs::remove_file(&loop_a).unwrap();
    fs::write(&loop_a, b"now-a-file").unwrap();
    wait_until(&mut app, REAL_WAIT, || {
        loop_batches
            .borrow()
            .iter()
            .any(|(_, events)| events.contains(&FileWatchEvent::Changed))
    });

    // Replacing the broken link target proves the broken-link watch stayed alive.
    fs::remove_file(&broken_link).unwrap();
    fs::write(&broken_link, b"recreated-broken").unwrap();
    wait_until(&mut app, REAL_WAIT, || {
        broken_batches
            .borrow()
            .iter()
            .any(|(_, events)| events.contains(&FileWatchEvent::Changed))
    });

    // Replacing the chain head proves the >8-hop watch stayed alive.
    fs::remove_file(&chain_head).unwrap();
    fs::write(&chain_head, b"recreated-head").unwrap();
    wait_until(&mut app, REAL_WAIT, || {
        chain_batches
            .borrow()
            .iter()
            .any(|(_, events)| events.contains(&FileWatchEvent::Changed))
    });

    drop(loop_sub);
    drop(broken_sub);
    drop(chain_sub);
    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn two_symlinks_to_same_target_folder_count_once_and_free_on_drop(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let temp = tempfile::tempdir().unwrap();
    let dir_a = temp.path().join("sym-dir-a");
    let dir_b = temp.path().join("sym-dir-b");
    let target_dir = temp.path().join("shared-target-dir");
    fs::create_dir(&dir_a).unwrap();
    fs::create_dir(&dir_b).unwrap();
    fs::create_dir(&target_dir).unwrap();

    let target = target_dir.join("shared.note");
    fs::write(&target, b"initial").unwrap();
    let link_a = dir_a.join("a.note");
    let link_b = dir_b.join("b.note");
    symlink(&target, &link_a).unwrap();
    symlink(&target, &link_b).unwrap();

    let mut app = cx.new_app();
    let extensions = app.update(|cx| {
        init_shell_base(cx);
        [
            Extension::new(cx, "notes").unwrap(),
            Extension::new(cx, "lim-1").unwrap(),
            Extension::new(cx, "lim-2").unwrap(),
            Extension::new(cx, "lim-3").unwrap(),
            Extension::new(cx, "lim-4").unwrap(),
        ]
    });

    // 253 dummy folders + dir_a + dir_b + shared target_dir = 256 physical folders.
    let mut held = Vec::with_capacity(253);
    app.update(|cx| {
        for (ext_idx, ext) in extensions[1..].iter().enumerate() {
            let count = if ext_idx == 3 { 61 } else { 64 };
            for slot in 0..count {
                let dir = temp.path().join(format!("sym-pad-{ext_idx}-{slot}"));
                fs::create_dir(&dir).unwrap();
                let file = dir.join("doc.note");
                fs::write(&file, b"pad").unwrap();
                held.push(ext.watch_file(cx, file, |_, _| {}).unwrap());
            }
        }
    });
    wait_until_all_ready(&mut app, &held, REAL_WAIT);

    let (sub_a, batches_a) = app.update(|cx| watch_recording(&extensions[0], cx, link_a));
    let (sub_b, batches_b) = app.update(|cx| watch_recording(&extensions[0], cx, link_b));
    wait_until_ready(&mut app, &sub_a, REAL_WAIT);
    wait_until_ready(&mut app, &sub_b, REAL_WAIT);

    // Both links share the single watched target folder and receive fast edits.
    fs::write(&target, b"edited-shared").unwrap();
    wait_until(&mut app, FAST_NATIVE_WAIT, || {
        batches_a
            .borrow()
            .iter()
            .any(|(_, events)| events.contains(&FileWatchEvent::Changed))
            && batches_b
                .borrow()
                .iter()
                .any(|(_, events)| events.contains(&FileWatchEvent::Changed))
    });

    // Folder 257 must be refused.
    let extra_dir = temp.path().join("sym-extra-257");
    fs::create_dir(&extra_dir).unwrap();
    let extra_file = extra_dir.join("doc.note");
    fs::write(&extra_file, b"extra").unwrap();
    expect_folder_limit_refused(&mut app, &extensions[0], extra_file);

    // Dropping both links frees dir_a, dir_b, and target_dir (3 distinct folder slots).
    drop(sub_a);
    drop(sub_b);
    let mut freed = Vec::with_capacity(3);
    for idx in 0..3 {
        let dir = temp.path().join(format!("sym-freed-{idx}"));
        fs::create_dir(&dir).unwrap();
        let file = dir.join("doc.note");
        fs::write(&file, b"freed").unwrap();
        let (sub, _) = app.update(|cx| watch_recording(&extensions[0], cx, file));
        freed.push(sub);
    }
    wait_until_all_ready(&mut app, &freed, REAL_WAIT);

    // A 4th new folder must still be refused (exactly 3 slots were freed).
    let fourth_dir = temp.path().join("sym-freed-overflow");
    fs::create_dir(&fourth_dir).unwrap();
    let fourth_file = fourth_dir.join("doc.note");
    fs::write(&fourth_file, b"overflow").unwrap();
    expect_folder_limit_refused(&mut app, &extensions[0], fourth_file);

    drop(freed);
    drop(held);
    app.quit();
    app.run_until_parked();
}

#[gpui::test]
async fn symlink_when_folder_limit_full_skips_target_watch_and_works_on_five_second_check(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let temp = tempfile::tempdir().unwrap();

    let mut app = cx.new_app();
    let extensions = app.update(|cx| {
        init_shell_base(cx);
        [
            Extension::new(cx, "notes").unwrap(),
            Extension::new(cx, "cap-1").unwrap(),
            Extension::new(cx, "cap-2").unwrap(),
            Extension::new(cx, "cap-3").unwrap(),
            Extension::new(cx, "cap-4").unwrap(),
        ]
    });

    // Reserve all 256 folder slots; `link_dir` is folder #0 so it is already reserved.
    let mut link_dir = PathBuf::new();
    let mut held = Vec::with_capacity(256);
    app.update(|cx| {
        for (ext_idx, ext) in extensions[1..].iter().enumerate() {
            for slot in 0..64 {
                let dir = temp.path().join(format!("full-sym-{ext_idx}-{slot}"));
                fs::create_dir(&dir).unwrap();
                if ext_idx == 0 && slot == 0 {
                    link_dir = dir.clone();
                }
                let file = dir.join("doc.note");
                fs::write(&file, b"pad").unwrap();
                held.push(ext.watch_file(cx, file, |_, _| {}).unwrap());
            }
        }
    });
    wait_until_all_ready(&mut app, &held, REAL_WAIT);

    // 257th physical folder holds the symlink target.
    let target_dir = temp.path().join("full-sym-target-257");
    fs::create_dir(&target_dir).unwrap();
    let target = target_dir.join("target.note");
    fs::write(&target, b"initial").unwrap();
    let link = link_dir.join("link.note");
    symlink(&target, &link).unwrap();

    // Must NOT be refused; target folder is skipped and watch falls back to the 5-second check.
    let (sub, batches) = app.update(|cx| watch_recording(&extensions[0], cx, link));
    wait_until_ready(&mut app, &sub, REAL_WAIT);
    let baseline = batches.borrow().len();

    fs::write(&target, b"edited-while-full").unwrap();
    // Should arrive via the 5-second check (well before 12 s, and not refused).
    wait_until(&mut app, Duration::from_secs(12), || {
        batches.borrow()[baseline..]
            .iter()
            .any(|(_, events)| events.contains(&FileWatchEvent::Changed))
    });
    assert!(batches.borrow().iter().all(|(_, events)| {
        !events
            .iter()
            .any(|e| matches!(e, FileWatchEvent::Refused(_)))
    }));

    drop(sub);
    drop(held);
    app.quit();
    app.run_until_parked();
}
