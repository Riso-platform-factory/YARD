#![cfg(feature = "dev")]

#[allow(dead_code)]
#[path = "support/rich_text_selectable.rs"]
mod support;

use gpui::{TestAppContext, point, px};
use serde_json::{Map, Value};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};
use support::{BidiTextSystem, MenuItemRow, SelectableFixture, range_of};
use yard_ui::{RichText, SelectableRichText, Span};

const LINK_URL: &str = "https://example.com/guide?ref=menu";

fn sample_content() -> RichText {
    RichText::new()
        .text("Read the ")
        .span(Span::new("upgrade guide").bold().link(LINK_URL))
        .text(" and run ")
        .code("cargo test")
        .text(".")
}

fn labels_and_states(items: &[MenuItemRow]) -> Vec<(&str, bool)> {
    items
        .iter()
        .map(|item| (item.label.as_str(), item.enabled))
        .collect()
}

#[gpui::test]
fn context_menu_shows_copy_and_select_all_states_and_copies_plain_text(cx: &mut TestAppContext) {
    let mut fixture = SelectableFixture::open_content(cx, 480., sample_content());
    let plain = fixture.plain_text();
    let plain_word = range_of(&plain, "Read");

    // 1. Off a link, no selection: Copy disabled, Select All enabled, Copy Link absent.
    let at_plain = fixture.bounds_for_bytes(plain_word.clone())[0].center();
    fixture.right_click_at(at_plain);
    assert_eq!(
        labels_and_states(&fixture.menu_items()),
        [("Copy", false), ("Select All", true)]
    );

    // Clicking Select All selects the entire plain text and closes the menu.
    fixture.click_menu_item("Select All");
    fixture.assert_menu_closed();
    assert_eq!(fixture.selection(), 0..plain.len());

    // 2. Right-click inside the selection keeps it, enables Copy, and Copy puts plain text on clipboard.
    fixture.right_click_at(at_plain);
    assert_eq!(fixture.selection(), 0..plain.len());
    assert_eq!(
        labels_and_states(&fixture.menu_items()),
        [("Copy", true), ("Select All", true)]
    );
    fixture.click_menu_item("Copy");
    fixture.assert_menu_closed();
    assert_eq!(fixture.clipboard().as_deref(), Some(plain.as_str()));

    // 3. Empty SelectableRichText disables both Copy and Select All.
    let mut empty = SelectableFixture::open_content(cx, 320., RichText::new());
    empty.key("shift-f10");
    assert_eq!(
        labels_and_states(&empty.menu_items()),
        [("Copy", false), ("Select All", false)]
    );
    empty.key("escape");
    empty.assert_menu_closed();
}

#[gpui::test]
fn copy_link_appears_only_on_a_link_and_copies_its_url_without_opening(cx: &mut TestAppContext) {
    let opened = Rc::new(RefCell::new(Vec::<String>::new()));
    let opened_cb = opened.clone();
    let mut fixture = SelectableFixture::open(cx, 480., move |window, cx| {
        let opened = opened_cb.clone();
        SelectableRichText::new(sample_content(), window, cx)
            .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
    });

    let plain = fixture.plain_text();
    let link_range = range_of(&plain, "upgrade guide");
    let non_link_range = range_of(&plain, "cargo test");
    let link_pt = fixture.bounds_for_bytes(link_range.clone())[0].center();
    let non_link_pt = fixture.bounds_for_bytes(non_link_range)[0].center();

    // Right-click on non-link text: no Copy Link.
    fixture.right_click_at(non_link_pt);
    assert_eq!(
        labels_and_states(&fixture.menu_items()),
        [("Copy", false), ("Select All", true)]
    );
    fixture.key("escape");
    fixture.assert_menu_closed();

    // Right-click on link with no selection: Copy disabled, Copy Link enabled, Select All enabled.
    fixture.right_click_at(link_pt);
    assert_eq!(
        labels_and_states(&fixture.menu_items()),
        [("Copy", false), ("Copy Link", true), ("Select All", true)]
    );

    // Running Copy Link copies the raw URL (not the visible label) and does not open the link.
    fixture.click_menu_item("Copy Link");
    fixture.assert_menu_closed();
    assert_eq!(fixture.clipboard().as_deref(), Some(LINK_URL));
    assert!(
        opened.borrow().is_empty(),
        "Copy Link must not activate the link"
    );

    // Right-click on the link while it is inside an active selection: BOTH Copy and Copy Link enabled, selection kept.
    fixture.shortcut("a");
    assert_eq!(fixture.selection(), 0..plain.len());
    fixture.right_click_at(link_pt);
    assert_eq!(
        fixture.selection(),
        0..plain.len(),
        "right-clicking a link inside a selection must keep the selection"
    );
    assert_eq!(
        labels_and_states(&fixture.menu_items()),
        [("Copy", true), ("Copy Link", true), ("Select All", true)]
    );
    fixture.click_menu_item("Copy Link");
    fixture.assert_menu_closed();
    assert_eq!(fixture.clipboard().as_deref(), Some(LINK_URL));

    // Keyboard Shift+F10 while the link itself has keyboard focus also offers Copy Link.
    fixture.write_clipboard("cleared");
    fixture.focus_before();
    fixture.key("tab"); // SelectableRichText
    fixture.key("tab"); // link 0
    fixture.key("shift-f10");
    assert_eq!(
        labels_and_states(&fixture.menu_items()),
        [("Copy", true), ("Copy Link", true), ("Select All", true)]
    );
    fixture.click_menu_item("Copy Link");
    fixture.assert_menu_closed();
    assert_eq!(fixture.clipboard().as_deref(), Some(LINK_URL));
    assert!(opened.borrow().is_empty());
}

