//! The development tour catalog and own-window process seam.
use gpui::{App, Global};
use std::{collections::BTreeMap, ffi::OsString, path::PathBuf, rc::Rc};
use yard_shell::Extension;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TourKind {
    Page,
    OwnWindow,
}
pub struct Tour {
    pub name: &'static str,
    pub page_id: &'static str,
    pub doc_page: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub group: &'static str,
    pub kind: TourKind,
    pub variable: &'static str,
    pub cases: &'static [&'static str],
    pub init: yard_app::Init,
}
#[derive(Clone)]
pub struct RunRequest {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub env: BTreeMap<OsString, OsString>,
    pub env_remove: Vec<OsString>,
}
pub type ProcessStarter = Rc<dyn Fn(&RunRequest) -> std::io::Result<u32>>;
struct Starter(ProcessStarter);
impl Global for Starter {}
pub fn set_process_starter(cx: &mut App, starter: ProcessStarter) {
    cx.set_global(Starter(starter));
}
/// The dev application's menus, including own-window tour contributions.
pub fn menus(product: &yard_product::Product, cx: &App) -> Vec<gpui::Menu> {
    super::review::menus(product, cx)
}

pub fn catalog() -> &'static [Tour] {
    TOURS
}
static TOURS: &[Tour] = &[
    Tour {
        name: "a11y_prefs_tour",
        doc_page: "development/a11y-preferences.md",
        page_id: "tour:a11y_prefs_tour",
        title: "Accessibility preferences",
        description: "Preview accessibility preferences and their effect on controls.",
        group: "accessibility",
        variable: "A11Y_PREFS_TOUR",
        kind: TourKind::Page,
        cases: &["on"],
        init: init_a11y_prefs_tour,
    },
    Tour {
        name: "a11y_tour",
        doc_page: "development/accessibility.md",
        page_id: "tour:a11y_tour",
        title: "Accessibility",
        description: "Inspect accessible names, focus order, live status and tree snapshots.",
        group: "accessibility",
        variable: "A11Y_TOUR",
        kind: TourKind::Page,
        cases: &["1"],
        init: init_a11y_tour,
    },
    Tour {
        name: "app_menu_bar_tour",
        doc_page: "development/app-menu-bar.md",
        page_id: "tour:app_menu_bar_tour",
        title: "Application menu bar",
        description: "Try application menus, keyboard commands and language changes.",
        group: "window-and-layout",
        variable: "APP_MENU_BAR_TOUR",
        kind: TourKind::OwnWindow,
        cases: &["1"],
        init: init_app_menu_bar_tour,
    },
    Tour {
        name: "autostart_tour",
        doc_page: "development/autostart.md",
        page_id: "tour:autostart_tour",
        title: "Autostart",
        description: "Enable, inspect and disable this application’s login item.",
        group: "system",
        variable: "AUTOSTART_TOUR",
        kind: TourKind::Page,
        cases: &["1"],
        init: init_autostart_tour,
    },
    Tour {
        name: "background_jobs_tour",
        doc_page: "development/background-jobs.md",
        page_id: "tour:background_jobs_tour",
        title: "Background jobs",
        description: "Run jobs with progress, cancellation, failures and quit handling.",
        group: "system",
        variable: "BACKGROUND_JOBS_TOUR",
        kind: TourKind::Page,
        cases: &["progress", "many", "failure", "quit"],
        init: init_background_jobs_tour,
    },
    Tour {
        name: "cache_tour",
        doc_page: "development/cache-dir.md",
        page_id: "tour:cache_tour",
        title: "Cache folder",
        description: "Write a sample file and reveal the extension’s cache folder.",
        group: "data-and-files",
        variable: "CACHE_TOUR",
        kind: TourKind::Page,
        cases: &["1"],
        init: init_cache_tour,
    },
    Tour {
        name: "clipboard_dnd_tour",
        doc_page: "development/clipboard-dnd.md",
        page_id: "tour:clipboard_dnd_tour",
        title: "Clipboard and drag",
        description: "Copy and paste text, drop files and drag components.",
        group: "text-and-input",
        variable: "CLIPBOARD_TOUR",
        kind: TourKind::Page,
        cases: &["clipboard", "drop", "drag"],
        init: init_clipboard_dnd_tour,
    },
    Tour {
        name: "close_tour",
        doc_page: "development/close-guard.md",
        page_id: "tour:close_tour",
        title: "Close protection",
        description: "Try save prompts, cancelled closes and delayed saves.",
        group: "window-and-layout",
        variable: "CLOSE_TOUR",
        kind: TourKind::Page,
        cases: &["on", "cancel", "slow"],
        init: init_close_tour,
    },
    Tour {
        name: "colors_tour",
        doc_page: "development/theme-color-registry.md",
        page_id: "tour:colors_tour",
        title: "Colors",
        description: "Inspect extension colors across light, dark and high contrast themes.",
        group: "look-and-language",
        variable: "COLORS_TOUR",
        kind: TourKind::Page,
        cases: &["on"],
        init: init_colors_tour,
    },
    Tour {
        name: "context_menu_tour",
        doc_page: "development/context-menu.md",
        page_id: "tour:context_menu_tour",
        title: "Context menu",
        description: "Open contextual menus for text, selections and custom content.",
        group: "controls",
        variable: "CONTEXT_MENU_TOUR",
        kind: TourKind::Page,
        cases: &["1"],
        init: init_context_menu_tour,
    },
    Tour {
        name: "data_table_tour",
        doc_page: "development/data-table.md",
        page_id: "tour:data_table_tour",
        title: "Data table",
        description: "Browse large tables, select cells, resize columns and copy records.",
        group: "controls",
        variable: "DATA_TABLE_TOUR",
        kind: TourKind::Page,
        cases: &["wide", "selection", "copy", "empty"],
        init: init_data_table_tour,
    },
    Tour {
        name: "data_tour",
        doc_page: "development/data-store.md",
        page_id: "tour:data_tour",
        title: "Data store",
        description: "Load and edit notes with extension-owned database migrations.",
        group: "data-and-files",
        variable: "DATA_TOUR",
        kind: TourKind::Page,
        cases: &["on", "old", "peek"],
        init: init_data_tour,
    },
    Tour {
        name: "date_pickers_tour",
        doc_page: "development/date-pickers.md",
        page_id: "tour:date_pickers_tour",
        title: "Date pickers",
        description: "Choose dates, times and ranges with calendar constraints.",
        group: "controls",
        variable: "DATE_PICKERS_TOUR",
        kind: TourKind::Page,
        cases: &["date", "time", "range"],
        init: init_date_pickers_tour,
    },
    Tour {
        name: "dock_taskbar_tour",
        doc_page: "development/dock-taskbar.md",
        page_id: "tour:dock_taskbar_tour",
        title: "Dock and taskbar",
        description: "Set badges, show progress and request attention through the system.",
        group: "system",
        variable: "DOCK_TASKBAR_TOUR",
        kind: TourKind::Page,
        cases: &["badge", "progress", "attention"],
        init: init_dock_taskbar_tour,
    },
    Tour {
        name: "documents_tour",
        doc_page: "development/documents.md",
        page_id: "tour:documents_tour",
        title: "Documents",
        description: "Open recent documents, protect edits, watch files and save data.",
        group: "data-and-files",
        variable: "DOCUMENTS_TOUR",
        kind: TourKind::Page,
        cases: &["recent", "unsaved", "drafts", "watch", "data"],
        init: init_documents_tour,
    },
    Tour {
        name: "external_open_tour",
        doc_page: "development/external-open.md",
        page_id: "tour:external_open_tour",
        title: "Open externally",
        description: "Open links and sample files with the system’s default applications.",
        group: "system",
        variable: "EXTERNAL_OPEN_TOUR",
        kind: TourKind::Page,
        cases: &["1"],
        init: init_external_open_tour,
    },
    Tour {
        name: "feedback_tour",
        doc_page: "development/feedback.md",
        page_id: "tour:feedback_tour",
        title: "Feedback",
        description: "Try progress indicators, messages, callouts and queued feedback.",
        group: "controls",
        variable: "FEEDBACK_TOUR",
        kind: TourKind::Page,
        cases: &["progress", "messages", "queue"],
        init: init_feedback_tour,
    },
    Tour {
        name: "file_dialog_tour",
        doc_page: "development/file-dialogs.md",
        page_id: "tour:file_dialog_tour",
        title: "File dialogs",
        description: "Choose files, folders or a destination with native dialogs.",
        group: "data-and-files",
        variable: "FILE_DIALOG_TOUR",
        kind: TourKind::Page,
        cases: &["open", "open-many", "folders", "mixed", "save"],
        init: init_file_dialog_tour,
    },
    Tour {
        name: "file_open_tour",
        doc_page: "development/file-associations.md",
        page_id: "tour:file_open_tour",
        title: "File open",
        description: "Receive document batches handed to the application by the system.",
        group: "data-and-files",
        variable: "FILE_OPEN_TOUR",
        kind: TourKind::OwnWindow,
        cases: &["on"],
        init: init_file_open_tour,
    },
    Tour {
        name: "form_controls_tour",
        doc_page: "development/form-controls.md",
        page_id: "tour:form_controls_tour",
        title: "Form controls",
        description: "Compare text fields, choices, switches and numeric controls.",
        group: "controls",
        variable: "FORM_CONTROLS_TOUR",
        kind: TourKind::Page,
        cases: &["1"],
        init: init_form_controls_tour,
    },
    Tour {
        name: "http_tour",
        doc_page: "development/http-client.md",
        page_id: "tour:http_tour",
        title: "HTTP",
        description: "Fetch a URL and inspect status, response size and timing.",
        group: "system",
        variable: "HTTP_TOUR",
        kind: TourKind::Page,
        cases: &[
            "https://example.com/",
            "https://httpbin.org/redirect-to?url=http%3A%2F%2Fexample.com%2F",
            "http://127.0.0.1:8000/",
        ],
        init: init_http_tour,
    },
    Tour {
        name: "global_shortcuts_tour",
        doc_page: "development/global-shortcuts.md",
        page_id: "tour:global_shortcuts_tour",
        title: "Global shortcuts",
        description: "Register and release system shortcuts, including refused registrations.",
        group: "system",
        variable: "GLOBAL_SHORTCUTS_TOUR",
        kind: TourKind::Page,
        cases: &["active", "conflict", "unavailable", "portal"],
        init: init_global_shortcuts_tour,
    },
    Tour {
        name: "i18n_tour",
        doc_page: "development/i18n.md",
        page_id: "tour:i18n_tour",
        title: "Localization",
        description: "Switch languages and inspect translated messages and plural forms.",
        group: "look-and-language",
        variable: "I18N_TOUR",
        kind: TourKind::Page,
        cases: &["1"],
        init: init_i18n_tour,
    },
    Tour {
        name: "icon_set_tour",
        doc_page: "development/icon-set.md",
        page_id: "tour:icon_set_tour",
        title: "Built-in icons",
        description: "Browse built-in icons and compare sizes and color roles.",
        group: "look-and-language",
        variable: "ICON_SET_TOUR",
        kind: TourKind::Page,
        cases: &["compare", "gallery"],
        init: init_icon_set_tour,
    },
    Tour {
        name: "icons_tour",
        doc_page: "development/icon-registry.md",
        page_id: "tour:icons_tour",
        title: "Product icons",
        description: "Register extension icons and choose a product icon theme.",
        group: "look-and-language",
        variable: "ICONS_TOUR",
        kind: TourKind::Page,
        cases: &["on"],
        init: init_icons_tour,
    },
    Tour {
        name: "images_tour",
        doc_page: "development/images.md",
        page_id: "tour:images_tour",
        title: "Images",
        description: "Compare asset, file, cached and remote images with avatars.",
        group: "look-and-language",
        variable: "IMAGES_TOUR",
        kind: TourKind::Page,
        cases: &["sources", "avatars", "remote"],
        init: init_images_tour,
    },
    Tour {
        name: "keyboard_layout_tour",
        doc_page: "development/keyboard-layouts.md",
        page_id: "tour:keyboard_layout_tour",
        title: "Keyboard layout",
        description: "Inspect key bindings as the system keyboard layout changes.",
        group: "text-and-input",
        variable: "KEYBOARD_LAYOUT_TOUR",
        kind: TourKind::Page,
        cases: &["1"],
        init: init_keyboard_layout_tour,
    },
    Tour {
        name: "keyboard_nav_tour",
        doc_page: "development/keyboard-navigation.md",
        page_id: "tour:keyboard_nav_tour",
        title: "Keyboard navigation",
        description: "Navigate controls, modal dialogs and composite widgets with keys.",
        group: "accessibility",
        variable: "KEYBOARD_NAV_TOUR",
        kind: TourKind::Page,
        cases: &["controls", "modal", "composites"],
        init: init_keyboard_nav_tour,
    },
    Tour {
        name: "keys_tour",
        doc_page: "key-bindings.md",
        page_id: "tour:keys_tour",
        title: "Keys",
        description: "Try bindings, named contexts and actions in a dedicated root layout.",
        group: "text-and-input",
        variable: "KEYS_TOUR",
        kind: TourKind::OwnWindow,
        cases: &["all"],
        init: init_keys_tour,
    },
    Tour {
        name: "layout_tour",
        doc_page: "layout.md",
        page_id: "tour:layout_tour",
        title: "Layout",
        description: "Explore root components, slots, splits, tabs and layout operations.",
        group: "window-and-layout",
        variable: "LAYOUT_TOUR",
        kind: TourKind::OwnWindow,
        cases: &[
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
            "tab-actions",
        ],
        init: init_layout_tour,
    },
    Tour {
        name: "lifecycle_tour",
        doc_page: "development/app-lifecycle.md",
        page_id: "tour:lifecycle_tour",
        title: "Lifecycle",
        description: "Exercise quitting and keeping the application alive without a window.",
        group: "system",
        variable: "LIFECYCLE_TOUR",
        kind: TourKind::OwnWindow,
        cases: &["quit", "keep-alive"],
        init: init_lifecycle_tour,
    },
    Tour {
        name: "locale_formats_tour",
        doc_page: "development/locale-formats.md",
        page_id: "tour:locale_formats_tour",
        title: "Locale formats",
        description: "Inspect localized numbers, dates, times and format settings.",
        group: "look-and-language",
        variable: "LOCALE_FORMATS_TOUR",
        kind: TourKind::Page,
        cases: &["formats", "settings"],
        init: init_locale_formats_tour,
    },
    Tour {
        name: "log_tour",
        doc_page: "building/logging.md",
        page_id: "tour:log_tour",
        title: "Log",
        description: "Exercise log levels, nested groups, panics and interrupted work.",
        group: "system",
        variable: "LOG_TOUR",
        kind: TourKind::OwnWindow,
        cases: &["levels", "panic", "panic-thread", "interrupt", "hangs"],
        init: init_log_tour,
    },
    Tour {
        name: "managed_config_tour",
        doc_page: "development/managed-config.md",
        page_id: "tour:managed_config_tour",
        title: "Managed configuration",
        description: "Inspect policies read at startup and attempts to change locked settings.",
        group: "system",
        variable: "MANAGED_CONFIG_TOUR",
        kind: TourKind::OwnWindow,
        cases: &["locked", "invalid", "updates"],
        init: init_managed_config_tour,
    },
    Tour {
        name: "markdown_tour",
        doc_page: "development/markdown.md",
        page_id: "tour:markdown_tour",
        title: "Markdown",
        description: "Read, select, copy, and stream Markdown documents.",
        group: "text-and-input",
        variable: "MARKDOWN_TOUR",
        kind: TourKind::Page,
        cases: &["1", "stream", "large"],
        init: init_markdown_tour,
    },
    Tour {
        name: "migrate_tour",
        doc_page: "development/data-migrations.md",
        page_id: "tour:migrate_tour",
        title: "Migrate",
        description: "Start with newer, corrupt, old or clean application state files.",
        group: "data-and-files",
        variable: "MIGRATE_TOUR",
        kind: TourKind::OwnWindow,
        cases: &["newer", "corrupt", "old", "clean"],
        init: init_migrate_tour,
    },
    Tour {
        name: "notification_tour",
        doc_page: "development/os-notifications.md",
        page_id: "tour:notification_tour",
        title: "Notifications",
        description: "Send system notifications with actions, replacement and dismissal.",
        group: "system",
        variable: "NOTIFICATION_TOUR",
        kind: TourKind::Page,
        cases: &["simple", "actions", "replace", "dismiss", "away"],
        init: init_notification_tour,
    },
    Tour {
        name: "printing_tour",
        doc_page: "development/printing.md",
        page_id: "tour:printing_tour",
        title: "Printing",
        description: "Export a sample document to PDF or open the native print dialog.",
        group: "system",
        variable: "PRINTING_TOUR",
        kind: TourKind::Page,
        cases: &["export", "print", "refused", "quit"],
        init: init_printing_tour,
    },
    Tour {
        name: "rich_text_tour",
        doc_page: "development/rich-text.md",
        page_id: "tour:rich_text_tour",
        title: "Rich text",
        description: "Inspect styled spans, links, truncation and selectable text.",
        group: "text-and-input",
        variable: "RICH_TEXT_TOUR",
        kind: TourKind::Page,
        cases: &["spans", "links", "truncate", "selectable"],
        init: init_rich_text_tour,
    },
    Tour {
        name: "secrets_tour",
        doc_page: "development/secrets.md",
        page_id: "tour:secrets_tour",
        title: "Secrets",
        description: "Store, retrieve and remove a sample secret through the system service.",
        group: "system",
        variable: "SECRETS_TOUR",
        kind: TourKind::Page,
        cases: &["1"],
        init: init_secrets_tour,
    },
    Tour {
        name: "settings_editor_tour",
        doc_page: "development/settings-ui.md",
        page_id: "tour:settings_editor_tour",
        title: "Settings editor",
        description: "Add editable settings sections and inspect their generated controls.",
        group: "controls",
        variable: "SETTINGS_EDITOR_TOUR",
        kind: TourKind::OwnWindow,
        cases: &["1"],
        init: init_settings_editor_tour,
    },
    Tour {
        name: "settings_tour",
        doc_page: "settings.md",
        page_id: "tour:settings_tour",
        title: "Settings",
        description: "Inspect extension settings, validation, ownership and theme selection.",
        group: "data-and-files",
        variable: "SETTINGS_TOUR",
        kind: TourKind::Page,
        cases: &["card", "twice", "guest", "write", "themes", "broken"],
        init: init_settings_tour,
    },
    Tour {
        name: "spellcheck_tour",
        doc_page: "development/spellcheck.md",
        page_id: "tour:spellcheck_tour",
        title: "Spellcheck",
        description: "Check seeded text, inspect suggestions and manage learned words.",
        group: "text-and-input",
        variable: "SPELLCHECK_TOUR",
        kind: TourKind::Page,
        cases: &["fields", "menu"],
        init: init_spellcheck_tour,
    },
    Tour {
        name: "system_events_tour",
        doc_page: "development/system-events.md",
        page_id: "tour:system_events_tour",
        title: "System events",
        description: "Observe system events and request or release keep-awake holdings.",
        group: "system",
        variable: "SYSTEM_EVENTS_TOUR",
        kind: TourKind::Page,
        cases: &["observe", "keep-awake"],
        init: init_system_events_tour,
    },
    Tour {
        name: "text_area_tour",
        doc_page: "development/text-area.md",
        page_id: "tour:text_area_tour",
        title: "Text area",
        description: "Edit multiline text and inspect selection, wrapping and validation.",
        group: "text-and-input",
        variable: "TEXT_AREA_TOUR",
        kind: TourKind::Page,
        cases: &["1", "grow", "complete"],
        init: init_text_area_tour,
    },
    Tour {
        name: "theme_tour",
        doc_page: "themes.md",
        page_id: "tour:theme_tour",
        title: "Theme",
        description: "Inspect a card’s theme colors and typography.",
        group: "look-and-language",
        variable: "THEME_TOUR",
        kind: TourKind::Page,
        cases: &["card"],
        init: init_theme_tour,
    },
    Tour {
        name: "themes_tour",
        doc_page: "development/vscode-themes.md",
        page_id: "tour:themes_tour",
        title: "Registered themes",
        description: "Register and select themes in different supported formats.",
        group: "look-and-language",
        variable: "THEMES_TOUR",
        kind: TourKind::Page,
        cases: &["on"],
        init: init_themes_tour,
    },
    Tour {
        name: "toggle_tour",
        doc_page: "development/extension-toggle.md",
        page_id: "tour:toggle_tour",
        title: "Extension toggle",
        description: "Turn an extension off and on while retaining the host layout.",
        group: "window-and-layout",
        variable: "TOGGLE_TOUR",
        kind: TourKind::OwnWindow,
        cases: &["on"],
        init: init_toggle_tour,
    },
    Tour {
        name: "tray_tour",
        doc_page: "development/tray.md",
        page_id: "tour:tray_tour",
        title: "System tray",
        description: "Create, update and remove a system tray icon and its menu.",
        group: "system",
        variable: "TRAY_TOUR",
        kind: TourKind::Page,
        cases: &["1"],
        init: init_tray_tour,
    },
    Tour {
        name: "tree_view_tour",
        doc_page: "development/tree-view.md",
        page_id: "tour:tree_view_tour",
        title: "Tree view",
        description: "Browse large and lazy trees with selection and empty states.",
        group: "controls",
        variable: "TREE_VIEW_TOUR",
        kind: TourKind::Page,
        cases: &["large", "lazy", "selection", "empty", "edit"],
        init: init_tree_view_tour,
    },
    Tour {
        name: "undo_stack_tour",
        doc_page: "development/undo-stack.md",
        page_id: "tour:undo_stack_tour",
        title: "Undo stack",
        description: "Undo and redo changes, grouped operations and saved states.",
        group: "text-and-input",
        variable: "UNDO_STACK_TOUR",
        kind: TourKind::Page,
        cases: &["list", "groups", "saved"],
        init: init_undo_stack_tour,
    },
    Tour {
        name: "virtual_list_tour",
        doc_page: "development/virtual-list.md",
        page_id: "tour:virtual_list_tour",
        title: "Virtual list",
        description: "Browse large lists, stream chat messages and compare scroll areas.",
        group: "controls",
        variable: "VIRTUAL_LIST_TOUR",
        kind: TourKind::Page,
        cases: &["large", "chat", "scroll-area", "empty", "controls"],
        init: init_virtual_list_tour,
    },
    Tour {
        name: "websocket_tour",
        doc_page: "development/websocket.md",
        page_id: "tour:websocket_tour",
        title: "WebSocket",
        description: "Run a local server and try WebSockets, event streams and limits.",
        group: "system",
        variable: "WEBSOCKET_TOUR",
        kind: TourKind::Page,
        cases: &["echo", "events", "post", "limits", "disconnect"],
        init: init_websocket_tour,
    },
    Tour {
        name: "window_bars_tour",
        doc_page: "development/window-bars.md",
        page_id: "tour:window_bars_tour",
        title: "Window bars",
        description: "Explore title, status and side bars, view toggles and popup items.",
        group: "window-and-layout",
        variable: "WINDOW_BARS_TOUR",
        kind: TourKind::OwnWindow,
        cases: &["plain", "joined"],
        init: init_window_bars_tour,
    },
    Tour {
        name: "window_options_tour",
        doc_page: "development/window-options.md",
        page_id: "tour:window_options_tour",
        title: "Window options",
        description: "Open windows with different sizes, fullscreen states and titles.",
        group: "window-and-layout",
        variable: "WINDOW_OPTIONS_TOUR",
        kind: TourKind::Page,
        cases: &["sizes", "fullscreen", "topmost", "titles"],
        init: init_window_options_tour,
    },
    Tour {
        name: "window_tour",
        doc_page: "windows.md",
        page_id: "tour:window_tour",
        title: "Window",
        description: "Try title and status items, modal layers, toasts and prompts.",
        group: "window-and-layout",
        variable: "WINDOW_TOUR",
        kind: TourKind::Page,
        cases: &[
            "title-bar",
            "status-bar",
            "status-items",
            "modal-layer",
            "toasts",
            "prompts",
        ],
        init: init_window_tour,
    },
    Tour {
        name: "windows_forced_colors_tour",
        doc_page: "development/windows-forced-colors.md",
        page_id: "tour:windows_forced_colors_tour",
        title: "Windows forced colors",
        description: "Inspect system and fixed high contrast palettes with live transitions.",
        group: "accessibility",
        variable: "WINDOWS_FORCED_COLORS_TOUR",
        kind: TourKind::Page,
        cases: &[
            "live",
            "aquatic",
            "desert",
            "dusk",
            "night-sky",
            "custom",
            "transition",
            "unavailable",
        ],
        init: init_windows_forced_colors_tour,
    },
];
fn init_a11y_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "a11y_tour", ext);
    a11y_tour::init(cx, ext, crate::startup::application().product);
}
fn init_external_open_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "external_open_tour", ext);
    external_open_tour::init(cx, ext, crate::startup::application().url_scheme);
}
fn init_app_menu_bar_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "app_menu_bar_tour", ext);
    if std::env::var_os("APP_MENU_BAR_TOUR").is_some() {
        app_menu_bar_tour::init(cx, ext);
    } else {
        crate::dev::tour_list::register_run_page(cx, ext, "app_menu_bar_tour");
    }
}
fn init_file_open_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "file_open_tour", ext);
    if std::env::var_os("FILE_OPEN_TOUR").is_some() {
        file_open_tour::init(cx, ext);
    } else {
        crate::dev::tour_list::register_run_page(cx, ext, "file_open_tour");
    }
}
fn init_keys_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "keys_tour", ext);
    if std::env::var_os("KEYS_TOUR").is_some() {
        keys_tour::init(cx, ext);
    } else {
        crate::dev::tour_list::register_run_page(cx, ext, "keys_tour");
    }
}
fn init_layout_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "layout_tour", ext);
    if std::env::var_os("LAYOUT_TOUR").is_some() {
        layout_tour::init(cx, ext);
    } else {
        crate::dev::tour_list::register_run_page(cx, ext, "layout_tour");
    }
}
fn init_lifecycle_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "lifecycle_tour", ext);
    if std::env::var_os("LIFECYCLE_TOUR").is_some() {
        lifecycle_tour::init(cx, ext);
    } else {
        crate::dev::tour_list::register_run_page(cx, ext, "lifecycle_tour");
    }
}
fn init_log_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "log_tour", ext);
    if std::env::var_os("LOG_TOUR").is_some() {
        log_tour::init(cx, ext);
    } else {
        crate::dev::tour_list::register_run_page(cx, ext, "log_tour");
    }
}
fn init_managed_config_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "managed_config_tour", ext);
    if std::env::var_os("MANAGED_CONFIG_TOUR").is_some() {
        managed_config_tour::init(cx, ext);
    } else {
        crate::dev::tour_list::register_run_page(cx, ext, "managed_config_tour");
    }
}
fn init_migrate_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "migrate_tour", ext);
    if std::env::var_os("MIGRATE_TOUR").is_none() {
        crate::dev::tour_list::register_run_page(cx, ext, "migrate_tour");
    }
}
fn init_settings_editor_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "settings_editor_tour", ext);
    if std::env::var_os("SETTINGS_EDITOR_TOUR").is_some() {
        settings_editor_tour::init(cx, ext);
    } else {
        crate::dev::tour_list::register_run_page(cx, ext, "settings_editor_tour");
    }
}
fn init_toggle_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "toggle_tour", ext);
    if std::env::var_os("TOGGLE_TOUR").is_some() {
        toggle_tour::init(cx, ext);
    } else {
        crate::dev::tour_list::register_run_page(cx, ext, "toggle_tour");
    }
}
fn init_window_bars_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "window_bars_tour", ext);
    if std::env::var_os("WINDOW_BARS_TOUR").is_some() {
        window_bars_tour::init(cx, ext);
    } else {
        crate::dev::tour_list::register_run_page(cx, ext, "window_bars_tour");
    }
}

