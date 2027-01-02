#![cfg(feature = "dev")]
mod tour_tabs_support;
use tour_tabs_support::a11y;
mod window_bars_support;
use gpui::{Role, TestAppContext};
use tour_tabs_support::*;
use yard::dev::tours::{TourKind, catalog};
use yard_test::capture_trace;

yard_test::install_before_main!();

#[gpui::test]
fn palette_contains_one_open_command_for_every_catalog_entry(cx: &mut TestAppContext) {
    capture_trace(|_| {
        let _env = Environment::new(&[]);
        for locale in ["en", "vi"] {
            let mut run = cx.new_app();
            let cx = &mut run;
            let app = builder(locale).boot(cx);
            let mut visual = app.visual(cx);
            #[cfg(target_os = "macos")]
            yard_test::press_key(&mut visual, "cmd-shift-p");
            #[cfg(not(target_os = "macos"))]
            yard_test::press_key(&mut visual, "ctrl-shift-p");
            for entry in catalog() {
                #[cfg(target_os = "macos")]
                yard_test::press_key(&mut visual, "cmd-a");
                #[cfg(not(target_os = "macos"))]
                yard_test::press_key(&mut visual, "ctrl-a");
                if entry.name == "keyboard_layout_tour" {
                    assert_eq!(entry.title, "Keyboard layout");
                }
                let title = entry.title;
                let command = format!(
                    "{} {}",
                    if locale == "en" {
                        "Tours: Open"
                    } else {
                        "Tham quan: Mở"
                    },
                    title
                );
                visual.update(|_, cx| {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(title.into()))
                });
                #[cfg(target_os = "macos")]
                yard_test::press_key(&mut visual, "cmd-v");
                #[cfg(not(target_os = "macos"))]
                yard_test::press_key(&mut visual, "ctrl-v");
                app.draw(cx);
                let matches = nodes(&app, cx)
                    .iter()
                    .filter(|(_, n)| {
                        n.role() == Role::ListBoxOption && n.label() == Some(command.as_str())
                    })
                    .count();
                assert_eq!(matches, 1, "one palette command for {}", entry.name);
            }
        }
    });
}

#[gpui::test]
fn every_own_window_tour_has_a_named_run_button_per_readme_case(cx: &mut TestAppContext) {
    capture_trace(|_| {
        let _env = Environment::new(&[]);
        let app = boot(cx);
        window_bars_support::resize(app.window().into(), cx, 1400., 16000.);
        for entry in catalog()
            .iter()
            .filter(|entry| entry.kind == TourKind::OwnWindow)
        {
            open(&app, cx, entry.name);
            let tree = nodes(&app, cx);
            for case in entry.cases {
                let button = app
                    .visual(cx)
                    .debug_bounds(selector(format!("tour-run:{}:{case}", entry.name)))
                    .expect("run button selector");
                assert!(
                    button.size.width < gpui::px(600.),
                    "{}:{case} must fit its content within the bounded card: {button:?}",
                    entry.name
                );
                let width = button.size.width;
                // Keep the body below the 576 px card cap alongside the open Tours side bar.
                window_bars_support::resize(app.window().into(), cx, 800., 16000.);
                let wider = app
                    .visual(cx)
                    .debug_bounds(selector(format!("tour-run:{}:{case}", entry.name)))
                    .unwrap();
                assert_eq!(
                    width, wider.size.width,
                    "run button must retain its content width below the card cap"
                );
                eprintln!(
                    "run-width {}:{case}: wide={width:?}, narrow={:?}",
                    entry.name, wider.size.width
                );
                window_bars_support::resize(app.window().into(), cx, 1400., 16000.);
                let label = format!("Run {case} in its own window");
                assert!(tree.iter().any(|(_,n)|n.role()==Role::Button && n.label()==Some(label.as_str())),"{} run button {case}",entry.name);
            }
            close(&app, cx, entry.name);
        }
    });
}

