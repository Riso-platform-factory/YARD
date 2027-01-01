#![cfg(feature = "dev")]

mod tour_cards_support;

use std::{collections::HashSet, fs, path::PathBuf};
use tour_cards_support::{BootedTour, lock_tests};

yard_test::install_before_main!();

// These snapshots cover drawn Headline and StatusLine identities without the
// native AccessKit adapter. They do not see repeated prepaint submissions: the
// current seam records in TextAccessibility::paint, after prepaint has finished.
// Cardless cases (close=cancel, window=status-items and layout empty/error-only
// roots) are omitted. HTTP only draws its initial card; no Fetch button is pressed.
fn check_case(name: &'static str, env: &'static str, case: &str) {
    let _samples = ExternalOpenSamples::capture(name);
    let registry = yard::dev::extensions();
    let peers: &[&str] = match name {
        "documents_tour" => &["documents_tour_peer"],
        "background_jobs_tour" => &["background_jobs_tour_peer"],
        "data_tour" => &["data_peer"],
        "toggle_tour" => &["toggle_host"],
        "settings_tour" => &["settings_guest"],
        _ => &[],
    };
    let extensions: Vec<_> = peers
        .iter()
        .copied()
        .chain([name])
        .map(|name| {
            *registry
                .iter()
                .find(|(key, _)| *key == name)
                .expect("registered tour or peer")
        })
        .collect();
    let mut tour = BootedTour::open_custom(&extensions, Some((env, case)), &[], 16., 1600., 6000.);
    if name == "window_bars_tour" {
        tour_cards_support::window_bars_support::dispatch(
            &mut tour.visual(),
            "window_bars_tour::OpenWorkspace",
        );
        tour.cx.run_until_parked();
    }
    tour.redraw();
    let nodes = tour
        .visual()
        .update(|window, _| yard_ui::debug_text_a11y_nodes(window));
    // Layout fixtures use plain Label rather than Headline/StatusLine, so
    // this seam legitimately has no records there. Keep their cases in the
    // sweep so any future semantic text gets the same uniqueness assertion.
    assert!(
        name == "layout_tour" || !nodes.is_empty(),
        "{env}={case}: must draw text accessibility nodes"
    );
    if name == "documents_tour" {
        let expected = if case == "recent" { 1 } else { 2 };
        assert_eq!(
            nodes
                .iter()
                .filter(|node| node.role == gpui::accesskit::Role::Status)
                .count(),
            expected,
            "{env}={case}: every group status must be drawn: {nodes:#?}"
        );
    }
    let mut ids = HashSet::new();
    let duplicates: Vec<_> = nodes
        .iter()
        .filter(|node| !ids.insert(node.id.clone()))
        .collect();
    assert!(
        duplicates.is_empty(),
        "{env}={case}: duplicate text accessibility ids: {duplicates:#?}; frame: {nodes:#?}"
    );
}

// The external-open tour makes fixtures outside TestApp's temporary home.
// Remove only directories created by this test, including on assertion failure.
struct ExternalOpenSamples(Option<HashSet<PathBuf>>);

impl ExternalOpenSamples {
    fn capture(name: &str) -> Self {
        Self((name == "external_open_tour").then(Self::paths))
    }

    fn paths() -> HashSet<PathBuf> {
        let prefix = format!("yard-external-open-tour-{}-", std::process::id());
        fs::read_dir(std::env::temp_dir())
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with(&prefix))
            })
            .collect()
    }
}

impl Drop for ExternalOpenSamples {
    fn drop(&mut self) {
        if let Some(before) = &self.0 {
            for path in Self::paths().difference(before) {
                let _ = fs::remove_dir_all(path);
            }
        }
    }
}

macro_rules! cases {
    ($module:ident, $env:literal, $( $test:ident => $case:literal ),+ $(,)?) => {
        mod $module {
            $(
                #[test]
                fn $test() {
                    let _lock = super::lock_tests();
                    super::check_case(stringify!($module), $env, $case);
                }
            )+
        }
    };
}

cases!(toggle_tour, "TOGGLE_TOUR",
    initial => "on",
);

cases!(app_menu_bar_tour, "APP_MENU_BAR_TOUR",
    initial => "1",
);

cases!(context_menu_tour, "CONTEXT_MENU_TOUR",
    initial => "1",
);

cases!(form_controls_tour, "FORM_CONTROLS_TOUR",
    initial => "1",
);

cases!(a11y_prefs_tour, "A11Y_PREFS_TOUR",
    initial => "on",
);

cases!(a11y_tour, "A11Y_TOUR",
    initial => "1",
);

cases!(autostart_tour, "AUTOSTART_TOUR",
    initial => "1",
);

cases!(managed_config_tour, "MANAGED_CONFIG_TOUR",
    locked => "locked",
    invalid => "invalid",
    updates => "updates",
);

cases!(windows_forced_colors_tour, "WINDOWS_FORCED_COLORS_TOUR",
    live => "live",
    aquatic => "aquatic",
    desert => "desert",
    dusk => "dusk",
    night_sky => "night-sky",
    custom => "custom",
    transition => "transition",
    unavailable => "unavailable",
);

