//! Independent acceptance fixture: valid variable values in README order, not implementation order.
#![allow(dead_code)]
pub struct Expected {
    pub name: &'static str,
    pub group: &'static str,
    pub own_window: bool,
    pub variable: &'static str,
    pub cases: &'static [&'static str],
}
macro_rules! entry {
    ($name:literal, $group:literal, $own:literal, $var:literal, [$($case:literal),+]) => {
        Expected { name:$name, group:$group, own_window:$own, variable:$var, cases:&[$($case),+] }
    };
}
pub const GROUPS: &[(&str, &str)] = &[
    ("window-and-layout", "Window and layout"),
    ("controls", "Controls"),
    ("text-and-input", "Text and input"),
    ("data-and-files", "Data and files"),
    ("look-and-language", "Look and language"),
    ("accessibility", "Accessibility"),
    ("system", "System"),
];
pub const EXPECTED: &[Expected] = &[
    entry!(
        "a11y_prefs_tour",
        "accessibility",
        false,
        "A11Y_PREFS_TOUR",
        ["on"]
    ),
    entry!("a11y_tour", "accessibility", false, "A11Y_TOUR", ["1"]),
    entry!(
        "app_menu_bar_tour",
        "window-and-layout",
        true,
        "APP_MENU_BAR_TOUR",
        ["1"]
    ),
    entry!("autostart_tour", "system", false, "AUTOSTART_TOUR", ["1"]),
    entry!(
        "background_jobs_tour",
        "system",
        false,
        "BACKGROUND_JOBS_TOUR",
        ["progress", "many", "failure", "quit"]
    ),
    entry!("cache_tour", "data-and-files", false, "CACHE_TOUR", ["1"]),
    entry!(
        "clipboard_dnd_tour",
        "text-and-input",
        false,
        "CLIPBOARD_TOUR",
        ["clipboard", "drop", "drag"]
    ),
    entry!(
        "close_tour",
        "window-and-layout",
        false,
        "CLOSE_TOUR",
        ["on", "cancel", "slow"]
    ),
    entry!(
        "colors_tour",
        "look-and-language",
        false,
        "COLORS_TOUR",
        ["on"]
    ),
    entry!(
        "context_menu_tour",
        "controls",
        false,
        "CONTEXT_MENU_TOUR",
        ["1"]
    ),
    entry!(
        "data_table_tour",
        "controls",
        false,
        "DATA_TABLE_TOUR",
        ["wide", "selection", "copy", "empty"]
    ),
    entry!(
        "data_tour",
        "data-and-files",
        false,
        "DATA_TOUR",
        ["on", "old", "peek"]
    ),
    entry!(
        "date_pickers_tour",
        "controls",
        false,
        "DATE_PICKERS_TOUR",
        ["date", "time", "range"]
    ),
    entry!(
        "dock_taskbar_tour",
        "system",
        false,
        "DOCK_TASKBAR_TOUR",
        ["badge", "progress", "attention"]
    ),
    entry!(
        "documents_tour",
        "data-and-files",
        false,
        "DOCUMENTS_TOUR",
        ["recent", "unsaved", "drafts", "watch", "data"]
    ),
    entry!(
        "external_open_tour",
        "system",
        false,
        "EXTERNAL_OPEN_TOUR",
        ["1"]
    ),
    entry!(
        "feedback_tour",
        "controls",
        false,
        "FEEDBACK_TOUR",
        ["progress", "messages", "queue"]
    ),
    entry!(
        "file_dialog_tour",
        "data-and-files",
        false,
        "FILE_DIALOG_TOUR",
        ["open", "open-many", "folders", "mixed", "save"]
    ),
    entry!(
        "file_open_tour",
        "data-and-files",
        true,
        "FILE_OPEN_TOUR",
        ["on"]
    ),
    entry!(
        "form_controls_tour",
        "controls",
        false,
        "FORM_CONTROLS_TOUR",
        ["1"]
    ),
    // HTTP_TOUR takes a URL, rather than a fixed slug. Preserve the README's concrete inputs.
    entry!(
        "http_tour",
        "system",
        false,
        "HTTP_TOUR",
        [
            "https://example.com/",
            "https://httpbin.org/redirect-to?url=http%3A%2F%2Fexample.com%2F",
            "http://127.0.0.1:8000/"
        ]
    ),
    entry!(
        "global_shortcuts_tour",
        "system",
        false,
        "GLOBAL_SHORTCUTS_TOUR",
        ["active", "conflict", "unavailable", "portal"]
    ),
    entry!("i18n_tour", "look-and-language", false, "I18N_TOUR", ["1"]),
    entry!(
        "icon_set_tour",
        "look-and-language",
        false,
        "ICON_SET_TOUR",
        ["compare", "gallery"]
    ),
    entry!(
        "icons_tour",
        "look-and-language",
        false,
        "ICONS_TOUR",
        ["on"]
    ),
    entry!(
        "images_tour",
        "look-and-language",
        false,
        "IMAGES_TOUR",
        ["sources", "avatars", "remote"]
    ),
    entry!(
        "keyboard_layout_tour",
        "text-and-input",
        false,
        "KEYBOARD_LAYOUT_TOUR",
        ["1"]
    ),
    entry!(
        "keyboard_nav_tour",
        "accessibility",
        false,
        "KEYBOARD_NAV_TOUR",
        ["controls", "modal", "composites"]
    ),
    entry!("keys_tour", "text-and-input", true, "KEYS_TOUR", ["all"]),
    entry!(
        "layout_tour",
        "window-and-layout",
        true,
        "LAYOUT_TOUR",
        [
            "card",
            "missing",
            "twice",
            "bad-id",
            "nested",
            "duplicate-id",
            "missing-parent",
            "missing-slot",
            "missing-child",
            "duplicate-slot",
            "host",
            "row",
            "column",
            "nested-split",
            "one",
            "empty-split",
            "reserved",
            "tabs",
            "tab-focus",
            "tabs-in-split",
            "empty-tabs",
            "hide-show",
            "hide-tab",
            "hide-root",
            "operations",
            "two-tabs",
            "zoom",
            "zoom-root",
            "user-layer",
            "props",
            "titles",
            "required",
            "slot-count",
            "placement-order",
            "contexts",
            "fixed-sizes",
            "component-sizes",
            "empty-nodes",
            "tab-overflow",
            "toggle",
            "item-slots",
            "item-tabs",
            "named-layouts",
            "actions",
            "tab-actions"
        ]
    ),
    entry!(
        "lifecycle_tour",
        "system",
        true,
        "LIFECYCLE_TOUR",
        ["quit", "keep-alive"]
    ),
    entry!(
        "locale_formats_tour",
        "look-and-language",
        false,
        "LOCALE_FORMATS_TOUR",
        ["formats", "settings"]
    ),
    entry!(
        "log_tour",
        "system",
        true,
        "LOG_TOUR",
        ["levels", "panic", "panic-thread", "interrupt", "hangs"]
    ),
    entry!(
        "managed_config_tour",
        "system",
        true,
        "MANAGED_CONFIG_TOUR",
        ["locked", "invalid", "updates"]
    ),
    entry!(
        "markdown_tour",
        "text-and-input",
        false,
        "MARKDOWN_TOUR",
        ["1", "stream", "large"]
    ),
    entry!(
        "migrate_tour",
        "data-and-files",
        true,
        "MIGRATE_TOUR",
        ["newer", "corrupt", "old", "clean"]
    ),
    entry!(
        "notification_tour",
        "system",
        false,
        "NOTIFICATION_TOUR",
        ["simple", "actions", "replace", "dismiss", "away"]
    ),
    entry!(
        "printing_tour",
        "system",
        false,
        "PRINTING_TOUR",
        ["export", "print", "refused", "quit"]
    ),
    entry!(
        "rich_text_tour",
        "text-and-input",
        false,
        "RICH_TEXT_TOUR",
        ["spans", "links", "truncate", "selectable"]
    ),
    entry!("secrets_tour", "system", false, "SECRETS_TOUR", ["1"]),
    entry!(
        "settings_editor_tour",
        "controls",
        true,
        "SETTINGS_EDITOR_TOUR",
        ["1"]
    ),
    entry!(
        "settings_tour",
        "data-and-files",
        false,
        "SETTINGS_TOUR",
        ["card", "twice", "guest", "write", "themes", "broken"]
    ),
    entry!(
        "spellcheck_tour",
        "text-and-input",
        false,
        "SPELLCHECK_TOUR",
        ["fields", "menu"]
    ),
    entry!(
        "system_events_tour",
        "system",
        false,
        "SYSTEM_EVENTS_TOUR",
        ["observe", "keep-awake"]
    ),
    entry!(
        "text_area_tour",
        "text-and-input",
        false,
        "TEXT_AREA_TOUR",
        ["1", "grow", "complete"]
    ),
    entry!(
        "theme_tour",
        "look-and-language",
        false,
        "THEME_TOUR",
        ["card"]
    ),
    entry!(
        "themes_tour",
        "look-and-language",
        false,
        "THEMES_TOUR",
        ["on"]
    ),
    entry!(
        "toggle_tour",
        "window-and-layout",
        true,
        "TOGGLE_TOUR",
        ["on"]
    ),
    entry!("tray_tour", "system", false, "TRAY_TOUR", ["1"]),
    entry!(
        "tree_view_tour",
        "controls",
        false,
        "TREE_VIEW_TOUR",
        ["large", "lazy", "selection", "empty", "edit"]
    ),
    entry!(
        "undo_stack_tour",
        "text-and-input",
        false,
        "UNDO_STACK_TOUR",
        ["list", "groups", "saved"]
    ),
    entry!(
        "virtual_list_tour",
        "controls",
        false,
        "VIRTUAL_LIST_TOUR",
        ["large", "chat", "scroll-area", "empty", "controls"]
    ),
    entry!(
        "websocket_tour",
        "system",
        false,
        "WEBSOCKET_TOUR",
        ["echo", "events", "post", "limits", "disconnect"]
    ),
    entry!(
        "window_bars_tour",
        "window-and-layout",
        true,
        "WINDOW_BARS_TOUR",
        ["plain", "joined"]
    ),
    entry!(
        "window_options_tour",
        "window-and-layout",
        false,
        "WINDOW_OPTIONS_TOUR",
        ["sizes", "fullscreen", "topmost", "titles"]
    ),
    entry!(
        "window_tour",
        "window-and-layout",
        false,
        "WINDOW_TOUR",
        [
            "title-bar",
            "status-bar",
            "status-items",
            "modal-layer",
            "toasts",
            "prompts"
        ]
    ),
    entry!(
        "windows_forced_colors_tour",
        "accessibility",
        false,
        "WINDOWS_FORCED_COLORS_TOUR",
        [
            "live",
            "aquatic",
            "desert",
            "dusk",
            "night-sky",
            "custom",
            "transition",
            "unavailable"
        ]
    ),
];