#[gpui::test]
fn descriptions_are_searchable_even_when_the_title_does_not_match(cx: &mut TestAppContext) {
    capture_trace(|_| {
        let _env = Environment::new(&[]);
        let app = boot(cx);
        let (entry, word) = catalog()
            .iter()
            .find_map(|e| {
                e.description
                    .split_whitespace()
                    .find(|word| {
                        word.len() > 4
                            && !e
                                .title
                                .to_ascii_lowercase()
                                .contains(&word.to_ascii_lowercase())
                    })
                    .map(|word| (e, word))
            })
            .expect("a descriptive word beyond the title");
        click(&app, cx, "tour-search");
        type_text(&mut app.visual(cx), word);
        app.draw(cx);
        assert!(
            app.visual(cx)
                .debug_bounds(selector(format!("tour-row:{}", entry.name)))
                .is_some(),
            "description text participates in search"
        );
    });
}

#[gpui::test]
fn groups_rows_descriptions_and_tags_follow_catalog_in_title_order(cx: &mut TestAppContext) {
    capture_trace(|_| {
        let _env = Environment::new(&[]);
        let app = boot(cx);
        window_bars_support::resize(app.window().into(), cx, 1400., 16000.);
        let tree = nodes(&app, cx);
        let mut visual = app.visual(cx);
        let mut bottom = gpui::px(0.);
        for (slug, label) in GROUPS {
            let rect = visual
                .debug_bounds(selector(format!("tour-group:{slug}")))
                .unwrap_or_else(|| panic!("missing group {slug}"));
            assert!(rect.top() >= bottom, "group order at {slug}");
            bottom = rect.bottom();
            assert!(
                tree.iter()
                    .any(|(_, n)| n.role() == Role::Group && n.label() == Some(*label)),
                "accessible group {label}"
            );
            let mut entries: Vec<_> = catalog().iter().filter(|e| e.group == *slug).collect();
            entries.sort_by_key(|e| e.title.to_lowercase());
            let mut row_bottom = rect.top();
            for entry in entries {
                let row = visual
                    .debug_bounds(selector(format!("tour-row:{}", entry.name)))
                    .expect("catalog row");
                assert!(row.top() >= row_bottom, "title order at {}", entry.name);
                row_bottom = row.bottom();
                assert!(
                    tree.iter().any(|(_, n)| n.label() == Some(entry.title)
                        && n.description() == Some(entry.description)),
                    "row accessible title and description for {}",
                    entry.name
                );
                if entry.kind == TourKind::OwnWindow {
                    assert!(
                        visual
                            .debug_bounds(selector(format!("tour-tag:{}", entry.name)))
                            .is_some(),
                        "Own window tag for {}",
                        entry.name
                    );
                }
            }
        }
        for name in [
            "clipboard_dnd_tour",
            "tray_tour",
            "notification_tour",
            "secrets_tour",
            "printing_tour",
            "file_dialog_tour",
            "autostart_tour",
            "http_tour",
            "system_events_tour",
            "cache_tour",
            "rich_text_tour",
            "images_tour",
        ] {
            assert!(
                visual
                    .debug_bounds(selector(format!("tour-tag:{name}")))
                    .is_some(),
                "Uses the system tag for {name}"
            );
        }
        let system_row = visual.debug_bounds("tour-row:system_events_tour").unwrap();
        let scale = visual.update(|window, _| window.scale_factor()) as f64;
        assert!(
            tree.iter()
                .any(|(_, node)| node.label() == Some("Uses the system")
                    && node.bounds().is_some_and(|bounds| bounds.y0 / scale
                        >= f64::from(f32::from(system_row.top()))
                        && bounds.y1 / scale <= f64::from(f32::from(system_row.bottom())))),
            "System events must display its Uses the system tag text"
        );
    });
}

#[gpui::test]
fn case_tabs_are_named_in_readme_order_and_not_closable(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    capture_trace(|_| {
        let _env = Environment::new(&[]);
        let app = boot(cx);
        for entry in catalog()
            .iter()
            .filter(|e| e.kind == TourKind::Page && e.cases.len() > 1)
        {
            open(&app, cx, entry.name);
            assert!(
                app.visual(cx)
                    .debug_bounds(selector(format!("tour-cases:{}", entry.name)))
                    .is_some()
            );
            let tree = nodes(&app, cx);
            let cases = tree
                .iter()
                .find(|(_, n)| n.role() == Role::TabList && n.label() == Some("Cases"))
                .expect("Cases tab list");
            let children: Vec<_> = cases
                .1
                .children()
                .iter()
                .filter_map(|id| tree.iter().find(|(i, _)| i == id))
                .collect();
            let tabs: Vec<_> = children
                .iter()
                .filter(|(_, n)| n.role() == Role::Tab)
                .collect();
            assert_eq!(tabs.len(), entry.cases.len());
            for (tab, case) in tabs.iter().zip(entry.cases) {
                assert_eq!(tab.1.label(), Some(*case));
                assert!(
                    !tree.iter().any(|(_, n)| n.role() == Role::Button
                        && n.label() == Some(format!("Close {case}").as_str())),
                    "case tabs cannot close"
                );
            }
            close(&app, cx, entry.name);
        }
    });
}

