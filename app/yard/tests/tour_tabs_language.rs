#![cfg(feature = "dev")]
mod tour_tabs_support;
mod window_bars_support;
use gpui::{Bounds, Pixels, Role, TestAppContext};
use std::{sync::Arc, time::Duration};
use tour_tabs_support::*;
use yard_test::capture_trace;

yard_test::install_before_main!();

type A11yTree = Vec<(gpui::accesskit::NodeId, gpui::accesskit::Node)>;

const TOOLTIP_DELAY: Duration = Duration::from_millis(600);

fn node_at(
    tree: &A11yTree,
    role: Role,
    target: Bounds<Pixels>,
    scale: f64,
) -> &gpui::accesskit::Node {
    tree.iter()
        .find_map(|(_, node)| {
            if node.role() != role {
                return None;
            }
            let rect = node.bounds()?;
            let tol = 2.0;
            let matches = ((rect.x0 / scale) as f32 - f32::from(target.left())).abs() <= tol
                && ((rect.y0 / scale) as f32 - f32::from(target.top())).abs() <= tol
                && ((rect.x1 / scale) as f32 - f32::from(target.right())).abs() <= tol
                && ((rect.y1 / scale) as f32 - f32::from(target.bottom())).abs() <= tol;
            matches.then_some(node)
        })
        .unwrap_or_else(|| panic!("missing {role:?} node at {target:?}"))
}

fn node_inside(
    tree: &A11yTree,
    role: Role,
    container: Bounds<Pixels>,
    scale: f64,
) -> &gpui::accesskit::Node {
    let tol = 2.0;
    let matches: Vec<_> = tree
        .iter()
        .filter_map(|(_, node)| {
            if node.role() != role {
                return None;
            }
            let rect = node.bounds()?;
            let inside = rect.x1 > rect.x0
                && rect.y1 > rect.y0
                && (rect.x0 / scale) as f32 >= f32::from(container.left()) - tol
                && (rect.y0 / scale) as f32 >= f32::from(container.top()) - tol
                && (rect.x1 / scale) as f32 <= f32::from(container.right()) + tol
                && (rect.y1 / scale) as f32 <= f32::from(container.bottom()) + tol;
            inside.then_some(node)
        })
        .collect();
    assert_eq!(
        matches.len(),
        1,
        "expected exactly one {role:?} node inside {container:?}, found {}",
        matches.len()
    );
    matches[0]
}

#[gpui::test]
fn keyboard_layout_tab_and_both_palette_catalogs_match_the_card_title(cx: &mut TestAppContext) {
    capture_trace(|_| {
        let _env = Environment::new(&[]);
        assert_eq!(
            yard::dev::tours::catalog()
                .iter()
                .find(|entry| entry.name == "keyboard_layout_tour")
                .unwrap()
                .title,
            "Keyboard layout"
        );
        for locale in ["en", "vi"] {
            let mut run = cx.new_app();
            let app = builder(locale).boot(&mut run);
            let key = "tour_list.action.open_keyboard_layout_tour";
            let label = run.read(|cx| yard_i18n::t(cx, key).to_string());
            assert_eq!(
                label,
                format!(
                    "{} Keyboard layout",
                    if locale == "en" {
                        "Tours: Open"
                    } else {
                        "Tham quan: Mở"
                    }
                )
            );
            open(&app, &mut run, "keyboard_layout_tour");
            selected(&app, &mut run, "Keyboard layout");
        }
    });
}

