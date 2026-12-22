use gpui::App;
use yard_shell::Extension;
gpui::actions!(
    tour_list,
    [
        OpenA11yPrefsTour,
        OpenA11yTour,
        OpenAppMenuBarTour,
        OpenAutostartTour,
        OpenBackgroundJobsTour,
        OpenCacheTour,
        OpenClipboardDndTour,
        OpenCloseTour,
        OpenColorsTour,
        OpenContextMenuTour,
        OpenDataTableTour,
        OpenDataTour,
        OpenDatePickersTour,
        OpenDockTaskbarTour,
        OpenDocumentsTour,
        OpenExternalOpenTour,
        OpenFeedbackTour,
        OpenFileDialogTour,
        OpenFileOpenTour,
        OpenFormControlsTour,
        OpenHttpTour,
        OpenGlobalShortcutsTour,
        OpenI18nTour,
        OpenIconSetTour,
        OpenIconsTour,
        OpenImagesTour,
        OpenKeyboardLayoutTour,
        OpenKeyboardNavTour,
        OpenKeysTour,
        OpenLayoutTour,
        OpenLifecycleTour,
        OpenLocaleFormatsTour,
        OpenLogTour,
        OpenManagedConfigTour,
        OpenMarkdownTour,
        OpenMigrateTour,
        OpenNotificationTour,
        OpenPrintingTour,
        OpenRichTextTour,
        OpenSecretsTour,
        OpenSettingsEditorTour,
        OpenSettingsTour,
        OpenSpellcheckTour,
        OpenSystemEventsTour,
        OpenTextAreaTour,
        OpenThemeTour,
        OpenThemesTour,
        OpenToggleTour,
        OpenTrayTour,
        OpenTreeViewTour,
        OpenUndoStackTour,
        OpenVirtualListTour,
        OpenWebsocketTour,
        OpenWindowBarsTour,
        OpenWindowOptionsTour,
        OpenWindowTour,
        OpenWindowsForcedColorsTour
    ]
);
pub(super) fn register(cx: &mut App, extension: &Extension) {
    let owner = extension.clone();
    extension.on_action::<OpenA11yPrefsTour>(cx, move |_, window, cx| {
        super::open(&owner, "a11y_prefs_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenA11yTour>(cx, move |_, window, cx| {
        super::open(&owner, "a11y_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenAppMenuBarTour>(cx, move |_, window, cx| {
        super::open(&owner, "app_menu_bar_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenAutostartTour>(cx, move |_, window, cx| {
        super::open(&owner, "autostart_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenBackgroundJobsTour>(cx, move |_, window, cx| {
        super::open(&owner, "background_jobs_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenCacheTour>(cx, move |_, window, cx| {
        super::open(&owner, "cache_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenClipboardDndTour>(cx, move |_, window, cx| {
        super::open(&owner, "clipboard_dnd_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenCloseTour>(cx, move |_, window, cx| {
        super::open(&owner, "close_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenColorsTour>(cx, move |_, window, cx| {
        super::open(&owner, "colors_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenContextMenuTour>(cx, move |_, window, cx| {
        super::open(&owner, "context_menu_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenDataTableTour>(cx, move |_, window, cx| {
        super::open(&owner, "data_table_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenDataTour>(cx, move |_, window, cx| {
        super::open(&owner, "data_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenDatePickersTour>(cx, move |_, window, cx| {
        super::open(&owner, "date_pickers_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenDockTaskbarTour>(cx, move |_, window, cx| {
        super::open(&owner, "dock_taskbar_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenDocumentsTour>(cx, move |_, window, cx| {
        super::open(&owner, "documents_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenExternalOpenTour>(cx, move |_, window, cx| {
        super::open(&owner, "external_open_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenFeedbackTour>(cx, move |_, window, cx| {
        super::open(&owner, "feedback_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenFileDialogTour>(cx, move |_, window, cx| {
        super::open(&owner, "file_dialog_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenFileOpenTour>(cx, move |_, window, cx| {
        super::open(&owner, "file_open_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenFormControlsTour>(cx, move |_, window, cx| {
        super::open(&owner, "form_controls_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenHttpTour>(cx, move |_, window, cx| {
        super::open(&owner, "http_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenGlobalShortcutsTour>(cx, move |_, window, cx| {
        super::open(&owner, "global_shortcuts_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenI18nTour>(cx, move |_, window, cx| {
        super::open(&owner, "i18n_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenIconSetTour>(cx, move |_, window, cx| {
        super::open(&owner, "icon_set_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenIconsTour>(cx, move |_, window, cx| {
        super::open(&owner, "icons_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenImagesTour>(cx, move |_, window, cx| {
        super::open(&owner, "images_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenKeyboardLayoutTour>(cx, move |_, window, cx| {
        super::open(&owner, "keyboard_layout_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenKeyboardNavTour>(cx, move |_, window, cx| {
        super::open(&owner, "keyboard_nav_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenKeysTour>(cx, move |_, window, cx| {
        super::open(&owner, "keys_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenLayoutTour>(cx, move |_, window, cx| {
        super::open(&owner, "layout_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenLifecycleTour>(cx, move |_, window, cx| {
        super::open(&owner, "lifecycle_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenLocaleFormatsTour>(cx, move |_, window, cx| {
        super::open(&owner, "locale_formats_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenLogTour>(cx, move |_, window, cx| {
        super::open(&owner, "log_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenManagedConfigTour>(cx, move |_, window, cx| {
        super::open(&owner, "managed_config_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenMarkdownTour>(cx, move |_, window, cx| {
        super::open(&owner, "markdown_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenMigrateTour>(cx, move |_, window, cx| {
        super::open(&owner, "migrate_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenNotificationTour>(cx, move |_, window, cx| {
        super::open(&owner, "notification_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenPrintingTour>(cx, move |_, window, cx| {
        super::open(&owner, "printing_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenRichTextTour>(cx, move |_, window, cx| {
        super::open(&owner, "rich_text_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenSecretsTour>(cx, move |_, window, cx| {
        super::open(&owner, "secrets_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenSettingsEditorTour>(cx, move |_, window, cx| {
        super::open(&owner, "settings_editor_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenSettingsTour>(cx, move |_, window, cx| {
        super::open(&owner, "settings_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenSpellcheckTour>(cx, move |_, window, cx| {
        super::open(&owner, "spellcheck_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenSystemEventsTour>(cx, move |_, window, cx| {
        super::open(&owner, "system_events_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenTextAreaTour>(cx, move |_, window, cx| {
        super::open(&owner, "text_area_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenThemeTour>(cx, move |_, window, cx| {
        super::open(&owner, "theme_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenThemesTour>(cx, move |_, window, cx| {
        super::open(&owner, "themes_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenToggleTour>(cx, move |_, window, cx| {
        super::open(&owner, "toggle_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenTrayTour>(cx, move |_, window, cx| {
        super::open(&owner, "tray_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenTreeViewTour>(cx, move |_, window, cx| {
        super::open(&owner, "tree_view_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenUndoStackTour>(cx, move |_, window, cx| {
        super::open(&owner, "undo_stack_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenVirtualListTour>(cx, move |_, window, cx| {
        super::open(&owner, "virtual_list_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenWebsocketTour>(cx, move |_, window, cx| {
        super::open(&owner, "websocket_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenWindowBarsTour>(cx, move |_, window, cx| {
        super::open(&owner, "window_bars_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenWindowOptionsTour>(cx, move |_, window, cx| {
        super::open(&owner, "window_options_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenWindowTour>(cx, move |_, window, cx| {
        super::open(&owner, "window_tour", "palette", window, cx)
    });
    let owner = extension.clone();
    extension.on_action::<OpenWindowsForcedColorsTour>(cx, move |_, window, cx| {
        super::open(&owner, "windows_forced_colors_tour", "palette", window, cx)
    });
}