#[gpui::test]
fn own_window_cases_show_distinct_localized_expected_behaviour(cx: &mut TestAppContext) {
    capture_trace(|_| {
        let _env = Environment::new(&[]);
        for locale in ["en", "vi"] {
            let mut run = cx.new_app();
            let app = builder(locale).boot(&mut run);
            window_bars_support::resize(app.window().into(), &mut run, 1400., 16000.);
            for tour in catalog()
                .iter()
                .filter(|tour| tour.kind == TourKind::OwnWindow)
            {
                open(&app, &mut run, tour.name);
                let tree = nodes(&app, &mut run);
                let mut descriptions = std::collections::BTreeSet::new();
                for case in tour.cases {
                    let key = format!("tour_list.case.{}.{case}", tour.name);
                    let description = run.read(|cx| yard_i18n::t(cx, &key).to_string());
                    assert_ne!(description, key, "missing {locale}: {key}");
                    assert_ne!(
                        description, tour.description,
                        "generic instructions for {key}"
                    );
                    assert!(
                        descriptions.insert(description.clone()),
                        "repeated instructions for {key}"
                    );
                    assert!(
                        tree.iter()
                            .any(|(_, node)| node.label() == Some(description.as_str())),
                        "missing visible instructions {locale}: {key}"
                    );
                }
                close(&app, &mut run, tour.name);
            }
        }
    });
}

#[gpui::test]
fn arrows_focus_named_rows_and_reveal_the_last_row(cx: &mut TestAppContext) {
    capture_trace(|_| {
        let _env = Environment::new(&[]);
        let app = boot(cx);
        window_bars_support::resize(app.window().into(), cx, 1000., 700.);
        click(&app, cx, "tour-search");
        let search_focus = app
            .visual(cx)
            .update(|window, cx| window.focused(cx).unwrap());
        for _ in 0..catalog().len() {
            yard_test::press_key(&mut app.visual(cx), "down");
        }
        app.draw(cx);
        let row_focus = app
            .visual(cx)
            .update(|window, cx| window.focused(cx).unwrap());
        assert_ne!(
            row_focus, search_focus,
            "arrows must move focus out of search"
        );
        assert!(
            !nodes(&app, cx)
                .iter()
                .any(|(_, node)| node.role() == Role::ListItem && node.is_selected() == Some(true)),
            "with no tour page open, no row is selected"
        );
        let bounds = app
            .visual(cx)
            .debug_bounds("tour-row:websocket_tour")
            .expect("last row");
        assert!(
            bounds.top() >= gpui::px(0.) && bounds.bottom() <= gpui::px(700.),
            "focused row is revealed: {bounds:?}"
        );
        yard_test::press_key(&mut app.visual(cx), "enter");
        app.draw(cx);
        assert_eq!(
            app.visual(cx)
                .update(|window, cx| yard_shell::open_pages(window, cx)),
            ["tour:websocket_tour"]
        );
        assert!(
            nodes(&app, cx)
                .iter()
                .any(|(_, node)| node.role() == Role::ListItem
                    && node.label() == Some("WebSocket")
                    && node.is_selected() == Some(true)),
            "opening WebSocket selects its row"
        );
    });
}