fn init_a11y_prefs_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "a11y_prefs_tour", ext);
    a11y_prefs_tour::init(cx, ext);
}

fn init_autostart_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "autostart_tour", ext);
    autostart_tour::init(cx, ext);
}

fn init_background_jobs_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "background_jobs_tour", ext);
    background_jobs_tour::init(cx, ext);
}

fn init_cache_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "cache_tour", ext);
    cache_tour::init(cx, ext);
}

fn init_clipboard_dnd_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "clipboard_dnd_tour", ext);
    clipboard_dnd_tour::init(cx, ext);
}

fn init_close_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "close_tour", ext);
    close_tour::init(cx, ext);
}

fn init_colors_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "colors_tour", ext);
    colors_tour::init(cx, ext);
}

fn init_context_menu_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "context_menu_tour", ext);
    context_menu_tour::init(cx, ext);
}

fn init_data_table_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "data_table_tour", ext);
    data_table_tour::init(cx, ext);
}

fn init_data_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "data_tour", ext);
    data_tour::init(cx, ext);
}

fn init_date_pickers_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "date_pickers_tour", ext);
    date_pickers_tour::init(cx, ext);
}

fn init_dock_taskbar_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "dock_taskbar_tour", ext);
    dock_taskbar_tour::init(cx, ext);
}

