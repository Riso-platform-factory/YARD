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
    yard_app::run_with_assets(
        app,
        &extensions,
        menus,
        crate::menus::CATALOGS,
        yard_app::ApplicationAssets::new(
            images_tour::ASSET_NAMESPACE,
            std::sync::Arc::new(images_tour::Assets),
        ),
    );
    true
}

pub fn extensions() -> Vec<(&'static str, yard_app::Init)> {
    let mut extensions: Vec<(&'static str, yard_app::Init)> = vec![
        ("review", announce),
        ("toggle_host", toggle_tour::host),
        ("toggle_tour", toggle_tour::init),
        ("app_menu_bar_tour", app_menu_bar_tour::init),
        ("context_menu_tour", context_menu_tour::init),
        ("form_controls_tour", form_controls_tour::init),
        ("a11y_prefs_tour", a11y_prefs_tour::init),
        ("a11y_tour", init_a11y_tour),
        ("autostart_tour", autostart_tour::init),
        ("managed_config_tour", managed_config_tour::init),
        (
            "windows_forced_colors_tour",
            windows_forced_colors_tour::init,
        ),
        ("background_jobs_tour_peer", background_jobs_tour::peer),
        ("background_jobs_tour", background_jobs_tour::init),
        ("cache_tour", cache_tour::init),
        ("clipboard_dnd_tour", clipboard_dnd_tour::init),
        ("close_tour", close_tour::init),
        ("colors_tour", colors_tour::init),
        ("data_table_tour", data_table_tour::init),
        ("data_peer", data_tour::peer),
        ("data_tour", data_tour::init),
        ("date_pickers_tour", date_pickers_tour::init),
        ("dock_taskbar_tour", dock_taskbar_tour::init),
        ("documents_tour_peer", documents_tour::peer),
        ("documents_tour", documents_tour::init),
        ("external_open_tour", init_external_open_tour),
        ("feedback_tour", feedback_tour::init),
        ("file_dialog_tour", file_dialog_tour::init),
        ("global_shortcuts_tour", global_shortcuts_tour::init),
        ("http_tour", http_tour::init),
        ("i18n_tour", i18n_tour::init),
        ("icon_set_tour", icon_set_tour::init),
        ("icons_tour", icons_tour::init),
        ("images_tour", images_tour::init),
        ("keyboard_layout_tour", keyboard_layout_tour::init),
        ("keyboard_nav_tour", keyboard_nav_tour::init),
        ("keys_tour", keys_tour::init),
        ("layout_tour", layout_tour::init),
        ("locale_formats_tour", locale_formats_tour::init),
        ("notification_tour", notification_tour::init),
        ("printing_tour", printing_tour::init),
        ("rich_text_tour", rich_text_tour::init),
        ("secrets_tour", secrets_tour::init),
        ("settings_tour", settings_tour::init),
        ("settings_guest", settings_tour::guest_init),
        ("spellcheck_tour", spellcheck_tour::init),
        ("system_events_tour", system_events_tour::init),
        ("text_area_tour", text_area_tour::init),
        ("theme_tour", theme_tour::init),
        ("themes_tour", themes_tour::init),
        ("tray_tour", tray_tour::init),
        ("undo_stack_tour", undo_stack_tour::init),
        ("tree_view_tour", tree_view_tour::init),
        ("virtual_list_tour", virtual_list_tour::init),
        ("window_bars_tour", window_bars_tour::init),
        ("websocket_tour", websocket_tour::init),
        ("window_options_tour", window_options_tour::init),
        ("window_tour", window_tour::init),
    ];
    extensions.extend_from_slice(crate::startup::EXTENSIONS);
    extensions
}

fn init_a11y_tour(cx: &mut gpui::App, extension: &yard_shell::Extension) {
    a11y_tour::init(cx, extension, crate::startup::application().product);
}

fn init_external_open_tour(cx: &mut gpui::App, extension: &yard_shell::Extension) {
    external_open_tour::init(cx, extension, crate::startup::application().url_scheme);
}

fn menus(product: &yard_product::Product, cx: &gpui::App) -> Vec<gpui::Menu> {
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
