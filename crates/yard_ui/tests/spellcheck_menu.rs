#![cfg(feature = "dev")]
//! Context-menu presentation, opening, off-thread loading, in-place updates,
//! suppression, and English/Vietnamese labels for `spellcheck` (#78 part C)
//! across `TextInput`, `TextArea`, and `TextField`.
//!
//! Assumed API and seams are documented in `support/spellcheck_menu.rs`.

#[allow(dead_code)]
#[path = "support/spellcheck_menu.rs"]
mod support;

use gpui::{EntityInputHandler as _, TestAppContext};
use serde_json::{Map, Value};
use std::thread;
use support::*;
use yard_ui::{Menu, NumberField, Spellcheck, SpellcheckBackend, TextArea, TextField, TextInput};

const SEVEN_SUGGESTIONS: [&str; 7] = [
    "zebra", "alpha", "mango", "delta", "omega", "sixth", "seventh",
];
const FIVE_SUGGESTIONS: [&str; 5] = ["zebra", "alpha", "mango", "delta", "omega"];

#[gpui::test]
fn loading_suggestions_keeps_the_selected_row_and_open_submenu(cx: &mut TestAppContext) {
    let backend = backend_for_menu();
    let mut h = MenuHarness::open(cx, backend.clone(), |window, cx| {
        TextInput::new(window, cx)
            .spellcheck(language("en-US"))
            .extend_context_menu(|menu, _, _| {
                menu.submenu("More", |menu| {
                    menu.entry("First", |_, _| {}).entry("Second", |_, _| {})
                })
            })
    });
    h.focus_editor();
    wait_for_input_ready(&mut h, "en-US");
    h.update(|input, _, cx| input.set_text("speling", cx));
    advance_for_check(&mut h.view);
    wait_until_visual(&mut h.view, "underline", |view| {
        wavy_underlines(view).len() == 1
    });
    let pause = backend.pause_worker();
    h.open_via_keyboard();
    h.key("end");
    assert_eq!(selected_menu_label(&mut h.view).as_deref(), Some("More"));
    h.key("right");
    h.key("down");
    let submenu_focus = h.focused();

    drop(pause);
    h.wait_for_menu_items("loaded suggestions", |items| {
        items
            .first()
            .is_some_and(|row| row.label == FIVE_SUGGESTIONS[0])
    });

    assert_eq!(h.focused(), submenu_focus);
    assert_eq!(selected_menu_label(&mut h.view).as_deref(), Some("More"));
    let (_, root, rows) = h
        .view
        .update(|window, cx| Menu::submenu_a11y_nodes(window, cx).unwrap());
    let active = root.active_descendant().unwrap();
    assert_eq!(
        rows.iter()
            .find(|(id, _)| *id == active)
            .and_then(|(_, node)| node.label()),
        Some("Second")
    );
}

fn backend_for_menu() -> SpellcheckBackend {
    let backend = memory(&["en-US", "vi-VN"]);
    backend.set_preferred_languages(&["en-US", "vi-VN"]);
    backend.misspell("en-US", "speling", &SEVEN_SUGGESTIONS);
    backend.misspell("en-US", "teh", &["the", "tea"]);
    backend.misspell("en-US", "zzqx", &[]);
    backend.misspell("en-US", "placeholdertypo", &["placeholder"]);
    backend.misspell("en-US", "imetypo", &["ime"]);
    backend
}

fn assert_spelling_menu_layout(
    items: &[MenuItemRow],
    expected_suggestions: &[&str],
    extra_tail: &[&str],
    context: &str,
) {
    let mut expected: Vec<&str> = Vec::new();
    expected.extend_from_slice(expected_suggestions);
    expected.push("Ignore");
    expected.push("Learn in this app");
    expected.extend_from_slice(&EXPECTED_EN_DEFAULTS);
    expected.extend_from_slice(extra_tail);

    let labels: Vec<&str> = items.iter().map(|item| item.label.as_str()).collect();
    assert_eq!(labels, expected, "{context}: menu labels and order");

    for (i, item) in items[..expected_suggestions.len()].iter().enumerate() {
        assert!(
            item.enabled,
            "{context}: suggestion {i} ({:?}) must be enabled",
            item.label
        );
        assert!(
            !item.has_shortcut,
            "{context}: suggestion {i} ({:?}) should not carry a key shortcut",
            item.label
        );
    }

    let ignore = &items[expected_suggestions.len()];
    let learn = &items[expected_suggestions.len() + 1];
    assert!(ignore.enabled, "{context}: Ignore must be enabled");
    assert!(
        learn.enabled,
        "{context}: Learn in this app must be enabled"
    );

    let defaults = &items[expected_suggestions.len() + 2..expected_suggestions.len() + 8];
    for item in defaults {
        assert!(
            item.has_shortcut,
            "{context}: default item {:?} should keep its shortcut hint",
            item.label
        );
    }
}

