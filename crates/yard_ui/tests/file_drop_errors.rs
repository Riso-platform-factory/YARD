#[path = "support/file_drop.rs"]
#[expect(
    dead_code,
    reason = "the shared fixture also defines the suffix refusal text and drop helpers"
)]
mod support;

use gpui::{
    App, Modifiers, TestAppContext, VisualTestContext,
    accesskit::{Live, Role},
};
use serde_json::json;
use std::{cell::RefCell, fs, path::PathBuf, rc::Rc};
use support::{CHOOSE, Host, LABEL, Target, draw, drop_point, init, status_text};
use yard_settings::WriteOutcome;
use yard_ui::{FileDialogError, drag_drop::FileDropTarget};

const UNAVAILABLE_EN: &str = "No file chooser is available. On Linux, install xdg-desktop-portal and the backend for your desktop.";
const UNAVAILABLE_VI: &str = "Không có hộp thoại chọn tệp. Trên Linux, hãy cài xdg-desktop-portal và backend cho môi trường desktop của bạn.";
const FAILED_EN: &str = "The file chooser could not be opened.";
const FAILED_VI: &str = "Không thể mở hộp thoại chọn tệp.";
const CANCELLED_EN: &str = "File selection cancelled";

type ChooserResult = Result<Option<Vec<PathBuf>>, FileDialogError>;
type QueuedAnswer = Rc<RefCell<Option<ChooserResult>>>;
type ChooserReply = Box<dyn FnOnce(ChooserResult, &mut App)>;

fn init_with_settings(cx: &mut TestAppContext) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(&path, "{}").unwrap();
    init(cx);
    cx.update(|cx| {
        yard_settings::load(cx, path);
    });
    dir
}

fn set_language(cx: &mut TestAppContext, tag: &str) {
    let task = cx.update(|cx| yard_settings::write_value(cx, "language", "locale", json!(tag)));
    let slot = Rc::new(RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    assert_eq!(slot.borrow_mut().take(), Some(WriteOutcome::Written));
}

fn polite_status_node_id(
    target: &Target,
    visual: &mut VisualTestContext,
    expected: &str,
) -> gpui::accesskit::NodeId {
    let update = visual.update(|window, cx| target.entity.read(cx).debug_a11y_snapshot(window, cx));
    let (id, node) = update
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Role::Status)
        .expect("accessible status node");
    assert_eq!(node.live(), Some(Live::Polite));
    assert_eq!(
        node.label(),
        Some(expected),
        "expected status label {expected:?}: {update:?}"
    );
    assert_eq!(
        node.value(),
        Some(expected),
        "expected status value {expected:?}: {update:?}"
    );
    *id
}

fn assert_polite_status(target: &Target, visual: &mut VisualTestContext, expected: &str) {
    let _ = polite_status_node_id(target, visual, expected);
}

#[gpui::test]
fn bound_chooser_unavailable_shows_message_without_emitting_and_later_choice_replaces_it(
    cx: &mut TestAppContext,
) {
    let _settings_dir = init_with_settings(cx);
    set_language(cx, "en");
    let next_answer: QueuedAnswer = Rc::new(RefCell::new(None));
    let picker_answer = next_answer.clone();
    let target = Target::new(
        cx,
        FileDropTarget::new("artwork", LABEL).with_chooser(move |_, cx, reply| {
            let answer = picker_answer
                .borrow_mut()
                .take()
                .expect("one queued chooser answer");
            cx.defer(move |cx| reply(answer, cx));
        }),
    );
    let fixture = tempfile::tempdir().unwrap();
    let file = fixture.path().join("picture.png");
    fs::write(&file, []).unwrap();
    let mut visual = target.show(cx);
    let button = drop_point(&mut visual, CHOOSE);

    *next_answer.borrow_mut() = Some(Err(FileDialogError::Unavailable));
    visual.simulate_click(button, Modifiers::default());
    draw(&mut visual);
    assert!(
        target.batches.borrow().is_empty(),
        "Unavailable must not emit FilesDropped"
    );
    assert_polite_status(&target, &mut visual, UNAVAILABLE_EN);
    let message = visual.update(|_, cx| FileDialogError::Unavailable.message(cx));
    assert_eq!(message.as_ref(), UNAVAILABLE_EN);

    *next_answer.borrow_mut() = Some(Ok(None));
    visual.simulate_click(button, Modifiers::default());
    draw(&mut visual);
    assert!(
        target.batches.borrow().is_empty(),
        "Ok(None) must not emit FilesDropped"
    );
    assert_polite_status(&target, &mut visual, CANCELLED_EN);

    *next_answer.borrow_mut() = Some(Ok(Some(vec![file.clone()])));
    visual.simulate_click(button, Modifiers::default());
    draw(&mut visual);
    assert_eq!(target.batches.borrow().as_slice(), &[vec![file]]);
    assert_polite_status(&target, &mut visual, "Files accepted");
}

