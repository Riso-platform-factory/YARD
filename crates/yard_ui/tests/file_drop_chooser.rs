#[path = "support/file_drop.rs"]
mod support;

use gpui::{App, Modifiers, TestAppContext};
use std::{cell::RefCell, fs, path::PathBuf, rc::Rc};
use support::{
    CHOOSE, Host, LABEL, SUFFIX_REASON, Target, draw, drop_point, enter, init, status_text, submit,
};
use yard_ui::{FileDialogError, drag_drop::FileDropTarget};

#[gpui::test]
fn chooser_shares_drop_validation_and_delivery(cx: &mut TestAppContext) {
    init(cx);
    let answer = Rc::new(RefCell::new(None));
    let chooser_answer = answer.clone();
    let target = Target::new(
        cx,
        FileDropTarget::new("artwork", LABEL)
            .with_suffixes([".png", ".jpg"])
            .with_chooser(move |options, cx, reply| {
                assert!(options.files);
                assert!(!options.directories);
                assert!(options.multiple);
                let paths = chooser_answer
                    .borrow_mut()
                    .take()
                    .expect("one chooser request");
                cx.defer(move |cx| reply(Ok(paths), cx));
            }),
    );
    let mut visual = target.show(cx);
    let button = visual
        .debug_bounds(CHOOSE)
        .expect("Choose files button")
        .center();
    let fixture = tempfile::tempdir().unwrap();
    let a = fixture.path().join("z.PNG");
    let b = fixture.path().join("a.jpg");
    let wrong = fixture.path().join("private-name.txt");
    for path in [&a, &b, &wrong] {
        fs::write(path, []).unwrap();
    }

    let choose = |visual: &mut gpui::VisualTestContext, selection| {
        assert!(answer.replace(Some(selection)).is_none());
        visual.simulate_click(button, Modifiers::default());
        draw(visual);
        assert!(answer.borrow().is_none(), "the button invoked the chooser");
    };

    choose(&mut visual, None);
    assert!(target.batches.borrow().is_empty());
    choose(&mut visual, Some(vec![a.clone(), wrong.clone()]));
    assert!(
        target.batches.borrow().is_empty(),
        "a mixed selection is refused whole"
    );
    assert_eq!(status_text(&target, &mut visual), SUFFIX_REASON);
    enter(&mut visual, &[a.clone(), wrong]);
    submit(&mut visual);
    assert_eq!(status_text(&target, &mut visual), SUFFIX_REASON);
    assert!(target.batches.borrow().is_empty());

    let expected = vec![a, b];
    choose(&mut visual, Some(expected.clone()));
    assert_eq!(
        target.batches.borrow().as_slice(),
        std::slice::from_ref(&expected)
    );
    let chooser_result = status_text(&target, &mut visual);
    enter(&mut visual, &expected);
    submit(&mut visual);
    assert_eq!(status_text(&target, &mut visual), chooser_result);
    assert_eq!(
        target.batches.borrow().as_slice(),
        &[expected.clone(), expected]
    );
}

type ChooserReply = Box<dyn FnOnce(Result<Option<Vec<PathBuf>>, FileDialogError>, &mut App)>;

#[gpui::test]
fn chooser_reply_after_unmount_is_ignored(cx: &mut TestAppContext) {
    init(cx);
    let pending = Rc::new(RefCell::new(None::<ChooserReply>));
    let picker = pending.clone();
    let target = Target::new(
        cx,
        FileDropTarget::new("artwork", LABEL).with_chooser(move |_, _, reply| {
            assert!(picker.replace(Some(reply)).is_none());
        }),
    );
    let fixture = tempfile::tempdir().unwrap();
    let file = fixture.path().join("picture.png");
    fs::write(&file, []).unwrap();
    let mut visual = target.show(cx);
    let button = drop_point(&mut visual, CHOOSE);
    let idle = status_text(&target, &mut visual);
    visual.simulate_click(button, Modifiers::default());
    let reply = pending.borrow_mut().take().expect("chooser invoked");
    let host = visual.update(|window, _| window.root::<Host>().unwrap().unwrap());

    visual.update(|_, cx| {
        host.update(cx, |host, cx| {
            host.0 = None;
            cx.notify();
        });
    });
    draw(&mut visual);
    assert!(visual.debug_bounds(CHOOSE).is_none());

    visual.update(|_, cx| reply(Ok(Some(vec![file])), cx));
    draw(&mut visual);
    assert!(
        target.batches.borrow().is_empty(),
        "unmounted target emitted"
    );

    visual.update(|_, cx| {
        host.update(cx, |host, cx| {
            host.0 = Some(target.entity.clone().into());
            cx.notify();
        });
    });
    draw(&mut visual);
    assert!(visual.debug_bounds(CHOOSE).is_some());
    assert_eq!(status_text(&target, &mut visual), idle);
}

#[gpui::test]
fn folder_enabled_target_has_separate_file_and_folder_choosers(cx: &mut TestAppContext) {
    init(cx);
    let requests = Rc::new(RefCell::new(Vec::new()));
    let picker_requests = requests.clone();
    let answer = Rc::new(RefCell::new(None));
    let picker_answer = answer.clone();
    let target = Target::new(
        cx,
        FileDropTarget::new("artwork", LABEL)
            .with_folders(true)
            .with_suffixes([".png"])
            .with_chooser(move |options, cx, reply| {
                picker_requests
                    .borrow_mut()
                    .push((options.files, options.directories));
                let paths = picker_answer.borrow_mut().take().expect("injected answer");
                cx.defer(move |cx| reply(Ok(Some(paths)), cx));
            }),
    );
    let fixture = tempfile::tempdir().unwrap();
    let file = fixture.path().join("picture.PNG");
    let wrong = fixture.path().join("picture.txt");
    let folder = fixture.path().join("folder");
    fs::write(&file, []).unwrap();
    fs::write(&wrong, []).unwrap();
    fs::create_dir(&folder).unwrap();
    let mut visual = target.show(cx);
    let file_button = drop_point(&mut visual, CHOOSE);
    let folder_button = drop_point(&mut visual, "artwork/choose-folder");
    assert_ne!(file_button, folder_button);
    let update = visual.update(|window, cx| target.entity.read(cx).debug_a11y_snapshot(window, cx));
    for label in ["Choose files", "Choose folder"] {
        assert!(
            update.nodes.iter().any(|(_, node)| {
                node.role() == gpui::Role::Button && node.label() == Some(label)
            })
        );
    }

    let choose = |visual: &mut gpui::VisualTestContext, button, paths| {
        assert!(answer.replace(Some(paths)).is_none());
        visual.simulate_click(button, Modifiers::default());
        draw(visual);
        assert!(answer.borrow().is_none(), "the button invoked the chooser");
    };
    for button in [file_button, folder_button] {
        choose(&mut visual, button, vec![wrong.clone()]);
        assert!(target.batches.borrow().is_empty());
        assert_eq!(status_text(&target, &mut visual), SUFFIX_REASON);
    }
    choose(&mut visual, file_button, vec![file.clone()]);
    assert_eq!(status_text(&target, &mut visual), "Files accepted");
    choose(&mut visual, folder_button, vec![folder.clone()]);
    assert_eq!(status_text(&target, &mut visual), "Files accepted");
    assert_eq!(
        target.batches.borrow().as_slice(),
        &[vec![file], vec![folder]]
    );
    assert_eq!(
        requests.borrow().as_slice(),
        &[(true, false), (false, true), (true, false), (false, true)]
    );
}
