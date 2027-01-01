#[allow(dead_code)]
#[path = "support/menu.rs"]
mod support;

use gpui::{
    InteractiveElement, IntoElement, ParentElement, Styled, TestAppContext, div, point, px,
};
use std::time::Duration;
use support::Fixture;
use yard_ui::{Dropdown, Menu, MenuButton};

fn active_label(fixture: &mut Fixture) -> Option<String> {
    let (_, root, rows) = fixture
        .visual
        .update(|window, cx| Menu::a11y_nodes(window, cx).expect("open menu"));
    let id = root.active_descendant()?;
    rows.iter()
        .find(|(row_id, _)| *row_id == id)
        .and_then(|(_, node)| node.label())
        .map(str::to_owned)
}

fn selected(fixture: &mut Fixture) -> String {
    active_label(fixture).expect("selected row")
}

fn open_menu(fixture: &mut Fixture, menu: Menu) {
    fixture.visual.update(|window, cx| {
        menu.open(window, cx, point(px(30.), px(30.)));
    });
    fixture.draw();
}

fn fruits_menu() -> Menu {
    Menu::new("fruits")
        .header("Fruits")
        .entry("Azalea", |_, _| {})
        .disabled(true)
        .separator()
        .entry("Apple", |_, _| {})
        .entry("Apricot", |_, _| {})
        .entry("Avocado", |_, _| {})
        .entry("Banana", |_, _| {})
        .entry("Berry", |_, _| {})
        .entry("Cherry", |_, _| {})
}

#[gpui::test]
fn two_letters_quickly_choose_between_rows_sharing_first(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, |_, _, _| div().into_any_element());
    open_menu(&mut fixture, fruits_menu());
    assert_eq!(selected(&mut fixture), "Apple");

    fixture.key("a");
    cx.dispatcher.advance_clock(Duration::from_millis(100));
    fixture.key("v");
    assert_eq!(selected(&mut fixture), "Avocado");

    cx.dispatcher.advance_clock(Duration::from_millis(700));
    fixture.key("A");
    cx.dispatcher.advance_clock(Duration::from_millis(100));
    fixture.key("P");
    cx.dispatcher.advance_clock(Duration::from_millis(100));
    fixture.key("R");
    assert_eq!(selected(&mut fixture), "Apricot");
}

#[gpui::test]
fn repeated_single_letter_cycles_matches(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, |_, _, _| div().into_any_element());
    open_menu(&mut fixture, fruits_menu());
    for expected in ["Apricot", "Avocado", "Apple", "Apricot"] {
        fixture.key("a");
        assert_eq!(selected(&mut fixture), expected);
    }
}

#[gpui::test]
fn letter_after_700ms_starts_prefix_again(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, |_, _, _| div().into_any_element());
    open_menu(
        &mut fixture,
        Menu::new("timeout-menu")
            .entry("Alpha", |_, _| {})
            .entry("Apricot", |_, _| {})
            .entry("Amber", |_, _| {})
            .entry("Berry", |_, _| {})
            .entry("Blue", |_, _| {}),
    );
    fixture.key("a");
    assert_eq!(selected(&mut fixture), "Apricot");
    cx.dispatcher.advance_clock(Duration::from_millis(699));
    fixture.key("m");
    assert_eq!(selected(&mut fixture), "Amber");

    cx.dispatcher.advance_clock(Duration::from_millis(700));
    fixture.key("b");
    assert_eq!(selected(&mut fixture), "Berry");
}

#[gpui::test]
fn no_match_moves_nothing_and_skips_disabled_headers_and_separators(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, |_, _, _| div().into_any_element());
    open_menu(&mut fixture, fruits_menu());
    fixture.key("b");
    assert_eq!(selected(&mut fixture), "Banana");

    fixture.key("z");
    assert_eq!(selected(&mut fixture), "Banana");

    // Disabled "Azalea" and header "Fruits" are skipped.
    cx.dispatcher.advance_clock(Duration::from_millis(700));
    fixture.key("a");
    assert_eq!(selected(&mut fixture), "Apple");
    fixture.key("z");
    assert_eq!(selected(&mut fixture), "Apple");
}