fn init_documents_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "documents_tour", ext);
    documents_tour::init(cx, ext);
}

fn init_feedback_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "feedback_tour", ext);
    feedback_tour::init(cx, ext);
}

fn init_file_dialog_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "file_dialog_tour", ext);
    file_dialog_tour::init(cx, ext);
}

fn init_form_controls_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "form_controls_tour", ext);
    form_controls_tour::init(cx, ext);
}

fn init_http_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "http_tour", ext);
    http_tour::init(cx, ext);
}

fn init_global_shortcuts_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "global_shortcuts_tour", ext);
    global_shortcuts_tour::init(cx, ext);
}

fn init_i18n_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "i18n_tour", ext);
    i18n_tour::init(cx, ext);
}

fn init_icon_set_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "icon_set_tour", ext);
    icon_set_tour::init(cx, ext);
}

fn init_icons_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "icons_tour", ext);
    icons_tour::init(cx, ext);
}

fn init_images_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "images_tour", ext);
    images_tour::init(cx, ext);
}

fn init_keyboard_layout_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "keyboard_layout_tour", ext);
    keyboard_layout_tour::init(cx, ext);
}

fn init_keyboard_nav_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "keyboard_nav_tour", ext);
    keyboard_nav_tour::init(cx, ext);
}

fn init_locale_formats_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "locale_formats_tour", ext);
    locale_formats_tour::init(cx, ext);
}