fn assert_loading_menu_layout(items: &[MenuItemRow], forbidden: &[&str], context: &str) -> String {
    assert_eq!(
        items.len(),
        1 + 2 + EXPECTED_EN_DEFAULTS.len(),
        "{context}: expected loading row + Ignore + Learn + 6 defaults, got {items:?}"
    );
    let loading = &items[0];
    assert!(
        !loading.enabled,
        "{context}: loading row {:?} must be disabled",
        loading.label
    );
    assert!(
        !loading.label.trim().is_empty(),
        "{context}: loading row must have a non-empty label"
    );
    assert_ne!(
        loading.label, "No suggestions",
        "{context}: loading row must be distinct from 'No suggestions'"
    );
    for word in forbidden {
        assert_ne!(
            loading.label, *word,
            "{context}: loading row must not already show suggestion {word:?}"
        );
    }
    assert_eq!(
        items[1].label, "Ignore",
        "{context}: Ignore follows loading"
    );
    assert!(
        items[1].enabled,
        "{context}: Ignore must be enabled while loading"
    );
    assert_eq!(
        items[2].label, "Learn in this app",
        "{context}: Learn follows Ignore while loading"
    );
    assert!(
        items[2].enabled,
        "{context}: Learn must be enabled while loading"
    );
    let defaults: Vec<&str> = items[3..].iter().map(|i| i.label.as_str()).collect();
    assert_eq!(
        defaults, EXPECTED_EN_DEFAULTS,
        "{context}: usual items follow spelling section while loading"
    );
    loading.label.clone()
}

fn assert_no_suggestions_layout(items: &[MenuItemRow], context: &str) {
    let mut expected = vec!["No suggestions", "Ignore", "Learn in this app"];
    expected.extend_from_slice(&EXPECTED_EN_DEFAULTS);
    let labels: Vec<&str> = items.iter().map(|item| item.label.as_str()).collect();
    assert_eq!(labels, expected, "{context}: no-suggestions menu layout");
    assert!(
        !items[0].enabled,
        "{context}: 'No suggestions' row must be disabled"
    );
    assert!(items[1].enabled, "{context}: Ignore must be enabled");
    assert!(
        items[2].enabled,
        "{context}: Learn in this app must be enabled"
    );
}

