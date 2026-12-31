use gpui::TestAppContext;
use serde_json::json;
use yard_settings::WriteOutcome;
use yard_ui::FileDialogError;

const UNAVAILABLE_EN: &str = "No file chooser is available. On Linux, install xdg-desktop-portal and the backend for your desktop.";
const UNAVAILABLE_VI: &str = "Không có hộp thoại chọn tệp. Trên Linux, hãy cài xdg-desktop-portal và backend cho môi trường desktop của bạn.";
const FAILED_EN: &str = "The file chooser could not be opened.";
const FAILED_VI: &str = "Không thể mở hộp thoại chọn tệp.";

fn init(cx: &mut TestAppContext) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    std::fs::write(&path, "{}").unwrap();
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, path);
        yard_i18n::init(cx);
        yard_ui::init(cx);
    });
    dir
}

fn set_language(cx: &mut TestAppContext, tag: &str) {
    let task = cx.update(|cx| yard_settings::write_value(cx, "language", "locale", json!(tag)));
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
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

#[gpui::test]
fn file_dialog_error_messages_match_contract_in_english_and_vietnamese(cx: &mut TestAppContext) {
    let _settings_dir = init(cx);
    assert_ne!(FileDialogError::Unavailable, FileDialogError::Failed);

    set_language(cx, "en");
    let (unavailable_en, failed_en) = cx.update(|cx| {
        (
            FileDialogError::Unavailable.message(cx),
            FileDialogError::Failed.message(cx),
        )
    });
    assert_eq!(unavailable_en.as_ref(), UNAVAILABLE_EN);
    assert_eq!(failed_en.as_ref(), FAILED_EN);

    set_language(cx, "vi");
    let (unavailable_vi, failed_vi) = cx.update(|cx| {
        (
            FileDialogError::Unavailable.message(cx),
            FileDialogError::Failed.message(cx),
        )
    });
    assert_eq!(unavailable_vi.as_ref(), UNAVAILABLE_VI);
    assert_eq!(failed_vi.as_ref(), FAILED_VI);

    set_language(cx, "en");
    let (unavailable_again, failed_again) = cx.update(|cx| {
        (
            FileDialogError::Unavailable.message(cx),
            FileDialogError::Failed.message(cx),
        )
    });
    assert_eq!(unavailable_again.as_ref(), UNAVAILABLE_EN);
    assert_eq!(failed_again.as_ref(), FAILED_EN);

    for message in [unavailable_en, failed_en, unavailable_vi, failed_vi] {
        assert!(
            !message.contains("Couldn't open file picker"),
            "user message must not contain GPUI's raw error text: {message:?}"
        );
        assert!(
            !message.contains("/tmp/") && !message.contains("C:\\"),
            "user message must not contain a filesystem path: {message:?}"
        );
    }
}
