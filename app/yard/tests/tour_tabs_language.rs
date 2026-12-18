#![cfg(feature = "dev")]
mod tour_tabs_support;
mod window_bars_support;
use gpui::{Role, TestAppContext};
use tour_tabs_support::*;
use yard_test::capture_trace;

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