#[gpui::test]
fn pointer_and_keyboard_menus_show_up_to_five_suggestions_in_system_order_across_all_three_fields(
    cx: &mut TestAppContext,
) {
    // 1. TextInput (including extend_context_menu tail and two distinct misspelled words)
    {
        let mut app = cx.new_app();
        let backend = backend_for_menu();
        let mut h = MenuHarness::open(&mut app, backend.clone(), |window, cx| {
            TextInput::new(window, cx)
                .spellcheck(language("en-US"))
                .extend_context_menu(|menu, _, _| menu.entry("Custom Tail", |_, _| {}))
        });
        let input = h.entity.clone();
        h.focus_editor();
        wait_for_input_ready(&mut h, "en-US");

        let text = "good speling teh";
        h.update(|e, _, cx| e.set_text(text, cx));
        advance_for_check(&mut h.view);
        wait_until_visual(&mut h.view, "TextInput two underlines", |view| {
            wavy_underlines(view).len() == 2
        });

        // Pointer on "speling": 7 backend suggestions capped to first 5 in system order.
        let speling_pt = input_word_point(&mut h.view, &input, "editor-host", "speling");
        h.right_click(speling_pt);
        let items = h.wait_for_menu_items("TextInput pointer 5 suggestions", |items| {
            items
                .first()
                .is_some_and(|row| row.label == FIVE_SUGGESTIONS[0])
        });
        assert_spelling_menu_layout(
            &items,
            &FIVE_SUGGESTIONS,
            &["Custom Tail"],
            "TextInput pointer speling",
        );
        h.close_menu();

        // Pointer on "teh": shows only "teh"'s two suggestions.
        let teh_pt = input_word_point(&mut h.view, &input, "editor-host", "teh");
        h.right_click(teh_pt);
        let items = h.wait_for_menu_items("TextInput pointer teh", |items| {
            items.first().is_some_and(|row| row.label == "the")
        });
        assert_spelling_menu_layout(
            &items,
            &["the", "tea"],
            &["Custom Tail"],
            "TextInput pointer teh",
        );
        h.close_menu();

        // Keyboard (shift-f10) with caret inside "speling".
        let mid = word_middle_utf16(text, "speling");
        set_input_selection(&mut h.view, &input, mid..mid);
        h.draw();
        h.open_via_keyboard();
        let items = h.wait_for_menu_items("TextInput shift-f10 speling", |items| {
            items
                .first()
                .is_some_and(|row| row.label == FIVE_SUGGESTIONS[0])
        });
        assert_spelling_menu_layout(
            &items,
            &FIVE_SUGGESTIONS,
            &["Custom Tail"],
            "TextInput shift-f10",
        );
        h.close_menu();

        // Keyboard Menu key on Windows/Linux.
        #[cfg(not(target_os = "macos"))]
        {
            h.open_via_menu_key();
            let items = h.wait_for_menu_items("TextInput menu key speling", |items| {
                items
                    .first()
                    .is_some_and(|row| row.label == FIVE_SUGGESTIONS[0])
            });
            assert_spelling_menu_layout(
                &items,
                &FIVE_SUGGESTIONS,
                &["Custom Tail"],
                "TextInput menu key",
            );
            h.close_menu();
        }
        no_system_dictionary_call(&backend);
    }

    // 2. TextArea (misspelled words across two lines)
    {
        let mut app = cx.new_app();
        let backend = backend_for_menu();
        let mut h = MenuHarness::open(&mut app, backend.clone(), |window, cx| {
            TextArea::new(window, cx)
                .rows(3)
                .spellcheck(language("en-US"))
        });
        let area = h.entity.clone();
        h.focus_editor();
        wait_for_area_ready(&mut h, "en-US");

        let text = "first line ok\nsecond speling teh";
        h.update(|e, _, cx| e.set_text(text, cx));
        advance_for_check(&mut h.view);
        wait_until_visual(&mut h.view, "TextArea two underlines", |view| {
            wavy_underlines(view).len() == 2
        });

        let speling_pt = area_word_point(&mut h.view, &area, "speling");
        h.right_click(speling_pt);
        let items = h.wait_for_menu_items("TextArea pointer speling", |items| {
            items
                .first()
                .is_some_and(|row| row.label == FIVE_SUGGESTIONS[0])
        });
        assert_spelling_menu_layout(&items, &FIVE_SUGGESTIONS, &[], "TextArea pointer");
        h.close_menu();

        let mid = word_middle_utf16(text, "teh");
        set_area_selection(&mut h.view, &area, mid..mid);
        h.draw();
        h.open_via_keyboard();
        let items = h.wait_for_menu_items("TextArea shift-f10 teh", |items| {
            items.first().is_some_and(|row| row.label == "the")
        });
        assert_spelling_menu_layout(&items, &["the", "tea"], &[], "TextArea shift-f10");
        h.close_menu();

        #[cfg(not(target_os = "macos"))]
        {
            h.open_via_menu_key();
            let items = h.wait_for_menu_items("TextArea menu key teh", |items| {
                items.first().is_some_and(|row| row.label == "the")
            });
            assert_spelling_menu_layout(&items, &["the", "tea"], &[], "TextArea menu key");
            h.close_menu();
        }
        no_system_dictionary_call(&backend);
    }

    // 3. TextField
    {
        let mut app = cx.new_app();
        let backend = backend_for_menu();
        let mut h = MenuHarness::open(&mut app, backend.clone(), |window, cx| {
            TextField::new(window, cx)
                .label("Summary")
                .spellcheck(language("en-US"))
        });
        let inner = h.read(|field| field.input().clone());
        h.focus_editor();
        wait_for_field_ready(&mut h, "en-US");

        let text = "good speling";
        h.update(|e, _, cx| e.set_text(text, cx));
        advance_for_check(&mut h.view);
        wait_until_visual(&mut h.view, "TextField underline", |view| {
            wavy_underlines(view).len() == 1
        });

        let speling_pt = input_word_point(&mut h.view, &inner, "text-field-box", "speling");
        h.right_click(speling_pt);
        let items = h.wait_for_menu_items("TextField pointer speling", |items| {
            items
                .first()
                .is_some_and(|row| row.label == FIVE_SUGGESTIONS[0])
        });
        assert_spelling_menu_layout(&items, &FIVE_SUGGESTIONS, &[], "TextField pointer");
        h.close_menu();

        let mid = word_middle_utf16(text, "speling");
        set_input_selection(&mut h.view, &inner, mid..mid);
        h.draw();
        h.open_via_keyboard();
        let items = h.wait_for_menu_items("TextField shift-f10 speling", |items| {
            items
                .first()
                .is_some_and(|row| row.label == FIVE_SUGGESTIONS[0])
        });
        assert_spelling_menu_layout(&items, &FIVE_SUGGESTIONS, &[], "TextField shift-f10");
        h.close_menu();

        #[cfg(not(target_os = "macos"))]
        {
            h.open_via_menu_key();
            let items = h.wait_for_menu_items("TextField menu key speling", |items| {
                items
                    .first()
                    .is_some_and(|row| row.label == FIVE_SUGGESTIONS[0])
            });
            assert_spelling_menu_layout(&items, &FIVE_SUGGESTIONS, &[], "TextField menu key");
            h.close_menu();
        }
        no_system_dictionary_call(&backend);
    }
}

