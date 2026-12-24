/// Names the parts under review, as `<crate>/<part>`.
pub(crate) const UNDER_REVIEW: &[&str] = &[];

pub fn run() -> bool {
    if std::env::args_os().nth(1).as_deref() != Some(std::ffi::OsStr::new("dev")) {
        return false;
    }
    let mut app = crate::startup::application();
    if std::env::var("WINDOW_BARS_TOUR").as_deref() == Ok("joined") {
        app = app.bars(
            yard_app::Bars::default()
                .title_bar(yard_app::Meet::Joined)
                .status_bar(yard_app::Meet::Joined),
        );
    }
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
    let extensions = extensions();
    yard_app::dev::run_with_assets_and_preparation(
        app,
        &extensions,
        menus,
        crate::menus::CATALOGS,
        yard_app::ApplicationAssets::new(
            images_tour::ASSET_NAMESPACE,
            std::sync::Arc::new(images_tour::Assets),
        ),
        migrate_tour::init,
    );
    true
}

pub fn extensions() -> Vec<(&'static str, yard_app::Init)> {
    let mut extensions: Vec<(&'static str, yard_app::Init)> = vec![
        ("review", announce),
        ("toggle_host", toggle_tour::host),
        ("background_jobs_tour_peer", background_jobs_tour::peer),
        ("data_peer", data_tour::peer),
        ("documents_tour_peer", documents_tour::peer),
        ("settings_guest", settings_tour::guest_init),
    ];
    extensions.extend(
        super::tours::catalog()
            .iter()
            .map(|tour| (tour.name, tour.init)),
    );
    extensions.push(("tour_list", super::tour_list::init));
    #[cfg(debug_assertions)]
    extensions.push(("yard_dev", super::inspector::init));
    extensions.extend_from_slice(crate::startup::EXTENSIONS);
    extensions
}

pub(super) fn menus(product: &yard_product::Product, cx: &gpui::App) -> Vec<gpui::Menu> {
    let mut menus = crate::menus::menus(product, cx);
    app_menu_bar_tour::append_menus(cx, &mut menus);
    menus
}

fn announce(_cx: &mut gpui::App, _: &yard_shell::Extension) {
    #[cfg(target_os = "macos")]
    if std::env::var("APP_MENU_BAR_TOUR").as_deref() == Ok("1") {
        yard_shell::force_menu_bar(_cx, true);
    }
    let under_review = if UNDER_REVIEW.is_empty() {
        String::from("nothing")
    } else {
        UNDER_REVIEW.join(", ")
    };
    tracing::info!(under_review, "dev build");
}