#[gpui::test]
fn right_click_inside_selection_keeps_it_and_outside_clears_it(cx: &mut TestAppContext) {
    let mut fixture = SelectableFixture::open_content(cx, 480., sample_content());
    let plain = fixture.plain_text();
    let sel_start = range_of(&plain, "the").start;
    let sel_end = range_of(&plain, "cargo").end;
    let outside_word = range_of(&plain, "Read");

    // Drag to select a subset of the text.
    let from = fixture.left_edge_at_byte(sel_start);
    let to = fixture.left_edge_at_byte(sel_end);
    fixture.drag(from, to);
    assert_eq!(fixture.selection(), sel_start..sel_end);

    // Right-click inside the selected range keeps the selection intact.
    let inside_pt = fixture.bounds_for_bytes(range_of(&plain, "and"))[0].center();
    fixture.right_click_at(inside_pt);
    assert_eq!(
        fixture.selection(),
        sel_start..sel_end,
        "right-click inside selection must keep it"
    );
    assert_eq!(
        labels_and_states(&fixture.menu_items()),
        [("Copy", true), ("Select All", true)]
    );
    fixture.click_menu_item("Copy");
    assert_eq!(
        fixture.clipboard().as_deref(),
        Some(&plain[sel_start..sel_end])
    );

    // On macOS, Control-click inside the selection also opens the menu and keeps the selection.
    #[cfg(target_os = "macos")]
    {
        fixture.control_click_at(inside_pt);
        assert_eq!(
            fixture.selection(),
            sel_start..sel_end,
            "Control-click inside selection on macOS must keep it"
        );
        assert_eq!(
            labels_and_states(&fixture.menu_items()),
            [("Copy", true), ("Select All", true)]
        );
        fixture.key("escape");
        fixture.assert_menu_closed();
    }

    // Right-click on unselected text inside SelectableRichText clears the selection.
    let outside_sel_pt = fixture.bounds_for_bytes(outside_word)[0].center();
    fixture.right_click_at(outside_sel_pt);
    assert!(
        fixture.selection().is_empty(),
        "right-click outside the selection must clear it"
    );
    assert_eq!(
        labels_and_states(&fixture.menu_items()),
        [("Copy", false), ("Select All", true)]
    );
    fixture.key("escape");
    fixture.assert_menu_closed();
}

#[gpui::test]
fn shift_f10_opens_context_menu_and_focus_returns_after_closing(cx: &mut TestAppContext) {
    let mut fixture = SelectableFixture::open_content(cx, 480., sample_content());
    let text_focus = fixture.text_focus();
    let plain = fixture.plain_text();

    // Select text, open via Shift+F10: focus moves into menu, selection stays kept.
    fixture.shortcut("a");
    assert_eq!(fixture.focused(), Some(text_focus.clone()));
    fixture.key("shift-f10");
    assert_ne!(
        fixture.focused(),
        Some(text_focus.clone()),
        "opening the menu must move focus into the menu"
    );
    assert_eq!(
        fixture.selection(),
        0..plain.len(),
        "opening the menu via Shift+F10 must keep the selection"
    );
    assert_eq!(
        labels_and_states(&fixture.menu_items()),
        [("Copy", true), ("Select All", true)]
    );

    // Escape closes the menu and returns focus to SelectableRichText.
    fixture.key("escape");
    fixture.assert_menu_closed();
    assert_eq!(
        fixture.focused(),
        Some(text_focus.clone()),
        "Escape must return focus to SelectableRichText"
    );

    // Running Copy from the menu closes it and returns focus to SelectableRichText.
    fixture.key("shift-f10");
    fixture.click_menu_item("Copy");
    fixture.assert_menu_closed();
    assert_eq!(fixture.clipboard().as_deref(), Some(plain.as_str()));
    assert_eq!(
        fixture.focused(),
        Some(text_focus.clone()),
        "running a menu item must return focus to SelectableRichText"
    );

    // Tab closes the menu and returns focus to SelectableRichText.
    fixture.key("shift-f10");
    let _ = fixture.menu_items();
    fixture.key("tab");
    fixture.assert_menu_closed();
    assert_eq!(
        fixture.focused(),
        Some(text_focus.clone()),
        "Tab closing the menu must return focus to SelectableRichText"
    );

    // On Windows/Linux, the Menu key also opens the context menu.
    #[cfg(not(target_os = "macos"))]
    {
        fixture.key("menu");
        assert_eq!(
            labels_and_states(&fixture.menu_items()),
            [("Copy", true), ("Select All", true)]
        );
        fixture.key("escape");
        fixture.assert_menu_closed();
        assert_eq!(fixture.focused(), Some(text_focus.clone()));
    }

    // Clicking outside closes the menu and leaves focus on the clicked outside target.
    fixture.key("shift-f10");
    let _ = fixture.menu_items();
    fixture.click("srt-outside");
    fixture.assert_menu_closed();
    assert_eq!(
        fixture.focused(),
        Some(fixture.outside.clone()),
        "clicking outside must leave focus where the click landed"
    );
}