fn init_notification_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "notification_tour", ext);
    notification_tour::init(cx, ext);
}

fn init_printing_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "printing_tour", ext);
    printing_tour::init(cx, ext);
}

fn init_rich_text_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "rich_text_tour", ext);
    rich_text_tour::init(cx, ext);
}

fn init_secrets_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "secrets_tour", ext);
    secrets_tour::init(cx, ext);
}

fn init_settings_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "settings_tour", ext);
    settings_tour::init(cx, ext);
}

fn init_spellcheck_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "spellcheck_tour", ext);
    spellcheck_tour::init(cx, ext);
}

fn init_system_events_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "system_events_tour", ext);
    system_events_tour::init(cx, ext);
}

fn init_text_area_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "text_area_tour", ext);
    text_area_tour::init(cx, ext);
}

fn init_theme_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "theme_tour", ext);
    theme_tour::init(cx, ext);
}

fn init_themes_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "themes_tour", ext);
    themes_tour::init(cx, ext);
}

fn init_tray_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "tray_tour", ext);
    tray_tour::init(cx, ext);
}

fn init_tree_view_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "tree_view_tour", ext);
    tree_view_tour::init(cx, ext);
}

fn init_undo_stack_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "undo_stack_tour", ext);
    undo_stack_tour::init(cx, ext);
}

