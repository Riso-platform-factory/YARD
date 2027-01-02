use gpui::App;
use yard_shell::Extension;
use yard_ui::{Toast, ToastKind};

pub fn init(cx: &mut App, extension: &Extension) {
    if std::env::var("FILE_OPEN_TOUR").as_deref() != Ok("on") {
        return;
    }
    let _group = tracing::info_span!("file-open-tour-init").entered();
    let owner = extension.clone();
    extension.on_open_files(cx, &["yardnote"], move |paths, cx| {
        let count = paths.len();
        let _group = tracing::info_span!("file-open-tour-batch", count).entered();
        #[allow(
            clippy::disallowed_methods,
            reason = "file-open callback has no window and picks the active window before falling back"
        )]
        if let Some(window) = cx
            .active_window()
            .or_else(|| cx.windows().into_iter().next())
        {
            let _ = window.update(cx, |_, window, cx| {
                owner.show_toast(
                    Toast::new(ToastKind::Info, format!("Opened {count} file(s)")),
                    window,
                    cx,
                );
            });
        }
    });
}