#[gpui::test]
fn list_owned_labels_are_translated_in_en_and_vi_but_tour_titles_and_cases_stay_english(
    cx: &mut TestAppContext,
) {
    capture_trace(|_| {
        let _env = Environment::new(&[]);
        for locale in ["en", "vi"] {
            let mut run = cx.new_app();
            let app = builder(locale).boot(&mut run);
            window_bars_support::resize(app.window().into(), &mut run, 1400., 16000.);
            let tree = nodes(&app, &mut run);
            let list = tree
                .iter()
                .find(|(_, n)| n.role() == Role::List)
                .expect("Tours accessible list");
            let list_name = list.1.label().expect("localized list name");
            if locale == "en" {
                assert_eq!(list_name, "Tours");
            } else {
                assert!(!list_name.is_empty());
                assert_ne!(list_name, "Tours");
            }
            assert!(
                tree.iter()
                    .any(|(_, n)| n.role() == Role::Button && n.label() == Some(list_name)),
                "{locale}: Activity Bar icon carries the localized Tours title"
            );
            assert!(
                tree.iter()
                    .any(|(_, n)| n.role() == Role::Group && n.label() == Some(list_name)),
                "{locale}: left side bar group carries the localized Tours title"
            );
            assert!(
                app.visual(&run).debug_bounds("tours-hint").is_some(),
                "{locale}: root hint label must be drawn when no page is open"
            );
            if locale == "en" {
                assert!(
                    tree.iter()
                        .any(|(_, n)| n.label() == Some("Choose a tour in the Tours side bar")),
                    "English root hint label"
                );
            } else {
                assert!(
                    !tree
                        .iter()
                        .any(|(_, n)| n.label() == Some("Choose a tour in the Tours side bar")),
                    "Vietnamese root hint must be translated"
                );
            }
            for (_, heading) in GROUPS {
                assert_eq!(
                    tree.iter()
                        .any(|(_, n)| n.role() == Role::Group && n.label() == Some(*heading)),
                    locale == "en",
                    "group heading {heading} under {locale}"
                );
            }
            for tag in ["Own window", "Uses the system"] {
                assert_eq!(
                    tree.iter().any(|(_, n)| n.label() == Some(tag)),
                    locale == "en",
                    "tag {tag} under {locale}"
                );
            }
            let initial_labels: std::collections::BTreeSet<_> = tree
                .iter()
                .filter_map(|(_, n)| n.label().map(str::to_owned))
                .collect();
            click(&app, &mut run, "tour-search");
            type_text(&mut app.visual(&run), "zzzz-no-matching-tour");
            app.draw(&mut run);
            let empty = nodes(&app, &mut run);
            if locale == "en" {
                assert!(
                    empty
                        .iter()
                        .any(|(_, n)| n.label() == Some("No tours match"))
                );
            } else {
                assert!(
                    !empty
                        .iter()
                        .any(|(_, n)| n.label() == Some("No tours match"))
                );
                assert!(
                    empty.iter().any(|(_, n)| n
                        .label()
                        .is_some_and(|label| !label.is_empty() && !initial_labels.contains(label))),
                    "localized empty-search status"
                );
            }
            open(&app, &mut run, "layout_tour");
            let tree = nodes(&app, &mut run);
            assert!(
                tree.iter().any(|(_, n)| n.role() == Role::Button
                    && n.label().is_some_and(|label| label.contains("card")
                        && (if locale == "en" {
                            label == "Run card in its own window"
                        } else {
                            label != "Run card in its own window"
                        }))),
                "case-specific accessible run name"
            );
            open(&app, &mut run, "websocket_tour");
            let tree = nodes(&app, &mut run);
            let cases = tree
                .iter()
                .find(|(_, n)| {
                    n.role() == Role::TabList
                        && n.children().iter().any(|id| {
                            tree.iter().any(|(child, node)| {
                                child == id
                                    && node.role() == Role::Tab
                                    && node.label() == Some("echo")
                            })
                        })
                })
                .expect("case tab list containing echo");
            let case_label = cases.1.label().expect("case list accessible name");
            if locale == "en" {
                assert_eq!(case_label, "Cases");
            } else {
                assert!(!case_label.is_empty());
                assert_ne!(case_label, "Cases");
            }
            assert!(
                tree.iter()
                    .any(|(_, n)| n.role() == Role::Tab && n.label() == Some("echo"))
            );
            assert!(
                tree.iter()
                    .any(|(_, n)| n.role() == Role::Heading && n.label() == Some("WebSocket"))
            );
        }
    });
}