#[gpui::test]
fn bound_chooser_failed_shows_message_without_emitting_and_later_choice_replaces_it(
    cx: &mut TestAppContext,
) {
    let _settings_dir = init_with_settings(cx);
    set_language(cx, "en");
    let next_answer: QueuedAnswer = Rc::new(RefCell::new(None));
    let picker_answer = next_answer.clone();
    let target = Target::new(
        cx,
        FileDropTarget::new("artwork", LABEL).with_chooser(move |_, cx, reply| {
            let answer = picker_answer
                .borrow_mut()
                .take()
                .expect("one queued chooser answer");
            cx.defer(move |cx| reply(answer, cx));
        }),
    );
    let fixture = tempfile::tempdir().unwrap();
    let file = fixture.path().join("picture.png");
    fs::write(&file, []).unwrap();
    let mut visual = target.show(cx);
    let button = drop_point(&mut visual, CHOOSE);

    *next_answer.borrow_mut() = Some(Err(FileDialogError::Failed));
    visual.simulate_click(button, Modifiers::default());
    draw(&mut visual);
    assert!(
        target.batches.borrow().is_empty(),
        "Failed must not emit FilesDropped"
    );
    assert_polite_status(&target, &mut visual, FAILED_EN);
    let message = visual.update(|_, cx| FileDialogError::Failed.message(cx));
    assert_eq!(message.as_ref(), FAILED_EN);

    *next_answer.borrow_mut() = Some(Ok(Some(vec![file.clone()])));
    visual.simulate_click(button, Modifiers::default());
    draw(&mut visual);
    assert_eq!(target.batches.borrow().as_slice(), &[vec![file]]);
    assert_polite_status(&target, &mut visual, "Files accepted");
}

#[gpui::test]
fn bound_chooser_error_follows_vietnamese_language_switch(cx: &mut TestAppContext) {
    let _settings_dir = init_with_settings(cx);
    set_language(cx, "vi");
    let next_answer: QueuedAnswer = Rc::new(RefCell::new(None));
    let picker_answer = next_answer.clone();
    let target = Target::new(
        cx,
        FileDropTarget::new("artwork", LABEL).with_chooser(move |_, cx, reply| {
            let answer = picker_answer
                .borrow_mut()
                .take()
                .expect("one queued chooser answer");
            cx.defer(move |cx| reply(answer, cx));
        }),
    );
    let mut visual = target.show(cx);
    let button = drop_point(&mut visual, CHOOSE);

    *next_answer.borrow_mut() = Some(Err(FileDialogError::Unavailable));
    visual.simulate_click(button, Modifiers::default());
    draw(&mut visual);
    assert!(target.batches.borrow().is_empty());
    assert_polite_status(&target, &mut visual, UNAVAILABLE_VI);

    *next_answer.borrow_mut() = Some(Err(FileDialogError::Failed));
    visual.simulate_click(button, Modifiers::default());
    draw(&mut visual);
    assert!(target.batches.borrow().is_empty());
    assert_polite_status(&target, &mut visual, FAILED_VI);
}

#[gpui::test]
fn bound_chooser_error_reply_after_unmount_is_ignored(cx: &mut TestAppContext) {
    init(cx);
    for error in [FileDialogError::Unavailable, FileDialogError::Failed] {
        let pending = Rc::new(RefCell::new(None::<ChooserReply>));
        let picker = pending.clone();
        let target = Target::new(
            cx,
            FileDropTarget::new("artwork", LABEL).with_chooser(move |_, _, reply| {
                assert!(picker.replace(Some(reply)).is_none());
            }),
        );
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

        visual.update(|_, cx| reply(Err(error), cx));
        draw(&mut visual);
        assert!(
            target.batches.borrow().is_empty(),
            "unmounted target emitted on {error:?}"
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
}

#[gpui::test]
fn repeated_identical_dialog_errors_use_distinct_status_nodes(cx: &mut TestAppContext) {
    let _settings_dir = init_with_settings(cx);
    set_language(cx, "en");
    let next_answer: QueuedAnswer = Rc::new(RefCell::new(None));
    let picker_answer = next_answer.clone();
    let target = Target::new(
        cx,
        FileDropTarget::new("artwork", LABEL).with_chooser(move |_, cx, reply| {
            let answer = picker_answer
                .borrow_mut()
                .take()
                .expect("one queued chooser answer");
            cx.defer(move |cx| reply(answer, cx));
        }),
    );
    let mut visual = target.show(cx);
    let button = drop_point(&mut visual, CHOOSE);

    for (error, expected) in [
        (FileDialogError::Unavailable, UNAVAILABLE_EN),
        (FileDialogError::Failed, FAILED_EN),
    ] {
        *next_answer.borrow_mut() = Some(Err(error));
        visual.simulate_click(button, Modifiers::default());
        draw(&mut visual);
        let first_id = polite_status_node_id(&target, &mut visual, expected);

        *next_answer.borrow_mut() = Some(Err(error));
        visual.simulate_click(button, Modifiers::default());
        draw(&mut visual);
        let second_id = polite_status_node_id(&target, &mut visual, expected);

        assert_ne!(
            first_id, second_id,
            "repeated {error:?} must publish a new status node so it is announced again"
        );
        assert!(target.batches.borrow().is_empty());
    }
}

#[gpui::test]
fn displayed_dialog_error_updates_after_language_switch(cx: &mut TestAppContext) {
    let _settings_dir = init_with_settings(cx);
    set_language(cx, "en");
    let next_answer: QueuedAnswer = Rc::new(RefCell::new(None));
    let picker_answer = next_answer.clone();
    let target = Target::new(
        cx,
        FileDropTarget::new("artwork", LABEL).with_chooser(move |_, cx, reply| {
            let answer = picker_answer
                .borrow_mut()
                .take()
                .expect("one queued chooser answer");
            cx.defer(move |cx| reply(answer, cx));
        }),
    );
    let mut visual = target.show(cx);
    let button = drop_point(&mut visual, CHOOSE);

    *next_answer.borrow_mut() = Some(Err(FileDialogError::Unavailable));
    visual.simulate_click(button, Modifiers::default());
    draw(&mut visual);
    assert_polite_status(&target, &mut visual, UNAVAILABLE_EN);

    set_language(cx, "vi");
    draw(&mut visual);
    assert_polite_status(&target, &mut visual, UNAVAILABLE_VI);

    set_language(cx, "en");
    draw(&mut visual);
    assert_polite_status(&target, &mut visual, UNAVAILABLE_EN);
    assert!(target.batches.borrow().is_empty());
}
