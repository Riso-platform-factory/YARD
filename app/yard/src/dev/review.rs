/// Names the parts under review, as `<crate>/<part>`.
pub(crate) const UNDER_REVIEW: &[&str] = &[
    "yard_app/startup",
    "yard_shell/shell",
    "yard_shell/context_menu",
    "yard_ui/button",
    "yard_ui/dropdown",
    "yard_ui/menu",
    "yard_ui/modal_layer",
    "yard_ui/number_field",
    "yard_ui/popover",
    "yard_ui/text_area",
    "yard_ui/text_field",
    "yard_ui/text_input",
    "yard_ui/text_menu",
    "yard_ui/theming",
];

pub fn run() -> bool {
    if std::env::args_os().nth(1).as_deref() != Some(std::ffi::OsStr::new("dev")) {
        return false;
    }
    let app = crate::startup::application();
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
        ("context_menu_tour", context_menu_tour::init),
    ];
    extensions.extend_from_slice(crate::startup::EXTENSIONS);
    yard_app::dev::run_with_setup(
        app,
        &extensions,
        crate::menus::menus,
        crate::menus::CATALOGS,
        yard_app::dev::register_text_menu_provider,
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