cases!(background_jobs_tour, "BACKGROUND_JOBS_TOUR",
    many => "many",
    progress => "progress",
    failure => "failure",
    quit => "quit",
);

cases!(cache_tour, "CACHE_TOUR",
    initial => "1",
);

cases!(clipboard_dnd_tour, "CLIPBOARD_TOUR",
    clipboard => "clipboard",
    drop => "drop",
    drag => "drag",
);

cases!(close_tour, "CLOSE_TOUR",
    initial => "on",
);

cases!(colors_tour, "COLORS_TOUR",
    initial => "on",
);

cases!(data_table_tour, "DATA_TABLE_TOUR",
    wide => "wide",
    selection => "selection",
    copy => "copy",
    empty => "empty",
);

cases!(data_tour, "DATA_TOUR",
    initial => "on",
    old => "old",
    peek => "peek",
);

cases!(date_pickers_tour, "DATE_PICKERS_TOUR",
    date => "date",
    time => "time",
    range => "range",
);

cases!(dock_taskbar_tour, "DOCK_TASKBAR_TOUR",
    badge => "badge",
    progress => "progress",
    attention => "attention",
);

cases!(documents_tour, "DOCUMENTS_TOUR",
    unsaved => "unsaved",
    recent => "recent",
    watch => "watch",
    data => "data",
);

cases!(external_open_tour, "EXTERNAL_OPEN_TOUR",
    initial => "1",
);

cases!(feedback_tour, "FEEDBACK_TOUR",
    progress => "progress",
    messages => "messages",
    queue => "queue",
);

cases!(file_dialog_tour, "FILE_DIALOG_TOUR",
    open => "open",
    open_many => "open-many",
    folders => "folders",
    mixed => "mixed",
    save => "save",
);

cases!(global_shortcuts_tour, "GLOBAL_SHORTCUTS_TOUR",
    active => "active",
    conflict => "conflict",
    unavailable => "unavailable",
);

cases!(http_tour, "HTTP_TOUR",
    url => "http://127.0.0.1:9/",
);

cases!(i18n_tour, "I18N_TOUR",
    initial => "1",
);

cases!(icon_set_tour, "ICON_SET_TOUR",
    compare => "compare",
    gallery => "gallery",
);

cases!(icons_tour, "ICONS_TOUR",
    initial => "on",
);

cases!(images_tour, "IMAGES_TOUR",
    sources => "sources",
    avatars => "avatars",
    remote => "remote",
);

cases!(keyboard_layout_tour, "KEYBOARD_LAYOUT_TOUR",
    initial => "1",
);

cases!(keyboard_nav_tour, "KEYBOARD_NAV_TOUR",
    controls => "controls",
    modal => "modal",
    composites => "composites",
);

cases!(keys_tour, "KEYS_TOUR",
    all => "all",
);

cases!(layout_tour, "LAYOUT_TOUR",
    named_layouts => "named-layouts",
    item_slots => "item-slots",
    item_tabs => "item-tabs",
    toggle => "toggle",
    empty_nodes => "empty-nodes",
    contexts => "contexts",
    placement_order => "placement-order",
    slot_count => "slot-count",
    required => "required",
    titles => "titles",
    props => "props",
    tab_overflow => "tab-overflow",
    actions => "actions",
    tab_actions => "tab-actions",
    fixed_sizes => "fixed-sizes",
    component_sizes => "component-sizes",
    user_layer => "user-layer",
    zoom_root => "zoom-root",
    two_tabs => "two-tabs",
    operations => "operations",
    hide_show => "hide-show",
    hide_tab => "hide-tab",
    row => "row",
    column => "column",
    nested_split => "nested-split",
    tabs_in_split => "tabs-in-split",
    zoom => "zoom",
    one => "one",
    tabs => "tabs",
    host => "host",
    card => "card",
    twice => "twice",
    nested => "nested",
    duplicate_id => "duplicate-id",
    missing_parent => "missing-parent",
    missing_slot => "missing-slot",
    missing_child => "missing-child",
    duplicate_slot => "duplicate-slot",
);

cases!(locale_formats_tour, "LOCALE_FORMATS_TOUR",
    formats => "formats",
    settings => "settings",
);

cases!(markdown_tour, "MARKDOWN_TOUR",
    initial => "1",
    stream => "stream",
    large => "large",
);

cases!(notification_tour, "NOTIFICATION_TOUR",
    simple => "simple",
    actions => "actions",
    replace => "replace",
    dismiss => "dismiss",
    away => "away",
);

cases!(printing_tour, "PRINTING_TOUR",
    export => "export",
    print => "print",
    refused => "refused",
);

cases!(rich_text_tour, "RICH_TEXT_TOUR",
    spans => "spans",
    links => "links",
    truncate => "truncate",
    selectable => "selectable",
);

cases!(secrets_tour, "SECRETS_TOUR",
    initial => "1",
);

cases!(settings_tour, "SETTINGS_TOUR",
    card => "card",
    guest => "guest",
    twice => "twice",
    write => "write",
    themes => "themes",
);