#[gpui::test]
fn localization_uses_english_tour_titles_and_translates_its_demo_heading(cx: &mut TestAppContext) {
    capture_trace(|_| {
        let _env = Environment::new(&[]);
        let entry = yard::dev::tours::catalog()
            .iter()
            .find(|entry| entry.name == "i18n_tour")
            .unwrap();
        assert_eq!(entry.title, "Localization");
        for (locale, title, prefix) in [
            ("en", "Localization", "Tours: Open"),
            ("vi", "Bản địa hóa", "Tham quan: Mở"),
        ] {
            let mut run = cx.new_app();
            let app = builder(locale).boot(&mut run);
            let card_title = run.read(|cx| yard_i18n::t(cx, "i18n_tour.title").to_string());
            assert_eq!(card_title, title);
            if locale == "en" {
                assert_eq!(
                    card_title, entry.title,
                    "English card heading is the tour title"
                );
            }
            assert_eq!(
                run.read(|cx| yard_i18n::t(cx, "tour_list.action.open_i18n_tour").to_string()),
                format!("{prefix} {}", entry.title)
            );
            window_bars_support::resize(app.window().into(), &mut run, 1400., 16000.);
            let catalog_tree = nodes(&app, &mut run);
            let row = catalog_tree
                .iter()
                .find(|(_, node)| {
                    node.role() == Role::ListItem && node.label() == Some(entry.title)
                })
                .expect("localization catalog row");
            open(&app, &mut run, entry.name);
            let tree = nodes(&app, &mut run);
            assert!(
                tree.iter()
                    .any(|(_, node)| node.role() == Role::Heading && node.label() == Some(title))
            );
            let tab = tree
                .iter()
                .find(|(_, node)| node.role() == Role::Tab && node.is_selected() == Some(true))
                .expect("selected localization tab");
            assert!(
                row.1.label() == Some(entry.title) && tab.1.label() == Some(entry.title),
                "{locale}: card={title:?}, catalog={:?}, selected tab={:?}",
                row.1.label(),
                tab.1.label()
            );
        }
    });
}

#[test]
fn tours_view_icon_tooltip_and_sidebar_group_follow_live_locale_switches() {
    capture_trace(|trace| {
        let _env = Environment::new(&[]);
        let text = Arc::new(window_bars_support::TextRecorder::default());
        let mut cx = TestAppContext::build_with_text_system(
            gpui::TestDispatcher::new(0),
            None,
            text.clone(),
        );
        let app = builder("en").boot(&mut cx);
        window_bars_support::resize(app.window().into(), &mut cx, 1400., 900.);

        for (step, (locale, expected, stale)) in [
            ("en", "Tours", "Các chuyến tham quan"),
            ("vi", "Các chuyến tham quan", "Tours"),
            ("en", "Tours", "Các chuyến tham quan"),
        ]
        .into_iter()
        .enumerate()
        {
            // Move pointer away so any prior tooltip closes cleanly before switching locale.
            let away = window_bars_support::bounds(&mut app.visual(&cx), window_bars_support::BODY)
                .center();
            app.visual(&cx)
                .simulate_mouse_move(away, None, Default::default());
            app.draw(&mut cx);

            if step > 0 {
                app.write_settings(
                    &mut cx,
                    serde_json::json!({ "language": { "locale": locale } }),
                );
                app.draw(&mut cx);
            }

            assert_eq!(
                cx.read(|cx| yard_i18n::t(cx, "tour_list.title").to_string()),
                expected,
                "step {step} ({locale}): active catalog must resolve tour_list.title"
            );

            let icon_bounds =
                window_bars_support::bounds(&mut app.visual(&cx), "yard-view-icon-tours");
            let left_bounds =
                window_bars_support::bounds(&mut app.visual(&cx), window_bars_support::LEFT);
            let scale = app.visual(&cx).update(|window, _| window.scale_factor()) as f64;
            let tree = nodes(&app, &mut cx);

            let icon_node = node_at(&tree, Role::Button, icon_bounds, scale);
            assert_eq!(
                icon_node.label(),
                Some(expected),
                "step {step} ({locale}): Activity Bar icon name must follow current language"
            );

            let left_group = node_at(&tree, Role::Group, left_bounds, scale);
            assert_eq!(
                left_group.label(),
                Some(expected),
                "step {step} ({locale}): left side bar group name must follow current language"
            );

            // Confirm neither tooltip string is drawn before hovering the icon.
            text.lines.lock().unwrap().clear();
            cx.read(|cx| cx.text_system().add_fonts(vec![]).unwrap());
            app.draw(&mut cx);
            assert!(
                !text
                    .lines
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|line| line == expected || line == stale),
                "step {step} ({locale}): tooltip text should not appear before hovering"
            );

            // Hover the Activity Bar icon and inspect both the tooltip-show trace and drawn text.
            let group_mark = trace.groups().len();
            text.lines.lock().unwrap().clear();
            cx.read(|cx| cx.text_system().add_fonts(vec![]).unwrap());
            app.visual(&cx)
                .simulate_mouse_move(icon_bounds.center(), None, Default::default());
            app.draw(&mut cx);
            cx.executor().advance_clock(TOOLTIP_DELAY);
            cx.run_until_parked();
            app.draw(&mut cx);

            let tooltip_titles: Vec<_> = trace.groups()[group_mark..]
                .iter()
                .filter(|group| group.name == "tooltip-show")
                .filter_map(|group| group.fields.get("title").cloned())
                .collect();
            assert!(
                tooltip_titles.iter().any(|title| title == expected),
                "step {step} ({locale}): hovering Tours icon must show tooltip {expected:?}, got {tooltip_titles:?}"
            );
            assert!(
                !tooltip_titles.iter().any(|title| title == stale),
                "step {step} ({locale}): tooltip-show must not keep stale {stale:?}, got {tooltip_titles:?}"
            );

            let shaped = text.lines.lock().unwrap().clone();
            assert!(
                shaped.iter().any(|line| line == expected),
                "step {step} ({locale}): hovered tooltip must paint {expected:?}, got {shaped:?}"
            );
            assert!(
                !shaped.iter().any(|line| line == stale),
                "step {step} ({locale}): hovered tooltip must not paint stale {stale:?}, got {shaped:?}"
            );
        }
    });
}

