use yard_app::{Bars, Meet};

/// Names the parts under review, as `<crate>/<part>`.
pub(crate) const UNDER_REVIEW: &[&str] = &[
    "command_palette/palette",
    "yard/startup",
    "yard_app/startup",
    "yard_settings/sections",
    "yard_shell/session",
    "yard_shell/shell",
    "yard_test/harness",
    "yard_ui/axis",
    "yard_ui/client_decorations",
    "yard_ui/colors",
    "yard_ui/icon",
    "yard_ui/status_bar",
    "yard_ui/tabs",
    "yard_ui/theme_catalog",
    "yard_ui/title_bar",
    "yard_ui/window_controls",
];

pub fn run() -> bool {
    if std::env::args_os().nth(1).as_deref() != Some(std::ffi::OsStr::new("dev")) {
        return false;
    }
    let bars = if std::env::var("WINDOW_BARS_TOUR").as_deref() == Ok("joined") {
        Bars::default()
            .title_bar(Meet::Joined)
            .status_bar(Meet::Joined)
    } else {
        Bars::default()
    };
    let app = crate::startup::application().bars(bars);
    let variable = app.product.lifecycle_variable();
    if std::env::var_os(&variable).is_none() {
        let crates: std::collections::BTreeSet<_> = UNDER_REVIEW
            .iter()
            .filter_map(|part| part.split('/').next())
            .collect();
        let mut filter = String::from("info");
        for name in crates {
            filter.push_str(&format!(",{name}=debug"));
        }
        // SAFETY: the logger and GPUI have not started any threads yet.
        unsafe { std::env::set_var(variable, filter) };
    }
    let mut extensions: Vec<(&'static str, yard_app::Init)> = vec![
        ("review", announce),
        ("toggle_host", toggle_tour::host),
        ("toggle_tour", toggle_tour::init),
        ("window_bars_tour", window_bars_tour::init),
    ];
    extensions.extend_from_slice(crate::startup::EXTENSIONS);
    yard_app::run_with_catalogs(
        app,
        &extensions,
        crate::menus::menus,
        crate::menus::CATALOGS,
    );
    true
}

fn announce(_: &mut gpui::App, _: &yard_shell::Extension) {
    let under_review = if UNDER_REVIEW.is_empty() {
        String::from("nothing")
    } else {
        UNDER_REVIEW.join(", ")
    };
    tracing::info!(under_review, "dev build");
}
