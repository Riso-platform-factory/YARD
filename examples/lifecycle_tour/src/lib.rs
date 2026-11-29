use gpui::App;
use yard_shell::{Extension, LastWindowPolicy};

pub fn init(cx: &mut App, ext: &Extension) {
    let Ok(case) = std::env::var("LIFECYCLE_TOUR") else {
        return;
    };
    match case.as_str() {
        "keep-alive" => {
            let _group = tracing::info_span!("lifecycle-tour-init", case).entered();
            ext.set_keep_alive(true, cx);
        }
        "quit" => {
            let _group = tracing::info_span!("lifecycle-tour-init", case).entered();
            yard_shell::set_last_window_policy(cx, LastWindowPolicy::Quit);
        }
        _ => {}
    }
}