#[test]
fn tours_view_search_placeholder_and_accessible_name_follow_live_locale_switches() {
    capture_trace(|_| {
        let _env = Environment::new(&[]);
        let text = Arc::new(window_bars_support::TextRecorder::default());
        let mut cx = TestAppContext::build_with_text_system(
            gpui::TestDispatcher::new(0),
            None,
            text.clone(),
        );
        let app = builder("en").boot(&mut cx);
        window_bars_support::resize(app.window().into(), &mut cx, 1400., 900.);

        for (step, (locale, expected, stale)) in [
            ("en", "Search tours", "Tìm chuyến tham quan"),
            ("vi", "Tìm chuyến tham quan", "Search tours"),
            ("en", "Search tours", "Tìm chuyến tham quan"),
        ]
        .into_iter()
        .enumerate()
        {
            if step > 0 {
                app.write_settings(
                    &mut cx,
                    serde_json::json!({ "language": { "locale": locale } }),
                );
                app.draw(&mut cx);
            }

            assert_eq!(
                cx.read(|cx| yard_i18n::t(cx, "tour_list.search").to_string()),
                expected,
                "step {step} ({locale}): active catalog must resolve tour_list.search"
            );

            text.lines.lock().unwrap().clear();
            cx.read(|cx| cx.text_system().add_fonts(vec![]).unwrap());
            let tree = nodes(&app, &mut cx);
            let shaped = text.lines.lock().unwrap().clone();

            let search_bounds = window_bars_support::bounds(&mut app.visual(&cx), "tour-search");
            let scale = app.visual(&cx).update(|window, _| window.scale_factor()) as f64;
            let search_node = node_inside(&tree, Role::TextInput, search_bounds, scale);

            assert_eq!(
                search_node.placeholder(),
                Some(expected),
                "step {step} ({locale}): search field placeholder must follow current language"
            );
            assert_eq!(
                search_node.label(),
                Some(expected),
                "step {step} ({locale}): search field accessible name must follow current language"
            );
            assert!(
                shaped.iter().any(|line| line == expected),
                "step {step} ({locale}): search field must paint placeholder {expected:?}, got {shaped:?}"
            );
            assert!(
                !shaped.iter().any(|line| line == stale),
                "step {step} ({locale}): search field must not paint stale placeholder {stale:?}, got {shaped:?}"
            );
        }
    });
}