#[gpui::test]
fn no_suggestions_shows_disabled_placeholder_before_ignore_and_learn(cx: &mut TestAppContext) {
    // 1. TextInput
    {
        let mut app = cx.new_app();
        let backend = backend_for_menu();
        let mut h = MenuHarness::open(&mut app, backend.clone(), |window, cx| {
            TextInput::new(window, cx).spellcheck(language("en-US"))
        });
        let input = h.entity.clone();
        h.focus_editor();
        wait_for_input_ready(&mut h, "en-US");

        h.update(|e, _, cx| e.set_text("hello zzqx", cx));
        advance_for_check(&mut h.view);
        wait_until_visual(&mut h.view, "TextInput zzqx underline", |view| {
            wavy_underlines(view).len() == 1
        });

        let pt = input_word_point(&mut h.view, &input, "editor-host", "zzqx");
        h.right_click(pt);
        let items = h.wait_for_menu_items("TextInput No suggestions", |items| {
            items
                .first()
                .is_some_and(|row| row.label == "No suggestions")
        });
        assert_no_suggestions_layout(&items, "TextInput pointer");

        // Disabled 'No suggestions' is skipped by keyboard navigation and cannot be clicked.
        h.key("home");
        assert_eq!(
            selected_menu_label(&mut h.view).as_deref(),
            Some("Ignore"),
            "keyboard home must skip disabled 'No suggestions' and land on Ignore"
        );
        h.click_selector(MENU_ROW_SELECTORS[items[0].index]);
        h.assert_menu_open();
        assert_eq!(h.read(|e| e.text().to_owned()), "hello zzqx");
        h.close_menu();
        no_system_dictionary_call(&backend);
    }

    // 2. TextArea
    {
        let mut app = cx.new_app();
        let backend = backend_for_menu();
        let mut h = MenuHarness::open(&mut app, backend.clone(), |window, cx| {
            TextArea::new(window, cx)
                .rows(2)
                .spellcheck(language("en-US"))
        });
        let area = h.entity.clone();
        h.focus_editor();
        wait_for_area_ready(&mut h, "en-US");

        let text = "line one\nzzqx";
        h.update(|e, _, cx| e.set_text(text, cx));
        advance_for_check(&mut h.view);
        wait_until_visual(&mut h.view, "TextArea zzqx underline", |view| {
            wavy_underlines(view).len() == 1
        });

        let mid = word_middle_utf16(text, "zzqx");
        set_area_selection(&mut h.view, &area, mid..mid);
        h.draw();
        h.open_via_keyboard();
        let items = h.wait_for_menu_items("TextArea No suggestions", |items| {
            items
                .first()
                .is_some_and(|row| row.label == "No suggestions")
        });
        assert_no_suggestions_layout(&items, "TextArea keyboard");
        h.close_menu();
    }

    // 3. TextField
    {
        let mut app = cx.new_app();
        let backend = backend_for_menu();
        let mut h = MenuHarness::open(&mut app, backend.clone(), |window, cx| {
            TextField::new(window, cx)
                .label("Code")
                .spellcheck(language("en-US"))
        });
        let inner = h.read(|f| f.input().clone());
        h.focus_editor();
        wait_for_field_ready(&mut h, "en-US");

        h.update(|e, _, cx| e.set_text("zzqx", cx));
        advance_for_check(&mut h.view);
        wait_until_visual(&mut h.view, "TextField zzqx underline", |view| {
            wavy_underlines(view).len() == 1
        });

        let pt = input_word_point(&mut h.view, &inner, "text-field-box", "zzqx");
        h.right_click(pt);
        let items = h.wait_for_menu_items("TextField No suggestions", |items| {
            items
                .first()
                .is_some_and(|row| row.label == "No suggestions")
        });
        assert_no_suggestions_layout(&items, "TextField pointer");
        h.close_menu();
    }
}