cases!(spellcheck_tour, "SPELLCHECK_TOUR",
    fields => "fields",
    menu => "menu",
);

cases!(system_events_tour, "SYSTEM_EVENTS_TOUR",
    observe => "observe",
    keep_awake => "keep-awake",
);

cases!(text_area_tour, "TEXT_AREA_TOUR",
    initial => "1",
    grow => "grow",
    complete => "complete",
);

cases!(theme_tour, "THEME_TOUR",
    card => "card",
);

cases!(themes_tour, "THEMES_TOUR",
    initial => "on",
);

cases!(tray_tour, "TRAY_TOUR",
    initial => "1",
);

cases!(undo_stack_tour, "UNDO_STACK_TOUR",
    list => "list",
    groups => "groups",
    saved => "saved",
);

cases!(tree_view_tour, "TREE_VIEW_TOUR",
    large => "large",
    lazy => "lazy",
    selection => "selection",
    empty => "empty",
    edit => "edit",
);

cases!(virtual_list_tour, "VIRTUAL_LIST_TOUR",
    large => "large",
    chat => "chat",
    scroll_area => "scroll-area",
    empty => "empty",
    controls => "controls",
);

cases!(window_bars_tour, "WINDOW_BARS_TOUR",
    plain => "plain",
    joined => "joined",
);

cases!(websocket_tour, "WEBSOCKET_TOUR",
    echo => "echo",
    events => "events",
    post => "post",
    limits => "limits",
    disconnect => "disconnect",
);

cases!(window_options_tour, "WINDOW_OPTIONS_TOUR",
    sizes => "sizes",
    fullscreen => "fullscreen",
    topmost => "topmost",
    titles => "titles",
);

cases!(window_tour, "WINDOW_TOUR",
    title_bar => "title-bar",
    status_bar => "status-bar",
    modal_layer => "modal-layer",
    toasts => "toasts",
    prompts => "prompts",
);
#[gpui::test]
fn own_window_explanations_have_unique_text_ids(cx: &mut gpui::TestAppContext) {
    yard_test::capture_trace(|_| {
        let _env = tour_cards_support::EnvGuard::set(None);
        let mut builder = yard_test::TestApp::builder().application(yard::startup::application());
        for (name, init) in tour_cards_support::instrument_extensions(&yard::dev::extensions()) {
            builder = builder.extension(name, init);
        }
        let app = builder.boot(cx);
        for entry in yard::dev::tours::catalog()
            .iter()
            .filter(|e| e.kind == yard::dev::tours::TourKind::OwnWindow)
        {
            tour_cards_support::open_tour_page(&app, cx, entry.name);
            let nodes = app
                .visual(cx)
                .update(|window, _| yard_ui::debug_text_a11y_nodes(window));
            assert!(
                !nodes.is_empty(),
                "{} explanatory page has semantic text",
                entry.name
            );
            let mut ids = HashSet::new();
            for node in nodes {
                assert!(
                    ids.insert(node.id.clone()),
                    "{} duplicate text ID {:?}",
                    entry.name,
                    node
                );
            }
        }
    });
}
// Keep newly registered card targets from silently escaping this sweep.
#[test]
fn every_registered_tour_has_a_text_id_test() {
    let covered: HashSet<_> = [
        "migrate_tour",
        "file_open_tour",
        "lifecycle_tour",
        "log_tour",
        "settings_editor_tour",
        "toggle_tour",
        "app_menu_bar_tour",
        "context_menu_tour",
        "form_controls_tour",
        "a11y_prefs_tour",
        "a11y_tour",
        "autostart_tour",
        "managed_config_tour",
        "windows_forced_colors_tour",
        "background_jobs_tour",
        "cache_tour",
        "clipboard_dnd_tour",
        "close_tour",
        "colors_tour",
        "data_table_tour",
        "data_tour",
        "date_pickers_tour",
        "dock_taskbar_tour",
        "documents_tour",
        "external_open_tour",
        "feedback_tour",
        "file_dialog_tour",
        "global_shortcuts_tour",
        "http_tour",
        "i18n_tour",
        "icon_set_tour",
        "icons_tour",
        "images_tour",
        "keyboard_layout_tour",
        "keyboard_nav_tour",
        "keys_tour",
        "layout_tour",
        "locale_formats_tour",
        "markdown_tour",
        "notification_tour",
        "printing_tour",
        "rich_text_tour",
        "secrets_tour",
        "settings_tour",
        "spellcheck_tour",
        "system_events_tour",
        "text_area_tour",
        "theme_tour",
        "themes_tour",
        "tray_tour",
        "undo_stack_tour",
        "tree_view_tour",
        "virtual_list_tour",
        "window_bars_tour",
        "websocket_tour",
        "window_options_tour",
        "window_tour",
    ]
    .into_iter()
    .collect();
    for (name, _) in yard::dev::extensions() {
        if name.ends_with("_tour") {
            assert!(
                covered.contains(name),
                "add {name} and its drawable cases to this sweep"
            );
        }
    }
}