#[gpui::test]
fn context_menu_labels_are_localized_for_en_and_vi(cx: &mut TestAppContext) {
    fn catalog(source: &str) -> Map<String, Value> {
        serde_json::from_str(source).expect("valid locale json")
    }

    let en = catalog(include_str!("../locales/en.json"));
    let vi = catalog(include_str!("../locales/vi.json"));
    assert_eq!(
        en.len(),
        vi.len(),
        "en.json and vi.json must keep the same number of keys"
    );
    assert!(
        en.keys().all(|key| vi.contains_key(key)),
        "vi.json must contain every key from en.json"
    );

    let expected_en = [
        ("copy", "Copy"),
        ("copy_link", "Copy Link"),
        ("select_all", "Select All"),
    ];
    let mut vi_labels = Vec::with_capacity(expected_en.len());
    for (key, english) in expected_en {
        assert_eq!(
            en.get(key).and_then(Value::as_str),
            Some(english),
            "en.json must define yard_ui.{key} = {english:?}"
        );
        let translated = vi
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_else(|| panic!("vi.json is missing yard_ui.{key}"));
        assert!(
            !translated.is_empty() && translated != english,
            "vi.json yard_ui.{key} must provide a distinct Vietnamese translation, got {translated:?}"
        );
        vi_labels.push(translated.to_owned());
    }

    let mut fixture = SelectableFixture::open_content(cx, 480., sample_content());
    let plain = fixture.plain_text();
    let link_pt = fixture.bounds_for_bytes(range_of(&plain, "upgrade guide"))[0].center();
    let plain_pt = fixture.bounds_for_bytes(range_of(&plain, "Read"))[0].center();

    let en_off_link = vec!["Copy".to_owned(), "Select All".to_owned()];
    let en_on_link = vec![
        "Copy".to_owned(),
        "Copy Link".to_owned(),
        "Select All".to_owned(),
    ];
    let vi_off_link = vec![vi_labels[0].clone(), vi_labels[2].clone()];
    let vi_on_link = vi_labels;

    for (locale, off_link, on_link) in [
        ("en", en_off_link, en_on_link),
        ("vi", vi_off_link, vi_on_link),
    ] {
        fixture
            .visual
            .update(|_, cx| yard_i18n::set_system_locale_for_tests(cx, Some(locale)));
        fixture.draw();
        fixture
            .visual
            .read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), locale));

        fixture.right_click_at(plain_pt);
        let actual: Vec<String> = fixture.menu_items().into_iter().map(|i| i.label).collect();
        assert_eq!(actual, off_link, "off-link menu labels in locale {locale}");
        fixture.key("escape");
        fixture.assert_menu_closed();

        fixture.right_click_at(link_pt);
        let actual: Vec<String> = fixture.menu_items().into_iter().map(|i| i.label).collect();
        assert_eq!(actual, on_link, "on-link menu labels in locale {locale}");
        fixture.key("escape");
        fixture.assert_menu_closed();
    }
}