#[gpui::test]
fn submenu_has_its_own_prefix_and_opening_or_closing_drops_it(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, |_, _, _| div().into_any_element());
    open_menu(
        &mut fixture,
        Menu::new("sub-prefix")
            .entry("Alpha", |_, _| {})
            .entry("Apricot", |_, _| {})
            .entry("Amber", |_, _| {})
            .submenu("Share", |sub| {
                sub.entry("Mail", |_, _| {})
                    .entry("Mood", |_, _| {})
                    .entry("Map", |_, _| {})
                    .entry("Note", |_, _| {})
            }),
    );

    // Build prefix "am" in parent menu.
    fixture.key("a");
    assert_eq!(selected(&mut fixture), "Apricot");
    cx.dispatcher.advance_clock(Duration::from_millis(100));
    fixture.key("m");
    assert_eq!(selected(&mut fixture), "Amber");

    // Open submenu and type "ma" -> starts fresh in submenu ("Map", not blocked by parent's "am").
    fixture.key("down");
    assert_eq!(selected(&mut fixture), "Share");
    fixture.key("right");
    fixture.bounds("menu-submenu");
    let sub_selected = |fixture: &mut Fixture| -> String {
        let (_, root, rows) = fixture
            .visual
            .update(|window, cx| Menu::submenu_a11y_nodes(window, cx).expect("open submenu"));
        let id = root.active_descendant().expect("selected submenu row");
        rows.iter()
            .find(|(row_id, _)| *row_id == id)
            .unwrap()
            .1
            .label()
            .unwrap()
            .to_owned()
    };
    fixture.key("m");
    assert_eq!(sub_selected(&mut fixture), "Mood");
    cx.dispatcher.advance_clock(Duration::from_millis(100));
    fixture.key("a");
    assert_eq!(sub_selected(&mut fixture), "Map");

    // Closing the submenu drops the prefix so "a" starts fresh in parent.
    fixture.key("left");
    fixture.key("a");
    assert_eq!(selected(&mut fixture), "Alpha");
}

#[gpui::test]
fn arrows_home_end_hover_and_reopen_drop_prefix(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, |_, _, _| div().into_any_element());
    open_menu(&mut fixture, fruits_menu());

    // Arrow drops prefix.
    fixture.key("a");
    fixture.key("down");
    fixture.key("b");
    assert_eq!(selected(&mut fixture), "Banana");

    // Home drops prefix.
    fixture.key("home");
    fixture.key("c");
    assert_eq!(selected(&mut fixture), "Cherry");

    // End drops prefix.
    fixture.key("end");
    fixture.key("a");
    assert_eq!(selected(&mut fixture), "Apple");

    // Hover drops prefix.
    fixture.hover("menu-row-8");
    assert_eq!(selected(&mut fixture), "Cherry");
    fixture.key("b");
    assert_eq!(selected(&mut fixture), "Banana");

    // Reopening starts with an empty prefix.
    fixture.key("a");
    fixture.key("escape");
    open_menu(&mut fixture, fruits_menu());
    fixture.key("b");
    assert_eq!(selected(&mut fixture), "Banana");
}

#[gpui::test]
fn access_key_acts_and_does_not_join_prefix(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, |_, _, _| div().into_any_element());
    let hits = fixture
        .root
        .read_with(&fixture.visual, |host, _| host.hits.clone());

    let make = || {
        let beta = hits.clone();
        let save = hits.clone();
        let sort = hits.clone();
        let sam = hits.clone();
        Menu::new("access-prefix")
            .entry("A&lpha", |_, _| {})
            .entry("B&eta", move |_, _| beta.borrow_mut().push("beta"))
            .entry("B&oat", |_, _| {})
            .entry("&Save", move |_, _| save.borrow_mut().push("save"))
            .entry("&Sort", move |_, _| sort.borrow_mut().push("sort"))
            .entry("Sa&m", move |_, _| sam.borrow_mut().push("sam"))
            .with_access_keys()
    };

    // Unique access key 'e' acts immediately instead of joining prefix "b".
    open_menu(&mut fixture, make());
    fixture.key("b");
    assert_eq!(selected(&mut fixture), "Beta");
    cx.dispatcher.advance_clock(Duration::from_millis(100));
    fixture.key("e");
    assert!(fixture.visual.debug_bounds("menu-surface").is_none());
    assert_eq!(
        fixture
            .root
            .read_with(&fixture.visual, |host, _| host.hits.borrow().clone()),
        ["beta"]
    );

    // Shared access key 's' selects without joining prefix, so typing 'a' next searches
    // fresh prefix "a" ("Alpha"), not "sa" ("Sam").
    open_menu(&mut fixture, make());
    fixture.key("s");
    assert_eq!(selected(&mut fixture), "Save");
    cx.dispatcher.advance_clock(Duration::from_millis(100));
    fixture.key("a");
    assert_eq!(
        selected(&mut fixture),
        "Alpha",
        "shared access key 's' must not join into type-ahead prefix 'sa'"
    );
}

