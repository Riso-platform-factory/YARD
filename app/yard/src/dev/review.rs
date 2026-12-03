/// Names the parts under review, as `<crate>/<part>`.
pub(crate) const UNDER_REVIEW: &[&str] = &[
    "yard_app/startup",
    "yard_shell/menu_bar",
    "yard_shell/shell",
    "yard_ui/menu",
    "yard_ui/title_bar",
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
        ("app_menu_bar_tour", app_menu_bar_tour::init),
        ("context_menu_tour", context_menu_tour::init),
        ("form_controls_tour", form_controls_tour::init),
    ];
    extensions.extend_from_slice(crate::startup::EXTENSIONS);
    yard_app::run_with_catalogs(app, &extensions, menus, crate::menus::CATALOGS);
    true
}

fn menus(product: &yard_product::Product, cx: &gpui::App) -> Vec<gpui::Menu> {
    let mut menus = crate::menus::menus(product, cx);
    app_menu_bar_tour::append_menus(cx, &mut menus);
    menus
}

fn announce(cx: &mut gpui::App, _: &yard_shell::Extension) {
    yard_shell::register_menu_bar(cx);
    #[cfg(target_os = "macos")]
    if std::env::var("APP_MENU_BAR_TOUR").as_deref() == Ok("1") {
        yard_shell::force_menu_bar(cx, true);
    }
    let under_review = if UNDER_REVIEW.is_empty() {
        String::from("nothing")
    } else {
        UNDER_REVIEW.join(", ")
    };
    tracing::info!(under_review, "dev build");
}