fn init_virtual_list_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "virtual_list_tour", ext);
    virtual_list_tour::init(cx, ext);
}

fn init_websocket_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "websocket_tour", ext);
    websocket_tour::init(cx, ext);
}

fn init_window_options_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "window_options_tour", ext);
    window_options_tour::init(cx, ext);
}

fn init_window_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "window_tour", ext);
    window_tour::init(cx, ext);
}

fn init_windows_forced_colors_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "windows_forced_colors_tour", ext);
    windows_forced_colors_tour::init(cx, ext);
}

#[derive(Default)]
struct Handles(BTreeMap<String, Extension>);
impl Global for Handles {}
fn remember(cx: &mut App, name: &str, ext: &Extension) {
    cx.default_global::<Handles>()
        .0
        .insert(name.to_owned(), ext.clone());
}
pub(super) fn open(name: &str, _owner: &Extension, window: &mut gpui::Window, cx: &mut App) {
    if let Some(ext) = cx.global::<Handles>().0.get(name).cloned() {
        ext.open_page(window, cx, &format!("tour:{name}"));
    }
}
pub(super) fn focus(name: &str, window: &mut gpui::Window, cx: &mut App) {
    if let Some(ext) = cx.global::<Handles>().0.get(name).cloned() {
        ext.focus_page(window, cx, &format!("tour:{name}"));
    }
}
pub(super) fn run(tour: &Tour, case: &str, cx: &mut App) -> std::io::Result<u32> {
    let group = tracing::info_span!(
        "tour-run",
        tour = tour.name,
        case,
        pid = tracing::field::Empty
    );
    let _group = group.enter();
    let result = (|| {
        let mut env = BTreeMap::new();
        env.insert(tour.variable.into(), case.into());
        let home = fresh_home()?;
        env.insert(
            crate::startup::application().product.home_variable().into(),
            home.into_os_string(),
        );
        if tour.name == "managed_config_tour" {
            let policy = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../examples/managed_config_tour/policies")
                .join(format!("{case}.json"));
            env.insert("YARD_POLICY_FILE".into(), policy.into_os_string());
        }
        let request = RunRequest {
            program: std::env::current_exe()?,
            args: vec!["dev".into()],
            env,
            env_remove: catalog()
                .iter()
                .filter(|other| other.name != tour.name)
                .map(|other| other.variable.into())
                .collect(),
        };
        match cx.try_global::<Starter>() {
            Some(starter) => (starter.0)(&request),
            None => {
                let mut command = std::process::Command::new(&request.program);
                command.args(&request.args);
                for key in &request.env_remove {
                    command.env_remove(key);
                }
                command.env_remove("YARD_POLICY_FILE");
                // TODO(foreground-blocking): The tour button starts a process synchronously. Spawn it in a background task.
                // https://github.com/Riso-platform-factory/YARD/issues/223
                #[allow(
                    clippy::disallowed_methods,
                    reason = "TODO(foreground-blocking): tour launch"
                )]
                command.envs(&request.env).spawn().map(|child| child.id())
            }
        }
    })();
    match &result {
        Ok(pid) => {
            group.record("pid", pid);
            tracing::info!("started own window");
        }
        Err(error) => {
            tracing::error!(%error, "could not start own window");
        }
    }
    result
}
fn fresh_home() -> std::io::Result<PathBuf> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    loop {
        let number = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let home = std::env::temp_dir().join(format!("yard-tour-{}-{number}", std::process::id()));
        // TODO(foreground-blocking): Tour launch creates a home on the UI thread. Prepare it in the launch task.
        // https://github.com/Riso-platform-factory/YARD/issues/223
        #[allow(
            clippy::disallowed_methods,
            reason = "TODO(foreground-blocking): tour home"
        )]
        match std::fs::create_dir(&home) {
            Ok(()) => return Ok(home),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
}

pub(super) fn case_description(cx: &gpui::App, tour: &str, case: &str) -> gpui::SharedString {
    yard_i18n::t(cx, &format!("tour_list.case.{tour}.{case}"))
}

fn init_markdown_tour(cx: &mut App, ext: &Extension) {
    remember(cx, "markdown_tour", ext);
    markdown_tour::init(cx, ext);
}