#[gpui::test]
fn context_menu_can_be_disabled_or_extended_like_text_area(cx: &mut TestAppContext) {
    // 1. Opt-out: .context_menu(false) prevents right-click, Shift+F10, and a11y menu open.
    {
        let mut fixture = SelectableFixture::open(cx, 480., |window, cx| {
            SelectableRichText::new(sample_content(), window, cx).context_menu(false)
        });
        let plain = fixture.plain_text();
        let plain_pt = fixture.bounds_for_bytes(range_of(&plain, "Read"))[0].center();
        let link_pt = fixture.bounds_for_bytes(range_of(&plain, "upgrade guide"))[0].center();

        fixture.right_click_at(plain_pt);
        fixture.assert_menu_closed();
        fixture.right_click_at(link_pt);
        fixture.assert_menu_closed();
        fixture.key("shift-f10");
        fixture.assert_menu_closed();

        let focus = fixture.text_focus();
        fixture
            .visual
            .update(|window, cx| yard_ui::show_context_menu_for_element(&focus, window, cx));
        fixture.draw();
        fixture.assert_menu_closed();
    }

    // 2. Extension: .extend_context_menu(|menu, window, cx| ...) appends items after defaults.
    {
        let hits = Rc::new(Cell::new(0u32));
        let hits_cb = hits.clone();
        let mut fixture = SelectableFixture::open(cx, 480., move |window, cx| {
            let hits = hits_cb.clone();
            SelectableRichText::new(sample_content(), window, cx).extend_context_menu(
                move |menu, _, _| {
                    let hits = hits.clone();
                    menu.separator().entry("Inspect span", move |_, _| {
                        hits.set(hits.get() + 1);
                    })
                },
            )
        });
        let focus = fixture.text_focus();
        let plain = fixture.plain_text();
        let link_bounds = fixture.bounds_for_bytes(range_of(&plain, "upgrade guide"))[0];

        // Off-link via keyboard.
        fixture.key("shift-f10");
        let labels: Vec<String> = fixture.menu_items().into_iter().map(|i| i.label).collect();
        assert_eq!(labels, ["Copy", "Select All", "Inspect span"]);
        fixture.click_menu_item("Inspect span");
        fixture.assert_menu_closed();
        assert_eq!(hits.get(), 1);
        assert_eq!(fixture.focused(), Some(focus.clone()));

        // On-link via right-click also preserves the extension item after Copy Link and Select All.
        fixture.right_click_at(link_bounds.center());
        let labels: Vec<String> = fixture.menu_items().into_iter().map(|i| i.label).collect();
        assert_eq!(labels, ["Copy", "Copy Link", "Select All", "Inspect span"]);
        fixture.click_menu_item("Inspect span");
        fixture.assert_menu_closed();
        assert_eq!(hits.get(), 2);
    }
}

#[gpui::test]
fn bidi_row_context_menu_does_not_offer_copy_link_by_pointer(cx: &mut TestAppContext) {
    let mut app = TestAppContext::build_with_text_system(
        cx.dispatcher.clone(),
        None,
        Arc::new(BidiTextSystem),
    );
    let mut fixture = SelectableFixture::open_content(
        &mut app,
        360.,
        RichText::new()
            .link("hebrew-guide", "https://example.com/hebrew")
            .text(" שלום\nمرحبًا ")
            .link("arabic-docs", "https://example.com/arabic")
            .text("\nPlain ")
            .link("ltr-link", "https://example.com/ltr"),
    );

    let plain = fixture.plain_text();
    let rows = fixture.read(SelectableRichText::visual_rows);
    assert_eq!(rows.len(), 3, "expected 3 visual rows: {rows:?}");

    let container = fixture.bounds("srt-container");
    let row_height = container.size.height / 3.;

    for (row_index, label) in [(0usize, "hebrew-guide"), (1usize, "arabic-docs")] {
        let y = container.top() + row_height * (row_index as f32 + 0.5);
        let mut probes = vec![
            point(container.left() + px(8.), y),
            point(container.left() + container.size.width * 0.25, y),
            point(container.left() + container.size.width * 0.5, y),
        ];
        for fragment in fixture.bounds_for_bytes(range_of(&plain, label)) {
            probes.push(fragment.center());
        }
        for at in probes {
            fixture.write_clipboard("keep");
            fixture.right_click_at(at);
            let items = fixture.menu_items();
            assert!(
                !items.iter().any(|item| item.label == "Copy Link"),
                "context menu on bidi row {row_index} at {at:?} must not offer Copy Link: {items:?}"
            );
            fixture.key("escape");
            fixture.assert_menu_closed();
            assert_eq!(fixture.clipboard().as_deref(), Some("keep"));
        }
    }

    // Control: right-clicking the LTR link still offers Copy Link and copies its URL.
    let ltr_pt = fixture.bounds_for_bytes(range_of(&plain, "ltr-link"))[0].center();
    fixture.right_click_at(ltr_pt);
    assert_eq!(
        labels_and_states(&fixture.menu_items()),
        [("Copy", false), ("Copy Link", true), ("Select All", true)]
    );
    fixture.click_menu_item("Copy Link");
    fixture.assert_menu_closed();
    assert_eq!(
        fixture.clipboard().as_deref(),
        Some("https://example.com/ltr")
    );
}