#[gpui::test]
fn suggestions_load_off_ui_thread_with_loading_row_and_update_in_place_while_open(
    cx: &mut TestAppContext,
) {
    let ui_thread = thread::current().id();

    // 1. TextInput: loading row -> in-place update to suggestions -> immediate activation
    {
        let mut app = cx.new_app();
        let backend = backend_for_menu();
        let mut h = MenuHarness::open(&mut app, backend.clone(), |window, cx| {
            TextInput::new(window, cx).spellcheck(language("en-US"))
        });
        let input = h.entity.clone();
        let editor_focus = h.editor_focus();
        h.focus_editor();
        wait_for_input_ready(&mut h, "en-US");

        h.update(|e, _, cx| e.set_text("hello speling zzqx", cx));
        advance_for_check(&mut h.view);
        wait_until_visual(&mut h.view, "TextInput two underlines", |view| {
            wavy_underlines(view).len() == 2
        });

        // Pause the worker thread before opening the menu so Suggest cannot finish synchronously.
        let pause = backend.pause_worker();
        let pt = input_word_point(&mut h.view, &input, "editor-host", "speling");
        h.right_click(pt);
        h.assert_menu_open();
        let menu_focus_while_loading = h.focused();
        assert_ne!(
            menu_focus_while_loading,
            Some(editor_focus.clone()),
            "focus must move into the menu while loading"
        );

        let loading_items = h.menu_items();
        assert_loading_menu_layout(
            &loading_items,
            &FIVE_SUGGESTIONS,
            "TextInput paused while loading",
        );

        // Resume worker WITHOUT closing or reopening the menu; it must update in place.
        drop(pause);
        let updated = h.wait_for_menu_items("TextInput in-place suggestions", |items| {
            items
                .first()
                .is_some_and(|row| row.label == FIVE_SUGGESTIONS[0])
        });
        h.assert_menu_open();
        assert_eq!(
            h.focused(),
            menu_focus_while_loading,
            "in-place update must keep the same menu open and focused"
        );
        assert_spelling_menu_layout(
            &updated,
            &FIVE_SUGGESTIONS,
            &[],
            "TextInput updated in place",
        );

        let calls = suggest_calls(&backend);
        assert_eq!(calls.len(), 1);
        assert_ne!(
            calls[0].thread, ui_thread,
            "suggestions must load off the UI thread"
        );

        // Choosing a suggestion immediately after in-place update works cleanly.
        h.click_menu_item("alpha");
        h.assert_menu_closed();
        assert_eq!(h.read(|e| e.text().to_owned()), "hello alpha zzqx");
        assert_eq!(h.focused(), Some(editor_focus.clone()));

        // Loading row -> in-place update to "No suggestions" when there are none.
        advance_for_check(&mut h.view);
        wait_until_visual(&mut h.view, "zzqx remains underlined", |view| {
            wavy_underlines(view).len() == 1
        });
        let pause = backend.pause_worker();
        let zzqx_pt = input_word_point(&mut h.view, &input, "editor-host", "zzqx");
        h.right_click(zzqx_pt);
        let loading_items = h.menu_items();
        assert_loading_menu_layout(
            &loading_items,
            &[],
            "TextInput loading before No suggestions",
        );
        drop(pause);
        let updated = h.wait_for_menu_items("TextInput in-place No suggestions", |items| {
            items
                .first()
                .is_some_and(|row| row.label == "No suggestions")
        });
        assert_no_suggestions_layout(&updated, "TextInput in-place No suggestions");
        h.close_menu();

        // Closing the menu BEFORE suggestions finish loading must keep it closed when the worker finishes.
        let pause = backend.pause_worker();
        h.right_click(zzqx_pt);
        h.assert_menu_open();
        h.close_menu();
        drop(pause);
        settle_visual(&mut h.view);
        h.assert_menu_closed();
        assert_eq!(h.focused(), Some(editor_focus));
        no_system_dictionary_call(&backend);
    }

    // 2. TextArea: keyboard-opened menu shows loading row then updates in place
    {
        let mut app = cx.new_app();
        let backend = backend_for_menu();
        let mut h = MenuHarness::open(&mut app, backend.clone(), |window, cx| {
            TextArea::new(window, cx)
                .rows(2)
                .spellcheck(language("en-US"))
        });
        let area = h.entity.clone();
        h.focus_editor();
        wait_for_area_ready(&mut h, "en-US");

        let text = "line one\nteh";
        h.update(|e, _, cx| e.set_text(text, cx));
        advance_for_check(&mut h.view);
        wait_until_visual(&mut h.view, "TextArea teh underline", |view| {
            wavy_underlines(view).len() == 1
        });

        let mid = word_middle_utf16(text, "teh");
        set_area_selection(&mut h.view, &area, mid..mid);
        h.draw();

        let pause = backend.pause_worker();
        h.open_via_keyboard();
        let loading_items = h.menu_items();
        assert_loading_menu_layout(&loading_items, &["the", "tea"], "TextArea loading");
        drop(pause);
        let updated = h.wait_for_menu_items("TextArea in-place suggestions", |items| {
            items.first().is_some_and(|row| row.label == "the")
        });
        assert_spelling_menu_layout(&updated, &["the", "tea"], &[], "TextArea in-place");
        assert_ne!(suggest_calls(&backend)[0].thread, ui_thread);
        h.close_menu();
    }

    // 3. TextField: pointer-opened menu shows loading row then updates in place
    {
        let mut app = cx.new_app();
        let backend = backend_for_menu();
        let mut h = MenuHarness::open(&mut app, backend.clone(), |window, cx| {
            TextField::new(window, cx)
                .label("Title")
                .spellcheck(language("en-US"))
        });
        let inner = h.read(|f| f.input().clone());
        h.focus_editor();
        wait_for_field_ready(&mut h, "en-US");

        h.update(|e, _, cx| e.set_text("teh", cx));
        advance_for_check(&mut h.view);
        wait_until_visual(&mut h.view, "TextField teh underline", |view| {
            wavy_underlines(view).len() == 1
        });

        let pause = backend.pause_worker();
        let pt = input_word_point(&mut h.view, &inner, "text-field-box", "teh");
        h.right_click(pt);
        let loading_items = h.menu_items();
        assert_loading_menu_layout(&loading_items, &["the", "tea"], "TextField loading");
        drop(pause);
        let updated = h.wait_for_menu_items("TextField in-place suggestions", |items| {
            items.first().is_some_and(|row| row.label == "the")
        });
        assert_spelling_menu_layout(&updated, &["the", "tea"], &[], "TextField in-place");
        assert_ne!(suggest_calls(&backend)[0].thread, ui_thread);
        h.close_menu();
    }
}

