//! Acceptance tests for `app-lifecycle` (#30), part B:
//! the sample application's standard menus (`App`, `File`, `Edit`, `View`, `Window`),
//! their action names, `OsAction` annotations, default key bindings, and Vietnamese
//! localization (including keeping literal `"Window"` on macOS while translating its
//! native title through `yard_shell.window`, as #21 requires).

use gpui::{App, Menu, MenuItem, OsAction, TestAppContext};
use serde_json::json;
use yard_test::{TestApp, capture_logs};

yard_test::install_before_main!();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExpectedOsAction {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
}

impl From<OsAction> for ExpectedOsAction {
    fn from(action: OsAction) -> Self {
        match action {
            OsAction::Undo => Self::Undo,
            OsAction::Redo => Self::Redo,
            OsAction::Cut => Self::Cut,
            OsAction::Copy => Self::Copy,
            OsAction::Paste => Self::Paste,
            OsAction::SelectAll => Self::SelectAll,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum MenuEntry {
    Separator,
    Action {
        label: String,
        action: &'static str,
        os_action: Option<ExpectedOsAction>,
        keys: Vec<String>,
    },
}

fn bound_keys(cx: &App, action: &dyn gpui::Action) -> Vec<String> {
    let os = cx.platform_info().os;
    let keymap = cx.key_bindings();
    let keymap = keymap.borrow();
    keymap
        .bindings_for_action(action)
        .filter(|binding| {
            !matches!(action.name(), "yard::Undo" | "yard::Redo")
                || binding
                    .predicate()
                    .is_some_and(|predicate| predicate.to_string() == "Shell")
        })
        .map(|binding| {
            binding
                .keystrokes()
                .iter()
                .map(|keystroke| keystroke.unparse(os))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect()
}

fn extract_entries(menu: &Menu, cx: &App) -> Vec<MenuEntry> {
    menu.items
        .iter()
        .map(|item| match item {
            MenuItem::Separator => MenuEntry::Separator,
            MenuItem::Action {
                name,
                action,
                os_action,
                ..
            } => MenuEntry::Action {
                label: name.to_string(),
                action: action.name(),
                os_action: os_action.map(ExpectedOsAction::from),
                keys: bound_keys(cx, action.as_ref()),
            },
            MenuItem::Submenu(sub) => {
                panic!("unexpected submenu {:?} in menu {:?}", sub.name, menu.name)
            }
            MenuItem::SystemMenu(sys) => {
                panic!(
                    "unexpected system menu {:?} in menu {:?}",
                    sys.name, menu.name
                )
            }
        })
        .collect()
}

fn action_entries(entries: &[MenuEntry]) -> Vec<MenuEntry> {
    entries
        .iter()
        .filter(|entry| !matches!(entry, MenuEntry::Separator))
        .cloned()
        .collect()
}

fn action(
    label: impl Into<String>,
    action: &'static str,
    os_action: Option<ExpectedOsAction>,
    keys: &[&str],
) -> MenuEntry {
    MenuEntry::Action {
        label: label.into(),
        action,
        os_action,
        keys: keys.iter().map(|key| (*key).to_owned()).collect(),
    }
}

fn boot_sample_app(cx: &mut TestAppContext, settings: serde_json::Value) -> TestApp {
    let application = yard::startup::application();
    let mut builder = TestApp::builder()
        .application(application)
        .settings(settings);
    for &(name, init) in yard::startup::EXTENSIONS {
        builder = builder.extension(name, init);
    }
    cx.update(yard::menus::register_catalogs);
    builder.menus(yard::menus::menus).boot(cx)
}

#[gpui::test]
fn sample_app_menus_include_standard_menus_actions_os_actions_and_keys(cx: &mut TestAppContext) {
    capture_logs(|trace| {
        let application = yard::startup::application();
        let product_name = application.product.name;
        let _app = boot_sample_app(cx, json!({}));

        cx.read(|cx| {
            assert_eq!(yard_i18n::locale(cx).as_str(), "en");
            let menus = cx.get_menus().expect("GPUI App stores the menus");
            let names: Vec<&str> = menus.iter().map(|menu| menu.name.as_ref()).collect();
            assert_eq!(
                names,
                [product_name, "File", "Edit", "View", "Window", "Help"],
                "sample app must expose App, File, Edit, View, Window, and Help menus in order"
            );
            assert!(
                menus.iter().all(|menu| !menu.disabled),
                "no top-level menu should be disabled"
            );

            // 1. App menu: Settings first, then platform actions and Quit.
            let app_entries = extract_entries(&menus[0], cx);
            #[cfg(target_os = "macos")]
            assert_eq!(
                app_entries,
                vec![
                    action("Settings…", "settings_editor::Open", None, &["cmd-,"]),
                    MenuEntry::Separator,
                    action(
                        format!("Hide {product_name}"),
                        "yard::HideApp",
                        None,
                        &["cmd-h"],
                    ),
                    action("Hide Others", "yard::HideOthers", None, &["alt-cmd-h"]),
                    action("Show All", "yard::ShowAll", None, &[]),
                    MenuEntry::Separator,
                    action(
                        format!("Quit {product_name}"),
                        "yard::Quit",
                        None,
                        &["cmd-q"],
                    ),
                ],
                "macOS App menu must start with Settings and a separator"
            );
            #[cfg(not(target_os = "macos"))]
            assert_eq!(
                app_entries,
                vec![
                    action("Settings…", "settings_editor::Open", None, &["ctrl-,"]),
                    MenuEntry::Separator,
                    action(
                        format!("Quit {product_name}"),
                        "yard::Quit",
                        None,
                        &["ctrl-q"]
                    ),
                ],
                "non-macOS App menu must have Settings, separator, then Quit"
            );

            // 2. File menu: New Window, Open Recent, Close Window.
            let file_entries = extract_entries(&menus[1], cx);
            #[cfg(target_os = "macos")]
            let (new_window_keys, close_window_keys): (&[&str], &[&str]) =
                (&["cmd-shift-n"], &["cmd-shift-w"]);
            #[cfg(not(target_os = "macos"))]
            let (new_window_keys, close_window_keys): (&[&str], &[&str]) =
                (&["ctrl-shift-n"], &["ctrl-shift-w"]);
            assert_eq!(
                action_entries(&file_entries),
                vec![
                    action("New Window", "yard::NewWindow", None, new_window_keys),
                    action("Open Recent…", "yard::OpenRecent", None, &[]),
                    action("Close Window", "yard::CloseWindow", None, close_window_keys),
                ],
                "File menu must list New Window, Open Recent, and Close Window with their keys"
            );

            // 3. Edit menu: Undo, Redo, Cut, Copy, Paste, Select All, each with its OsAction.
            let edit_entries = extract_entries(&menus[2], cx);
            #[cfg(target_os = "macos")]
            let edit_expected = vec![
                action(
                    "Undo",
                    "yard::Undo",
                    Some(ExpectedOsAction::Undo),
                    &["cmd-z"],
                ),
                action(
                    "Redo",
                    "yard::Redo",
                    Some(ExpectedOsAction::Redo),
                    &["cmd-shift-z"],
                ),
                action(
                    "Cut",
                    "text_input::Cut",
                    Some(ExpectedOsAction::Cut),
                    &["cmd-x"],
                ),
                action(
                    "Copy",
                    "text_input::Copy",
                    Some(ExpectedOsAction::Copy),
                    &["cmd-c"],
                ),
                action(
                    "Paste",
                    "text_input::Paste",
                    Some(ExpectedOsAction::Paste),
                    &["cmd-v"],
                ),
                action(
                    "Select All",
                    "text_input::SelectAll",
                    Some(ExpectedOsAction::SelectAll),
                    &["cmd-a"],
                ),
            ];
            #[cfg(not(target_os = "macos"))]
            let edit_expected = vec![
                action(
                    "Undo",
                    "yard::Undo",
                    Some(ExpectedOsAction::Undo),
                    &["ctrl-z"],
                ),
                action(
                    "Redo",
                    "yard::Redo",
                    Some(ExpectedOsAction::Redo),
                    &["ctrl-y", "ctrl-shift-z"],
                ),
                action(
                    "Cut",
                    "text_input::Cut",
                    Some(ExpectedOsAction::Cut),
                    &["shift-delete", "ctrl-x"],
                ),
                action(
                    "Copy",
                    "text_input::Copy",
                    Some(ExpectedOsAction::Copy),
                    &["ctrl-insert", "ctrl-c"],
                ),
                action(
                    "Paste",
                    "text_input::Paste",
                    Some(ExpectedOsAction::Paste),
                    &["shift-insert", "ctrl-v"],
                ),
                action(
                    "Select All",
                    "text_input::SelectAll",
                    Some(ExpectedOsAction::SelectAll),
                    &["ctrl-a"],
                ),
            ];
            assert_eq!(
                action_entries(&edit_entries),
                edit_expected,
                "Edit menu must list Undo, Redo, Cut, Copy, Paste, Select All as os_actions"
            );

            // 4. View menu: unchanged from before part B.
            let view_entries = extract_entries(&menus[3], cx);
            #[cfg(target_os = "macos")]
            let view_expected = vec![
                action("Zoom", "yard::ToggleZoom", None, &["shift-escape"]),
                action("Hide Node", "yard::Hide", None, &[]),
                MenuEntry::Separator,
                action(
                    "Select Next Tab",
                    "yard::SelectNextTab",
                    None,
                    &["cmd-}", "alt-cmd-right"],
                ),
                action(
                    "Select Previous Tab",
                    "yard::SelectPreviousTab",
                    None,
                    &["cmd-{", "alt-cmd-left"],
                ),
                MenuEntry::Separator,
                action("Focus Left", "yard::FocusLeft", None, &["cmd-k cmd-left"]),
                action(
                    "Focus Right",
                    "yard::FocusRight",
                    None,
                    &["cmd-k cmd-right"],
                ),
                action("Focus Up", "yard::FocusUp", None, &["cmd-k cmd-up"]),
                action("Focus Down", "yard::FocusDown", None, &["cmd-k cmd-down"]),
                MenuEntry::Separator,
                action(
                    "Increase Interface Size",
                    "yard::IncreaseInterfaceSize",
                    None,
                    &["cmd-=", "cmd-+"],
                ),
                action(
                    "Decrease Interface Size",
                    "yard::DecreaseInterfaceSize",
                    None,
                    &["cmd--"],
                ),
                action(
                    "Reset Interface Size",
                    "yard::ResetInterfaceSize",
                    None,
                    &["cmd-0"],
                ),
            ];
            #[cfg(not(target_os = "macos"))]
            let view_expected = vec![
                action(
                    "Enter Full Screen",
                    "yard::ToggleFullScreen",
                    None,
                    &["f11"],
                ),
                action("Zoom", "yard::ToggleZoom", None, &["shift-escape"]),
                action("Hide Node", "yard::Hide", None, &[]),
                MenuEntry::Separator,
                action(
                    "Select Next Tab",
                    "yard::SelectNextTab",
                    None,
                    &["ctrl-pagedown"],
                ),
                action(
                    "Select Previous Tab",
                    "yard::SelectPreviousTab",
                    None,
                    &["ctrl-pageup"],
                ),
                MenuEntry::Separator,
                action("Focus Left", "yard::FocusLeft", None, &["ctrl-k ctrl-left"]),
                action(
                    "Focus Right",
                    "yard::FocusRight",
                    None,
                    &["ctrl-k ctrl-right"],
                ),
                action("Focus Up", "yard::FocusUp", None, &["ctrl-k ctrl-up"]),
                action("Focus Down", "yard::FocusDown", None, &["ctrl-k ctrl-down"]),
                MenuEntry::Separator,
                action(
                    "Increase Interface Size",
                    "yard::IncreaseInterfaceSize",
                    None,
                    &["ctrl-=", "ctrl-+"],
                ),
                action(
                    "Decrease Interface Size",
                    "yard::DecreaseInterfaceSize",
                    None,
                    &["ctrl--"],
                ),
                action(
                    "Reset Interface Size",
                    "yard::ResetInterfaceSize",
                    None,
                    &["ctrl-0"],
                ),
            ];
            assert_eq!(
                view_entries, view_expected,
                "View menu must list the interface size actions last after a separator"
            );

            // 5. Window menu: Minimize, Zoom, and Always on Top.
            let window_entries = extract_entries(&menus[4], cx);
            #[cfg(target_os = "macos")]
            let minimize_keys: &[&str] = &["cmd-m"];
            #[cfg(not(target_os = "macos"))]
            let minimize_keys: &[&str] = &[];
            #[cfg(target_os = "macos")]
            let (close_key, reopen_key) = ("cmd-w", "cmd-shift-t");
            #[cfg(not(target_os = "macos"))]
            let (close_key, reopen_key) = ("ctrl-w", "ctrl-shift-t");
            for entry in [
                action("Select Next Page", "yard::SelectNextPage", None, &["ctrl-tab"]),
                action(
                    "Select Previous Page",
                    "yard::SelectPreviousPage",
                    None,
                    &["ctrl-shift-tab"],
                ),
                action("Close Tab", "yard::CloseTab", None, &[close_key]),
                action(
                    "Reopen Closed Tab",
                    "yard::ReopenClosedTab",
                    None,
                    &[reopen_key],
                ),
            ] {
                assert!(window_entries.contains(&entry), "missing {entry:?}");
            }
            let close_pos = window_entries
                .iter()
                .position(|entry| {
                    matches!(entry, MenuEntry::Action { action, .. } if *action == "yard::CloseTab")
                })
                .expect("Close Tab entry");
            let reopen_pos = window_entries
                .iter()
                .position(|entry| {
                    matches!(entry, MenuEntry::Action { action, .. } if *action == "yard::ReopenClosedTab")
                })
                .expect("Reopen Closed Tab entry");
            assert_eq!(
                reopen_pos,
                close_pos + 1,
                "Reopen Closed Tab must appear immediately after Close Tab"
            );
            assert!(
                !window_entries.iter().any(|entry| {
                    matches!(entry, MenuEntry::Action { action, .. } if *action == "yard::ClosePage")
                }),
                "Close Page must be replaced by Close Tab in the Window menu"
            );
            assert_eq!(
                action_entries(&window_entries)
                    .into_iter()
                    .filter(|entry| !matches!(
                        entry,
                        MenuEntry::Action { action, .. }
                            if [
                                "yard::SelectNextPage",
                                "yard::SelectPreviousPage",
                                "yard::CloseTab",
                                "yard::ReopenClosedTab",
                            ]
                            .contains(action)
                    ))
                    .collect::<Vec<_>>(),
                vec![
                    action("Minimize", "yard::Minimize", None, minimize_keys),
                    action("Zoom", "yard::Zoom", None, &[]),
                    action("Always on Top", "yard::ToggleAlwaysOnTop", None, &[]),
                ],
                "Window menu must list Minimize, Zoom, and Always on Top with their keys"
            );

            // 6. Help menu: Copy System Information.
            let help_entries = extract_entries(&menus[5], cx);
            assert_eq!(
                help_entries,
                vec![action(
                    "Copy System Information",
                    "yard::CopySystemInfo",
                    None,
                    &[],
                )],
                "Help menu must contain Copy System Information mapped to yard::CopySystemInfo"
            );
        });

        trace.assert_no_errors();
    });
}

#[gpui::test]
fn sample_app_menus_translate_to_vietnamese_while_keeping_macos_window_name(
    cx: &mut TestAppContext,
) {
    capture_logs(|trace| {
        let application = yard::startup::application();
        let product_name = application.product.name;

        // First boot in English to record the English labels for direct comparison.
        let app = boot_sample_app(cx, json!({}));
        let en_menus: Vec<(String, Vec<MenuEntry>)> = cx.read(|cx| {
            let menus = cx.get_menus().expect("GPUI App stores the menus");
            menus
                .iter()
                .map(|menu| (menu.name.to_string(), extract_entries(menu, cx)))
                .collect()
        });
        assert_eq!(en_menus.len(), 6, "expected 6 standard menus");

        // Switch settings to Vietnamese and rebuild menus live.
        #[cfg(target_os = "macos")]
        let before_switch = trace.lines().len();
        app.write_settings(cx, json!({ "language": { "locale": "vi" } }));

        let vi_menus: Vec<(String, Vec<MenuEntry>)> = cx.read(|cx| {
            assert_eq!(yard_i18n::locale(cx).as_str(), "vi");
            let menus = cx.get_menus().expect("GPUI App stores the menus");
            menus
                .iter()
                .map(|menu| (menu.name.to_string(), extract_entries(menu, cx)))
                .collect()
        });
        assert_eq!(vi_menus.len(), en_menus.len());

        // App menu keeps the product name.
        assert_eq!(vi_menus[0].0, product_name);
        #[cfg(target_os = "macos")]
        let settings_keys: &[&str] = &["cmd-,"];
        #[cfg(not(target_os = "macos"))]
        let settings_keys: &[&str] = &["ctrl-,"];
        assert_eq!(
            &vi_menus[0].1[..2],
            &[
                action("Cài đặt…", "settings_editor::Open", None, settings_keys),
                MenuEntry::Separator,
            ],
        );

        // File, Edit, and View titles are translated into Vietnamese.
        for index in 1..=3 {
            let (en_name, _) = &en_menus[index];
            let (vi_name, _) = &vi_menus[index];
            assert_ne!(
                vi_name, en_name,
                "menu #{index} title must translate into Vietnamese"
            );
            assert!(
                !vi_name.starts_with("app.") && !vi_name.starts_with("yard_shell."),
                "menu #{index} title must not fall back to a raw key: {vi_name:?}"
            );
        }

        // Window menu title: literal "Window" on macOS (#21 contract), translated elsewhere.
        #[cfg(target_os = "macos")]
        {
            assert_eq!(
                vi_menus[4].0, "Window",
                "macOS Window menu must keep literal name \"Window\" even in Vietnamese"
            );
            assert!(
                trace.lines()[before_switch..].iter().any(|line| {
                    line.target.starts_with("yard_i18n")
                        && line.message == "translated"
                        && line.fields.get("key").map(String::as_str) == Some("yard_shell.window")
                }),
                "yard_shell::set_menus must look up yard_shell.window in vi for the macOS Window menu"
            );
            let translated_window_title = cx.read(|cx| yard_i18n::t(cx, "yard_shell.window"));
            assert_ne!(
                translated_window_title.as_ref(),
                "Window",
                "yard_shell.window must translate \"Window\" in Vietnamese"
            );
        }
        #[cfg(not(target_os = "macos"))]
        {
            assert_ne!(
                vi_menus[4].0, "Window",
                "non-macOS Window menu title must translate into Vietnamese"
            );
            assert!(
                !vi_menus[4].0.starts_with("app.") && !vi_menus[4].0.starts_with("yard_shell."),
                "non-macOS Window menu title must not fall back to a raw key: {:?}",
                vi_menus[4].0
            );
        }

        // Help menu title: literal "Help" on macOS so macOS recognises it, translated elsewhere.
        #[cfg(target_os = "macos")]
        assert_eq!(
            vi_menus[5].0, "Help",
            "macOS Help menu must keep literal name \"Help\" even in Vietnamese"
        );
        #[cfg(not(target_os = "macos"))]
        {
            assert_ne!(
                vi_menus[5].0, "Help",
                "non-macOS Help menu title must translate into Vietnamese"
            );
            assert!(
                !vi_menus[5].0.starts_with("app.") && !vi_menus[5].0.starts_with("yard_shell."),
                "non-macOS Help menu title must not fall back to a raw key: {:?}",
                vi_menus[5].0
            );
        }

        // Every menu preserves item structure, action names, OsActions, and keys while
        // translating every label into Vietnamese.
        for (menu_index, ((_, en_items), (_, vi_items))) in
            en_menus.iter().zip(vi_menus.iter()).enumerate()
        {
            assert_eq!(
                vi_items.len(),
                en_items.len(),
                "menu #{menu_index} must keep the same item count in vi"
            );
            for (en_item, vi_item) in en_items.iter().zip(vi_items.iter()) {
                match (en_item, vi_item) {
                    (MenuEntry::Separator, MenuEntry::Separator) => {}
                    (
                        MenuEntry::Action {
                            label: en_label,
                            action: en_action,
                            os_action: en_os,
                            keys: en_keys,
                        },
                        MenuEntry::Action {
                            label: vi_label,
                            action: vi_action,
                            os_action: vi_os,
                            keys: vi_keys,
                        },
                    ) => {
                        assert_eq!(vi_action, en_action);
                        assert_eq!(vi_os, en_os);
                        assert_eq!(vi_keys, en_keys);
                        assert_ne!(
                            vi_label, en_label,
                            "menu #{menu_index} item {vi_action} must translate into Vietnamese"
                        );
                        assert!(
                            !vi_label.starts_with("app.") && !vi_label.starts_with("yard_shell."),
                            "menu #{menu_index} item {vi_action} must not fall back to a raw key: {vi_label:?}"
                        );
                        if matches!(*vi_action, "yard::Quit" | "yard::HideApp") {
                            assert!(
                                vi_label.contains(product_name),
                                "{vi_action} Vietnamese label must interpolate product name {product_name:?}, got {vi_label:?}"
                            );
                        }
                    }
                    _ => panic!(
                        "menu #{menu_index} structure changed between en ({en_item:?}) and vi ({vi_item:?})"
                    ),
                }
            }
        }

        trace.assert_no_errors();
    });
}

#[gpui::test]
fn sample_app_boots_directly_into_vietnamese_menus_and_keeps_macos_window_name(
    cx: &mut TestAppContext,
) {
    capture_logs(|trace| {
        let application = yard::startup::application();
        let product_name = application.product.name;
        let _app = boot_sample_app(cx, json!({ "language": { "locale": "vi" } }));

        cx.read(|cx| {
            assert_eq!(yard_i18n::locale(cx).as_str(), "vi");
            let menus = cx.get_menus().expect("GPUI App stores the menus");
            assert_eq!(menus.len(), 6, "expected 6 standard menus");
            assert_eq!(menus[0].name.as_ref(), product_name);
            #[cfg(target_os = "macos")]
            let settings_keys: &[&str] = &["cmd-,"];
            #[cfg(not(target_os = "macos"))]
            let settings_keys: &[&str] = &["ctrl-,"];
            assert_eq!(
                &extract_entries(&menus[0], cx)[..2],
                &[
                    action("Cài đặt…", "settings_editor::Open", None, settings_keys),
                    MenuEntry::Separator,
                ],
            );
            assert_ne!(menus[1].name.as_ref(), "File");
            assert_ne!(menus[2].name.as_ref(), "Edit");
            assert_ne!(menus[3].name.as_ref(), "View");
            #[cfg(target_os = "macos")]
            assert_eq!(
                menus[4].name.as_ref(),
                "Window",
                "macOS Window menu must keep literal \"Window\" at startup in vi"
            );
            #[cfg(not(target_os = "macos"))]
            assert_ne!(
                menus[4].name.as_ref(),
                "Window",
                "non-macOS Window menu must translate at startup in vi"
            );
            #[cfg(target_os = "macos")]
            assert_eq!(
                menus[5].name.as_ref(),
                "Help",
                "macOS Help menu must keep literal \"Help\" at startup in vi"
            );
            #[cfg(not(target_os = "macos"))]
            assert_ne!(
                menus[5].name.as_ref(),
                "Help",
                "non-macOS Help menu must translate at startup in vi"
            );
        });

        #[cfg(target_os = "macos")]
        assert!(
            trace.lines().iter().any(|line| {
                line.target.starts_with("yard_i18n")
                    && line.message == "translated"
                    && line.fields.get("key").map(String::as_str) == Some("yard_shell.window")
            }),
            "startup in vi must look up yard_shell.window for the macOS Window menu"
        );

        trace.assert_no_errors();
    });
}

#[test]
fn help_menu_title_exists_in_english_and_vietnamese_catalogs() {
    let en: serde_json::Value =
        serde_json::from_str(include_str!("../locales/en.json")).expect("valid en.json");
    let vi: serde_json::Value =
        serde_json::from_str(include_str!("../locales/vi.json")).expect("valid vi.json");

    assert_eq!(
        en.get("menu.help").and_then(serde_json::Value::as_str),
        Some("Help"),
        "app/yard/locales/en.json must define menu.help"
    );
    let vi_value = vi
        .get("menu.help")
        .and_then(serde_json::Value::as_str)
        .expect("app/yard/locales/vi.json must define menu.help");
    assert!(
        !vi_value.trim().is_empty(),
        "app/yard/locales/vi.json menu.help must be non-empty"
    );
    assert_ne!(
        vi_value, "Help",
        "app/yard/locales/vi.json menu.help must be translated"
    );
}