fn assert_row_description(app: &yard_test::TestApp, cx: &mut TestAppContext, name: &str) {
    let entry = catalog().iter().find(|entry| entry.name == name).unwrap();
    app.visual(cx).simulate_accessibility_activation();
    app.draw(cx);
    let frame = app.visual(cx).update(|window, _| a11y::last_tree(window));
    let node = &frame
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Role::ListItem && node.label() == Some(entry.title))
        .expect("row own node")
        .1;
    assert_eq!(node.description(), Some(entry.description));
    assert_eq!(
        frame
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == Role::ListItem && node.label() == Some(entry.title))
            .count(),
        1,
        "no duplicate wrapper role"
    );
}

#[gpui::test]
fn tab_focus_drives_enter_arrows_and_descriptions_and_modified_keys_pass_through(
    cx: &mut TestAppContext,
) {
    capture_trace(|_| {
        let _env = Environment::new(&[]);
        let app = boot(cx);
        click(&app, cx, "tour-search");
        yard_test::press_key(&mut app.visual(cx), "tab");
        yard_test::press_key(&mut app.visual(cx), "tab");
        let mut ordered: Vec<_> = catalog().iter().collect();
        ordered.sort_by_key(|entry| {
            (
                GROUPS.iter().position(|(slug, _)| *slug == entry.group),
                entry.title.to_lowercase(),
            )
        });
        let index = 1;
        let focused = ordered[index].name;
        let row_focus = app
            .visual(cx)
            .update(|window, cx| window.focused(cx).unwrap());
        assert_row_description(&app, cx, focused);
        for key in ["shift-enter", "cmd-down", "ctrl-down", "alt-up"] {
            yard_test::press_key(&mut app.visual(cx), key);
            assert!(
                app.visual(cx)
                    .update(|window, cx| yard_shell::open_pages(window, cx))
                    .is_empty(),
                "{key} must not open a tour"
            );
            assert_eq!(
                app.visual(cx)
                    .update(|window, cx| window.focused(cx).unwrap()),
                row_focus,
                "{key} must not move row focus"
            );
        }
        yard_test::press_key(&mut app.visual(cx), "enter");
        assert_eq!(
            app.visual(cx)
                .update(|window, cx| yard_shell::open_pages(window, cx)),
            [format!("tour:{focused}")],
            "Enter follows Tab focus before any arrow selection"
        );
        close(&app, cx, focused);
        click(&app, cx, "tour-search");
        yard_test::press_key(&mut app.visual(cx), "tab");
        yard_test::press_key(&mut app.visual(cx), "tab");
        assert_eq!(
            app.visual(cx)
                .update(|window, cx| window.focused(cx).unwrap()),
            row_focus
        );
        yard_test::press_key(&mut app.visual(cx), "down");
        let next_focus = app
            .visual(cx)
            .update(|window, cx| window.focused(cx).unwrap());
        assert_ne!(next_focus, row_focus, "down moves focus to the next row");
        assert!(
            !nodes(&app, cx)
                .iter()
                .any(|(_, node)| node.role() == Role::ListItem && node.is_selected() == Some(true)),
            "with no tour page open, moving arrow focus selects no row"
        );
        assert_row_description(&app, cx, ordered[index + 1].name);
        yard_test::press_key(&mut app.visual(cx), "up");
        assert_eq!(
            app.visual(cx)
                .update(|window, cx| window.focused(cx).unwrap()),
            row_focus
        );
        yard_test::press_key(&mut app.visual(cx), "enter");
        assert_eq!(
            app.visual(cx)
                .update(|window, cx| yard_shell::open_pages(window, cx)),
            [format!("tour:{focused}")]
        );
        assert!(
            nodes(&app, cx)
                .iter()
                .any(|(_, node)| node.role() == Role::ListItem
                    && node.label() == Some(ordered[index].title)
                    && node.is_selected() == Some(true)),
            "selected row follows the opened page"
        );
    });
}

#[gpui::test]
fn search_and_rows_follow_group_spacing(cx: &mut TestAppContext) {
    capture_trace(|_| {
        let _env = Environment::new(&[]);
        let app = boot(cx);
        let mut visual = app.visual(cx);
        let search = visual.debug_bounds("tour-search").unwrap();
        let rows = visual.debug_bounds("tour-group:window-and-layout").unwrap();
        let gap = rows.top() - search.bottom();
        assert!(
            gap >= gpui::px(11.5) && gap <= gpui::px(16.5),
            "expected 12..=16 px between search and groups, got {gap:?}"
        );
    });
}