#[gpui::test]
fn no_spelling_section_on_correct_word_never_checked_fields_or_spelling_off(
    cx: &mut TestAppContext,
) {
    // 1. Correct word in a field that also has a misspelled word (TextInput, TextArea, TextField)
    {
        let mut app = cx.new_app();
        let backend = backend_for_menu();
        let mut h = MenuHarness::open(&mut app, backend.clone(), |window, cx| {
            TextInput::new(window, cx).spellcheck(language("en-US"))
        });
        let input = h.entity.clone();
        h.focus_editor();
        wait_for_input_ready(&mut h, "en-US");

        let text = "good speling";
        h.update(|e, _, cx| e.set_text(text, cx));
        advance_for_check(&mut h.view);
        wait_until_visual(&mut h.view, "TextInput underline", |view| {
            wavy_underlines(view).len() == 1
        });

        // Caret on correct word -> keyboard menu has no spelling section.
        let good_mid = word_middle_utf16(text, "good");
        set_input_selection(&mut h.view, &input, good_mid..good_mid);
        h.draw();
        h.open_via_keyboard();
        h.assert_default_items_only("TextInput keyboard on correct word");
        h.close_menu();

        // Caret starts on misspelled word, then pointer right-clicks on correct word -> no spelling section.
        let bad_mid = word_middle_utf16(text, "speling");
        set_input_selection(&mut h.view, &input, bad_mid..bad_mid);
        h.draw();
        let good_pt = input_word_point(&mut h.view, &input, "editor-host", "good");
        h.right_click(good_pt);
        h.assert_default_items_only("TextInput right-click correct word after caret on typo");
        h.close_menu();

        // Turning spelling off live clears the spelling section even with caret on the word.
        h.update(|e, _, cx| e.set_spellcheck(Spellcheck::Off, cx));
        h.draw();
        set_input_selection(&mut h.view, &input, bad_mid..bad_mid);
        h.draw();
        h.open_via_keyboard();
        h.assert_default_items_only("TextInput after set_spellcheck(Off)");
        h.close_menu();

        assert!(
            suggest_calls(&backend).is_empty(),
            "correct words and Off fields must never request suggestions"
        );
    }

    // 2. TextArea: correct word & default Spellcheck::Off
    {
        let mut app = cx.new_app();
        let backend = backend_for_menu();
        let mut h = MenuHarness::open(&mut app, backend.clone(), |window, cx| {
            TextArea::new(window, cx)
                .rows(2)
                .spellcheck(language("en-US"))
        });
        let area = h.entity.clone();
        h.focus_editor();
        wait_for_area_ready(&mut h, "en-US");

        h.update(|e, _, cx| e.set_text("good\nspeling", cx));
        advance_for_check(&mut h.view);
        wait_until_visual(&mut h.view, "TextArea underline", |view| {
            wavy_underlines(view).len() == 1
        });
        let good_pt = area_word_point(&mut h.view, &area, "good");
        h.right_click(good_pt);
        h.assert_default_items_only("TextArea pointer on correct word");
        h.close_menu();
        assert!(suggest_calls(&backend).is_empty());
    }

    // 3. Default Spellcheck::Off on TextInput, TextArea, TextField
    {
        let mut app = cx.new_app();
        let backend = backend_for_menu();
        let mut h = MenuHarness::open(&mut app, backend.clone(), |window, cx| {
            TextField::new(window, cx).label("Plain")
        });
        let inner = h.read(|f| f.input().clone());
        h.focus_editor();
        h.update(|e, _, cx| e.set_text("speling", cx));
        advance_past_max_wait(&mut h.view);
        let pt = input_word_point(&mut h.view, &inner, "text-field-box", "speling");
        h.right_click(pt);
        h.assert_default_items_only("TextField default Off");
        h.close_menu();
        assert!(suggest_calls(&backend).is_empty());
    }

    // 4. Never-checked: masked TextInput and masked TextField
    {
        let mut app = cx.new_app();
        let backend = backend_for_menu();
        let mut h = MenuHarness::open(&mut app, backend.clone(), |window, cx| {
            TextField::new(window, cx)
                .label("Password")
                .masked(true)
                .spellcheck(language("en-US"))
        });
        let inner = h.read(|f| f.input().clone());
        h.focus_editor();
        h.update(|e, _, cx| e.set_text("speling", cx));
        advance_past_max_wait(&mut h.view);
        set_input_selection(&mut h.view, &inner, 3..3);
        h.draw();
        h.open_via_keyboard();
        h.assert_default_items_only("masked TextField");
        h.close_menu();
        assert!(suggest_calls(&backend).is_empty());
    }

    // 5. Never-checked: read-only TextInput, TextArea, TextField
    {
        let mut app = cx.new_app();
        let backend = backend_for_menu();
        let mut h = MenuHarness::open(&mut app, backend.clone(), |window, cx| {
            TextArea::new(window, cx)
                .rows(2)
                .read_only(true)
                .spellcheck(language("en-US"))
        });
        let area = h.entity.clone();
        h.focus_editor();
        h.update(|e, _, cx| e.set_text("speling", cx));
        advance_past_max_wait(&mut h.view);
        let pt = area_word_point(&mut h.view, &area, "speling");
        h.right_click(pt);
        h.assert_default_items_only("read-only TextArea");
        h.close_menu();
        assert!(suggest_calls(&backend).is_empty());
    }

    // 6. Never-checked: NumberField (even if inner TextInput had set_spellcheck called)
    {
        let mut app = cx.new_app();
        let backend = backend_for_menu();
        let mut h = MenuHarness::open(&mut app, backend.clone(), |window, cx| {
            NumberField::new(window, cx).label("Count").value(1.)
        });
        let inner = h.read(|f| f.input().clone());
        h.focus_editor();
        h.view.update(|_, cx| {
            inner.update(cx, |input, cx| {
                input.set_spellcheck(language("en-US"), cx);
                input.set_text("speling", cx);
            });
        });
        advance_past_max_wait(&mut h.view);
        set_input_selection(&mut h.view, &inner, 3..3);
        h.draw();
        h.open_via_keyboard();
        h.assert_default_items_only("NumberField");
        h.close_menu();
        assert!(suggest_calls(&backend).is_empty());
    }

    // 7. Never-checked: placeholder text and IME composition
    {
        let mut app = cx.new_app();
        let backend = backend_for_menu();
        let mut h = MenuHarness::open(&mut app, backend.clone(), |window, cx| {
            TextInput::new(window, cx)
                .placeholder("placeholdertypo")
                .spellcheck(language("en-US"))
        });
        let input = h.entity.clone();
        h.focus_editor();
        wait_for_input_ready(&mut h, "en-US");
        advance_past_max_wait(&mut h.view);

        // Empty field showing placeholder -> no spelling section.
        h.open_via_keyboard();
        h.assert_default_items_only("TextInput placeholder");
        h.close_menu();

        // Active IME composition containing a typo -> no spelling section.
        h.view.update(|window, cx| {
            input.update(cx, |input, cx| {
                input.replace_and_mark_text_in_range(None, "imetypo", Some(3..3), window, cx);
            });
        });
        advance_past_max_wait(&mut h.view);
        h.open_via_keyboard();
        h.assert_default_items_only("TextInput IME composing");
        h.close_menu();
        assert!(suggest_calls(&backend).is_empty());
    }

    // 8. Disabled field with spellcheck opens no menu at all
    {
        let mut app = cx.new_app();
        let backend = backend_for_menu();
        let mut h = MenuHarness::open(&mut app, backend.clone(), |window, cx| {
            TextField::new(window, cx)
                .label("Locked")
                .disabled(true)
                .spellcheck(language("en-US"))
        });
        h.update(|e, _, cx| e.set_text("speling", cx));
        advance_past_max_wait(&mut h.view);
        let box_bounds = h.view.debug_bounds("text-field-box").expect("field box");
        h.right_click(box_bounds.center());
        h.assert_menu_closed();
        assert!(suggest_calls(&backend).is_empty());
    }
}

