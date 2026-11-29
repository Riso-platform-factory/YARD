use gpui::{App, TestAppContext};
use std::{cell::RefCell, path::PathBuf, rc::Rc};
use yard_shell::{self as shell, Extension};

type Calls = Rc<RefCell<Vec<(&'static str, Vec<PathBuf>)>>>;

fn register(cx: &mut App, name: &'static str, extensions: &[&str], calls: &Calls) -> Extension {
    let extension = Extension::new(cx, name).unwrap();
    let calls = calls.clone();
    extension.on_open_files(cx, extensions, move |paths, _| {
        calls.borrow_mut().push((name, paths.to_vec()));
    });
    extension
}

#[gpui::test]
fn each_owner_receives_one_ordered_batch_including_nonexistent_and_uppercase_paths(
    cx: &mut TestAppContext,
) {
    let folder = tempfile::tempdir().unwrap();
    let first = folder.path().join("NOTE.LABNOTE");
    let second = folder.path().join("sidecar.labtext");
    let third = folder.path().join("new.ln");
    let directory = folder.path().join("folder");
    std::fs::create_dir(&directory).unwrap();
    let calls = Calls::default();
    cx.update(|cx| {
        yard_ui::init(cx);
        let _notes = register(cx, "notes", &["LabNote", "ln"], &calls);
        let _text = register(cx, "text", &["labtext"], &calls);
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
        shell::open_files(
            cx,
            vec![
                first.clone(),
                second.clone(),
                directory,
                third.clone(),
                folder.path().join("new.unclaimed"),
            ],
        );
    });
    cx.run_until_parked();
    let mut actual = calls.borrow().clone();
    actual.sort_by_key(|(name, _)| *name);
    assert_eq!(
        actual,
        [("notes", vec![first, third]), ("text", vec![second])]
    );
}

#[gpui::test]
fn batches_wait_for_files_ready_even_after_extensions_loaded(cx: &mut TestAppContext) {
    assert_queued_batches(cx, shell::extensions_loaded, shell::files_ready);
}

#[gpui::test]
fn batches_wait_for_extensions_even_after_files_ready(cx: &mut TestAppContext) {
    assert_queued_batches(cx, shell::files_ready, shell::extensions_loaded);
}

fn assert_queued_batches(
    cx: &mut TestAppContext,
    first_signal: fn(&mut App),
    second_signal: fn(&mut App),
) {
    let folder = tempfile::tempdir().unwrap();
    let first = folder.path().join("first.labnote");
    let second = folder.path().join("second.labnote");
    let third = folder.path().join("third.labnote");
    let calls = Calls::default();
    cx.update(|cx| {
        yard_ui::init(cx);
        shell::open_files(cx, vec![first.clone(), second.clone()]);
    });
    cx.run_until_parked();
    let _notes = cx.update(|cx| {
        let notes = register(cx, "notes", &["labnote"], &calls);
        first_signal(cx);
        shell::open_files(cx, vec![third.clone()]);
        notes
    });
    cx.run_until_parked();
    assert!(calls.borrow().is_empty());
    cx.update(second_signal);
    cx.run_until_parked();
    cx.update(|cx| {
        first_signal(cx);
        second_signal(cx);
    });
    cx.run_until_parked();
    assert_eq!(
        *calls.borrow(),
        [("notes", vec![first, second]), ("notes", vec![third])]
    );
}

#[gpui::test]
fn duplicate_claims_and_second_registrations_leave_the_first_handler_in_place(
    cx: &mut TestAppContext,
) {
    let folder = tempfile::tempdir().unwrap();
    let original = folder.path().join("original.labnote");
    let unclaimed = folder.path().join("second.again");
    let calls = Calls::default();
    cx.update(|cx| {
        yard_ui::init(cx);
        let notes = register(cx, "notes", &["labnote"], &calls);
        let _duplicate = register(cx, "duplicate", &["LABNOTE"], &calls);
        notes.on_open_files(cx, &["again"], |_, _| panic!("the second registration ran"));
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
        shell::open_files(cx, vec![original.clone(), unclaimed]);
    });
    cx.run_until_parked();
    assert_eq!(*calls.borrow(), [("notes", vec![original])]);
}

#[gpui::test]
fn reentrant_open_runs_once_after_every_handler_in_the_current_batch(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    let first = folder.path().join("first.labnote");
    let second = folder.path().join("second.labtext");
    let nested = folder.path().join("nested.labnote");
    let calls = Calls::default();
    cx.update(|cx| {
        yard_ui::init(cx);
        let notes = Extension::new(cx, "notes").unwrap();
        let received = calls.clone();
        let nested = nested.clone();
        let first = first.clone();
        notes.on_open_files(cx, &["labnote"], move |paths, cx| {
            received.borrow_mut().push(("notes", paths.to_vec()));
            if paths == [first.clone()] {
                shell::open_files(cx, vec![nested.clone()]);
                assert!(
                    !received
                        .borrow()
                        .iter()
                        .any(|(_, paths)| paths.contains(&nested))
                );
            }
        });
        let _text = register(cx, "text", &["labtext"], &calls);
        shell::extensions_loaded(cx);
        shell::files_ready(cx);
    });
    cx.update(|cx| shell::open_files(cx, vec![first.clone(), second.clone()]));
    cx.run_until_parked();
    let calls = calls.borrow();
    assert_eq!(calls.len(), 3);
    assert_eq!(calls[2], ("notes", vec![nested]));
    assert!(calls[..2].contains(&("notes", vec![first])));
    assert!(calls[..2].contains(&("text", vec![second])));
}