#[gpui::test]
fn dropdown_uses_same_type_ahead_rules(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, |_, _, _| {
        div()
            .absolute()
            .top(px(20.))
            .left(px(20.))
            .debug_selector(|| "type-ahead-dropdown".into())
            .child(
                Dropdown::new(
                    "type-ahead-dropdown",
                    "Fruits",
                    vec![
                        "Apple".into(),
                        "Apricot".into(),
                        "Avocado".into(),
                        "Banana".into(),
                        "Berry".into(),
                    ],
                    Some(0),
                )
                .on_select(|_, _, _| {}),
            )
            .into_any_element()
    });
    let open = |fixture: &mut Fixture| {
        fixture.click("type-ahead-dropdown");
        for _ in 0..3 {
            fixture
                .visual
                .update(|window, cx| window.simulate_next_frame(cx));
            fixture.draw();
        }
    };

    open(&mut fixture);
    assert_eq!(selected(&mut fixture), "Apple");

    // Repeated single letter cycles.
    for expected in ["Apricot", "Avocado", "Apple"] {
        fixture.key("a");
        assert_eq!(selected(&mut fixture), expected);
    }

    // Two letters quickly choose between rows sharing the first.
    cx.dispatcher.advance_clock(Duration::from_millis(100));
    fixture.key("v");
    assert_eq!(selected(&mut fixture), "Avocado");

    // No match moves nothing.
    fixture.key("z");
    assert_eq!(selected(&mut fixture), "Avocado");

    // Timeout resets prefix.
    cx.dispatcher.advance_clock(Duration::from_millis(700));
    fixture.key("b");
    assert_eq!(selected(&mut fixture), "Banana");
    cx.dispatcher.advance_clock(Duration::from_millis(100));
    fixture.key("e");
    assert_eq!(selected(&mut fixture), "Berry");

    // Arrow drops prefix.
    fixture.key("home");
    fixture.key("b");
    assert_eq!(selected(&mut fixture), "Banana");

    // Reopen starts empty.
    fixture.key("a");
    fixture.key("escape");
    open(&mut fixture);
    fixture.key("b");
    assert_eq!(selected(&mut fixture), "Banana");
}

#[gpui::test]
fn second_letter_keeps_matching_row_and_fresh_letter_moves_on(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, |_, _, _| div().into_any_element());
    open_menu(
        &mut fixture,
        Menu::new("share-menu")
            .entry("Alpha", |_, _| {})
            .entry("Share", |_, _| {})
            .entry("Show", |_, _| {})
            .entry("Shut", |_, _| {}),
    );
    assert_eq!(selected(&mut fixture), "Alpha");

    fixture.key("s");
    assert_eq!(selected(&mut fixture), "Share");
    cx.dispatcher.advance_clock(Duration::from_millis(100));
    fixture.key("h");
    assert_eq!(selected(&mut fixture), "Share");
    cx.dispatcher.advance_clock(Duration::from_millis(100));
    fixture.key("o");
    assert_eq!(selected(&mut fixture), "Show");
    cx.dispatcher.advance_clock(Duration::from_millis(700));
    fixture.key("s");
    assert_eq!(selected(&mut fixture), "Shut");
}