#[gpui::test]
fn spelling_menu_labels_follow_english_and_vietnamese_locales(cx: &mut TestAppContext) {
    fn catalog(source: &str) -> Map<String, Value> {
        serde_json::from_str(source).expect("valid locale json")
    }

    let en = catalog(include_str!("../locales/en.json"));
    let vi = catalog(include_str!("../locales/vi.json"));
    assert_eq!(
        en.len(),
        vi.len(),
        "en.json and vi.json must have the same number of keys"
    );
    assert!(
        en.keys().all(|key| vi.contains_key(key)),
        "vi.json must contain every key in en.json"
    );

    let vi_for = |english: &str| -> String {
        let key = en
            .iter()
            .find_map(|(key, value)| (value.as_str() == Some(english)).then_some(key))
            .unwrap_or_else(|| {
                panic!("crates/yard_ui/locales/en.json is missing a key with value {english:?}")
            });
        let vietnamese = vi
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_else(|| panic!("vi.json missing translation for {key:?}"));
        assert_ne!(
            vietnamese, english,
            "yard_ui.{key} must have a distinct Vietnamese translation"
        );
        vietnamese.to_owned()
    };

    let vi_ignore = vi_for("Ignore");
    let vi_learn = vi_for("Learn in this app");
    let vi_no_suggestions = vi_for("No suggestions");
    let vi_defaults: Vec<String> = EXPECTED_EN_DEFAULTS.iter().map(|s| vi_for(s)).collect();

    // Check TextInput, TextArea, and TextField in both English and Vietnamese locales.
    // 1. TextInput: suggestions, no suggestions, and loading row in en + vi
    {
        let mut app = cx.new_app();
        let backend = backend_for_menu();
        let mut h = MenuHarness::open(&mut app, backend.clone(), |window, cx| {
            TextInput::new(window, cx).spellcheck(language("en-US"))
        });
        let input = h.entity.clone();
        h.focus_editor();
        wait_for_input_ready(&mut h, "en-US");

        let text = "teh zzqx";
        h.update(|e, _, cx| e.set_text(text, cx));
        advance_for_check(&mut h.view);
        wait_until_visual(&mut h.view, "TextInput two underlines", |view| {
            wavy_underlines(view).len() == 2
        });

        let teh_mid = word_middle_utf16(text, "teh");
        let zzqx_mid = word_middle_utf16(text, "zzqx");

        // Loading row in English
        set_input_selection(&mut h.view, &input, teh_mid..teh_mid);
        h.draw();
        let pause = backend.pause_worker();
        h.open_via_keyboard();
        let en_loading = assert_loading_menu_layout(&h.menu_items(), &["the", "tea"], "en loading");
        assert!(
            en.values().any(|v| v.as_str() == Some(en_loading.as_str())),
            "English loading label {en_loading:?} must come from en.json"
        );
        h.close_menu();
        drop(pause);
        settle_visual(&mut h.view);

        // Switch app locale to Vietnamese while keeping field dictionary en-US.
        set_app_locale(&mut h.view, "vi");

        // Loading row in Vietnamese
        let pause = backend.pause_worker();
        h.open_via_keyboard();
        let vi_loading_items = h.menu_items();
        let vi_loading = vi_loading_items[0].label.clone();
        assert!(!vi_loading_items[0].enabled);
        assert!(
            vi.values().any(|v| v.as_str() == Some(vi_loading.as_str())),
            "Vietnamese loading label {vi_loading:?} must come from vi.json"
        );
        assert_ne!(
            vi_loading, en_loading,
            "loading label must translate distinctly in Vietnamese"
        );
        assert_eq!(vi_loading_items[1].label, vi_ignore);
        assert_eq!(vi_loading_items[2].label, vi_learn);
        drop(pause);

        // In-place update in Vietnamese keeps system suggestions verbatim + Vietnamese chrome.
        let updated = h.wait_for_menu_items("vi suggestions", |items| {
            items.first().is_some_and(|row| row.label == "the")
        });
        let mut expected_vi_suggest = vec![
            "the".to_owned(),
            "tea".to_owned(),
            vi_ignore.clone(),
            vi_learn.clone(),
        ];
        expected_vi_suggest.extend(vi_defaults.clone());
        let actual: Vec<String> = updated.into_iter().map(|i| i.label).collect();
        assert_eq!(actual, expected_vi_suggest, "TextInput vi suggestions");
        h.close_menu();

        // No suggestions in Vietnamese
        set_input_selection(&mut h.view, &input, zzqx_mid..zzqx_mid);
        h.draw();
        h.open_via_keyboard();
        let items = h.wait_for_menu_items("vi No suggestions", |items| {
            items
                .first()
                .is_some_and(|row| row.label == vi_no_suggestions)
        });
        let mut expected_vi_none = vec![
            vi_no_suggestions.clone(),
            vi_ignore.clone(),
            vi_learn.clone(),
        ];
        expected_vi_none.extend(vi_defaults.clone());
        let actual: Vec<String> = items.into_iter().map(|i| i.label).collect();
        assert_eq!(actual, expected_vi_none, "TextInput vi no suggestions");
        h.close_menu();
    }

    // 2. TextArea in Vietnamese locale
    {
        let mut app = cx.new_app();
        let backend = backend_for_menu();
        let mut h = MenuHarness::open(&mut app, backend.clone(), |window, cx| {
            TextArea::new(window, cx)
                .rows(2)
                .spellcheck(language("en-US"))
        });
        let area = h.entity.clone();
        h.focus_editor();
        wait_for_area_ready(&mut h, "en-US");

        h.update(|e, _, cx| e.set_text("teh", cx));
        advance_for_check(&mut h.view);
        wait_until_visual(&mut h.view, "TextArea underline", |view| {
            wavy_underlines(view).len() == 1
        });
        set_app_locale(&mut h.view, "vi");

        let pt = area_word_point(&mut h.view, &area, "teh");
        h.right_click(pt);
        let items = h.wait_for_menu_items("TextArea vi suggestions", |items| {
            items.first().is_some_and(|row| row.label == "the")
        });
        assert_eq!(items[2].label, vi_ignore, "TextArea vi Ignore");
        assert_eq!(items[3].label, vi_learn, "TextArea vi Learn");
        h.close_menu();
    }

    // 3. TextField in Vietnamese locale
    {
        let mut app = cx.new_app();
        let backend = backend_for_menu();
        let mut h = MenuHarness::open(&mut app, backend.clone(), |window, cx| {
            TextField::new(window, cx)
                .label("Ghi chú")
                .spellcheck(language("en-US"))
        });
        let inner = h.read(|f| f.input().clone());
        h.focus_editor();
        wait_for_field_ready(&mut h, "en-US");

        h.update(|e, _, cx| e.set_text("zzqx", cx));
        advance_for_check(&mut h.view);
        wait_until_visual(&mut h.view, "TextField underline", |view| {
            wavy_underlines(view).len() == 1
        });
        set_app_locale(&mut h.view, "vi");

        let pt = input_word_point(&mut h.view, &inner, "text-field-box", "zzqx");
        h.right_click(pt);
        let items = h.wait_for_menu_items("TextField vi No suggestions", |items| {
            items
                .first()
                .is_some_and(|row| row.label == vi_no_suggestions)
        });
        assert_eq!(
            items[0].label, vi_no_suggestions,
            "TextField vi No suggestions"
        );
        assert_eq!(items[1].label, vi_ignore, "TextField vi Ignore");
        assert_eq!(items[2].label, vi_learn, "TextField vi Learn");
        h.close_menu();
    }
}