#[gpui::test]
fn longer_prefix_moves_to_next_match_below_and_wraps_round_the_end(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, |_, _, _| div().into_any_element());
    open_menu(
        &mut fixture,
        Menu::new("wrap-menu")
            .entry("Shot", |_, _| {})
            .entry("Alpha", |_, _| {})
            .entry("Share", |_, _| {})
            .entry("Show", |_, _| {}),
    );
    fixture.key("down");
    assert_eq!(selected(&mut fixture), "Alpha");

    fixture.key("s");
    assert_eq!(selected(&mut fixture), "Share");
    cx.dispatcher.advance_clock(Duration::from_millis(100));
    fixture.key("h");
    assert_eq!(selected(&mut fixture), "Share");
    cx.dispatcher.advance_clock(Duration::from_millis(100));
    fixture.key("o");
    assert_eq!(selected(&mut fixture), "Show");
    cx.dispatcher.advance_clock(Duration::from_millis(100));
    fixture.key("t");
    assert_eq!(selected(&mut fixture), "Shot");
}

#[gpui::test]
fn same_letter_twice_quickly_moves_to_next_match(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, |_, _, _| div().into_any_element());
    open_menu(
        &mut fixture,
        Menu::new("repeat-menu")
            .entry("Alpha", |_, _| {})
            .entry("Share", |_, _| {})
            .entry("Show", |_, _| {})
            .entry("Shut", |_, _| {}),
    );
    for expected in ["Share", "Show", "Shut", "Share"] {
        fixture.key("s");
        assert_eq!(selected(&mut fixture), expected);
        cx.dispatcher.advance_clock(Duration::from_millis(100));
    }
}

#[gpui::test]
fn two_quick_letters_in_pointer_opened_menu_choose_first_match_from_top(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, |_, _, _| {
        div()
            .absolute()
            .top(px(12.))
            .left(px(35.))
            .debug_selector(|| "pointer-menu-button".into())
            .child(
                MenuButton::new("pointer-menu-button", "Actions").menu(|_, _| {
                    Menu::new("pointer-share-menu")
                        .entry("Share", |_, _| {})
                        .entry("Show", |_, _| {})
                        .entry("Shut", |_, _| {})
                }),
            )
            .into_any_element()
    });
    fixture.click("pointer-menu-button");
    assert_eq!(active_label(&mut fixture), None);

    fixture.key("s");
    assert_eq!(selected(&mut fixture), "Share");
    cx.dispatcher.advance_clock(Duration::from_millis(100));
    fixture.key("h");
    assert_eq!(selected(&mut fixture), "Share");
}

#[gpui::test]
fn unselectable_rows_are_not_chosen_by_multi_letter_search(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, |_, _, _| {
        div()
            .absolute()
            .top(px(12.))
            .left(px(35.))
            .debug_selector(|| "disabled-menu-button".into())
            .child(
                MenuButton::new("disabled-menu-button", "Actions").menu(|_, _| {
                    Menu::new("disabled-share-menu")
                        .header("Shell")
                        .entry("Shadow", |_, _| {})
                        .disabled(true)
                        .separator()
                        .entry("Share", |_, _| {})
                        .entry("Show", |_, _| {})
                }),
            )
            .into_any_element()
    });
    fixture.click("disabled-menu-button");
    assert_eq!(active_label(&mut fixture), None);

    fixture.key("s");
    assert_eq!(selected(&mut fixture), "Share");
    cx.dispatcher.advance_clock(Duration::from_millis(100));
    fixture.key("h");
    assert_eq!(selected(&mut fixture), "Share");
    cx.dispatcher.advance_clock(Duration::from_millis(100));
    fixture.key("a");
    assert_eq!(selected(&mut fixture), "Share");
    cx.dispatcher.advance_clock(Duration::from_millis(100));
    fixture.key("d");
    assert_eq!(selected(&mut fixture), "Share");

    cx.dispatcher.advance_clock(Duration::from_millis(700));
    fixture.key("s");
    assert_eq!(selected(&mut fixture), "Show");
    cx.dispatcher.advance_clock(Duration::from_millis(100));
    fixture.key("h");
    assert_eq!(selected(&mut fixture), "Show");
    cx.dispatcher.advance_clock(Duration::from_millis(100));
    fixture.key("e");
    assert_eq!(selected(&mut fixture), "Show");
}
