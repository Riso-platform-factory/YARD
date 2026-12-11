#![cfg(feature = "dev")]
//! Error-path tests for `"Learn in this app"` from the spelling context menu
//! (#78 part C) across `TextInput`, `TextArea`, and `TextField`.
//!
//! # Assumed small seam in `yard_ui` (dev-gated, re-exported from `dev::spellcheck`)
//! - `pub fn set_spellcheck_error_handler(cx: &mut App, handler: impl Fn(SpellcheckError, &mut Window, &mut App) + 'static)`
//!   Invoked when a menu spelling action fails with a storage error
//!   (`SpellcheckError::Storage`, e.g. `"Learn in this app"` cannot write the
//!   app's word list). Not invoked on success or stale targets (`SpellcheckError::Stale`).

#[allow(dead_code)]
#[path = "support/spellcheck_menu.rs"]
mod support;

use gpui::{TestAppContext, WindowId};
use std::{cell::RefCell, fs, rc::Rc};
use support::*;
use tempfile::TempDir;
use yard_ui::{
    SpellcheckBackend, SpellcheckError, TextArea, TextField, TextInput,
    set_spellcheck_error_handler,
};

fn backend_for_error() -> SpellcheckBackend {
    let backend = memory(&["en-US"]);
    backend.misspell("en-US", "flurb", &["blur"]);
    backend.misspell("en-US", "speling", &["spelling"]);
    backend
}

#[gpui::test]
fn failed_learn_from_menu_invokes_error_path_and_changes_nothing_across_all_three_fields(
    cx: &mut TestAppContext,
) {
    // 1. TextInput (non-empty selection kept)
    {
        let mut app = cx.new_app();
        let backend = backend_for_error();
        let parent = TempDir::new().unwrap();
        let blocker = parent.path().join("blocked-data-dir");
        fs::write(&blocker, b"untouched").unwrap();

        let mut h = MenuHarness::open_with_data_dir(
            &mut app,
            backend.clone(),
            blocker.clone(),
            |window, cx| TextInput::new(window, cx).spellcheck(language("en-US")),
        );
        let errors: Rc<RefCell<Vec<(SpellcheckError, WindowId)>>> = Rc::default();
        let recorded = errors.clone();
        h.view.update(|_, cx| {
            set_spellcheck_error_handler(cx, move |error, window, _| {
                recorded
                    .borrow_mut()
                    .push((error, window.window_handle().window_id()));
            });
        });

        let expected_window = h
            .view
            .update(|window, _| window.window_handle().window_id());
        let input = h.entity.clone();
        let focus = h.editor_focus();
        h.focus_editor();
        wait_for_input_ready(&mut h, "en-US");

        h.update(|e, _, cx| e.set_text("flurb", cx));
        advance_for_check(&mut h.view);
        wait_until_visual(&mut h.view, "TextInput flurb underline", |view| {
            wavy_underlines(view).len() == 1
        });

        set_input_selection(&mut h.view, &input, 0..5);
        h.draw();
        let pt = input_word_point(&mut h.view, &input, "editor-host", "flurb");
        h.right_click(pt);
        h.wait_for_menu_items("TextInput Learn item", |items| {
            items.iter().any(|i| i.label == "Learn in this app")
        });
        h.click_menu_item("Learn in this app");
        h.assert_menu_closed();

        wait_until_visual(&mut h.view, "TextInput learn storage error", |_| {
            !errors.borrow().is_empty()
        });
        let seen = errors.borrow().clone();
        assert_eq!(seen, vec![(SpellcheckError::Storage, expected_window)]);
        assert!(
            !format!("{}", seen[0].0).contains("flurb")
                && !format!("{:?}", seen[0].0).contains("flurb"),
            "error value must never contain the word"
        );

        settle_visual(&mut h.view);
        assert_eq!(h.read(|e| e.text().to_owned()), "flurb");
        assert_eq!(
            wavy_underlines(&mut h.view).len(),
            1,
            "failed Learn must leave the word underlined"
        );
        assert_eq!(
            h.focused(),
            Some(focus),
            "focus must stay on TextInput after failed Learn"
        );
        assert_eq!(
            input_selection(&mut h.view, &input),
            0..5,
            "selection must be kept after failed Learn"
        );
        assert_eq!(fs::read(&blocker).unwrap(), b"untouched");
        assert_eq!(
            snapshot_files(parent.path()).len(),
            1,
            "failed Learn must leave no half-written or temp files behind"
        );

        // Re-opening menu still offers spelling section because nothing changed.
        h.right_click(pt);
        h.wait_for_menu_items("TextInput still shows spelling section", |items| {
            items.first().is_some_and(|i| i.label == "blur")
        });
        h.close_menu();
        no_system_dictionary_call(&backend);
    }

    // 2. TextArea (keyboard menu activation + caret kept)
    {
        let mut app = cx.new_app();
        let backend = backend_for_error();
        let parent = TempDir::new().unwrap();
        let blocker = parent.path().join("blocked-data-dir");
        fs::write(&blocker, b"untouched").unwrap();

        let mut h = MenuHarness::open_with_data_dir(
            &mut app,
            backend.clone(),
            blocker.clone(),
            |window, cx| {
                TextArea::new(window, cx)
                    .rows(2)
                    .spellcheck(language("en-US"))
            },
        );
        let errors: Rc<RefCell<Vec<SpellcheckError>>> = Rc::default();
        let recorded = errors.clone();
        h.view.update(|_, cx| {
            set_spellcheck_error_handler(cx, move |error, _, _| {
                recorded.borrow_mut().push(error);
            });
        });

        let area = h.entity.clone();
        let focus = h.editor_focus();
        h.focus_editor();
        wait_for_area_ready(&mut h, "en-US");

        h.update(|e, _, cx| e.set_text("ok\nflurb", cx));
        advance_for_check(&mut h.view);
        wait_until_visual(&mut h.view, "TextArea flurb underline", |view| {
            wavy_underlines(view).len() == 1
        });

        let mid = word_middle_utf16("ok\nflurb", "flurb");
        set_area_selection(&mut h.view, &area, mid..mid);
        h.draw();
        h.open_via_keyboard();
        h.wait_for_menu_items("TextArea Learn item", |items| {
            items.iter().any(|i| i.label == "Learn in this app")
        });
        h.run_menu_item_by_keyboard("Learn in this app");
        h.assert_menu_closed();

        wait_until_visual(&mut h.view, "TextArea learn storage error", |_| {
            !errors.borrow().is_empty()
        });
        assert_eq!(*errors.borrow(), vec![SpellcheckError::Storage]);
        settle_visual(&mut h.view);
        assert_eq!(h.read(|e| e.text().to_owned()), "ok\nflurb");
        assert_eq!(wavy_underlines(&mut h.view).len(), 1);
        assert_eq!(h.focused(), Some(focus));
        assert_eq!(area_selection_utf16(&mut h.view, &area), mid..mid);
        assert_eq!(fs::read(&blocker).unwrap(), b"untouched");
        no_system_dictionary_call(&backend);
    }

    // 3. TextField (pointer click + caret kept)
    {
        let mut app = cx.new_app();
        let backend = backend_for_error();
        let parent = TempDir::new().unwrap();
        let blocker = parent.path().join("blocked-data-dir");
        fs::write(&blocker, b"untouched").unwrap();

        let mut h = MenuHarness::open_with_data_dir(
            &mut app,
            backend.clone(),
            blocker.clone(),
            |window, cx| {
                TextField::new(window, cx)
                    .label("Field")
                    .spellcheck(language("en-US"))
            },
        );
        let errors: Rc<RefCell<Vec<SpellcheckError>>> = Rc::default();
        let recorded = errors.clone();
        h.view.update(|_, cx| {
            set_spellcheck_error_handler(cx, move |error, _, _| {
                recorded.borrow_mut().push(error);
            });
        });

        let inner = h.read(|f| f.input().clone());
        let focus = h.editor_focus();
        h.focus_editor();
        wait_for_field_ready(&mut h, "en-US");

        h.update(|e, _, cx| e.set_text("flurb", cx));
        advance_for_check(&mut h.view);
        wait_until_visual(&mut h.view, "TextField flurb underline", |view| {
            wavy_underlines(view).len() == 1
        });

        let pt = input_word_point(&mut h.view, &inner, "text-field-box", "flurb");
        h.right_click(pt);
        let sel_before = input_selection(&mut h.view, &inner);
        h.wait_for_menu_items("TextField Learn item", |items| {
            items.iter().any(|i| i.label == "Learn in this app")
        });
        h.click_menu_item("Learn in this app");
        h.assert_menu_closed();

        wait_until_visual(&mut h.view, "TextField learn storage error", |_| {
            !errors.borrow().is_empty()
        });
        assert_eq!(*errors.borrow(), vec![SpellcheckError::Storage]);
        settle_visual(&mut h.view);
        assert_eq!(h.read(|e| e.text().to_owned()), "flurb");
        assert_eq!(wavy_underlines(&mut h.view).len(), 1);
        assert_eq!(h.focused(), Some(focus));
        assert_eq!(input_selection(&mut h.view, &inner), sel_before);
        assert_eq!(fs::read(&blocker).unwrap(), b"untouched");
        no_system_dictionary_call(&backend);
    }
}

#[gpui::test]
fn successful_and_stale_learn_from_menu_do_not_invoke_error_handler(cx: &mut TestAppContext) {
    let backend = backend_for_error();
    let mut h = MenuHarness::open(cx, backend.clone(), |window, cx| {
        TextInput::new(window, cx).spellcheck(language("en-US"))
    });
    let errors: Rc<RefCell<Vec<SpellcheckError>>> = Rc::default();
    let recorded = errors.clone();
    h.view.update(|_, cx| {
        set_spellcheck_error_handler(cx, move |error, _, _| {
            recorded.borrow_mut().push(error);
        });
    });

    let input = h.entity.clone();
    h.focus_editor();
    wait_for_input_ready(&mut h, "en-US");

    // Stale Learn (text changed while menu is open) is a silent no-op: no error reported.
    h.update(|e, _, cx| e.set_text("speling flurb", cx));
    advance_for_check(&mut h.view);
    wait_until_visual(&mut h.view, "two underlines", |view| {
        wavy_underlines(view).len() == 2
    });
    let speling_pt = input_word_point(&mut h.view, &input, "editor-host", "speling");
    h.right_click(speling_pt);
    h.wait_for_menu_items("Learn before stale edit", |items| {
        items.iter().any(|i| i.label == "Learn in this app")
    });
    h.update(|e, _, cx| e.set_text("speling flurb!", cx));
    h.draw();
    h.click_menu_item("Learn in this app");
    settle_visual(&mut h.view);
    assert!(
        errors.borrow().is_empty(),
        "stale Learn must not trigger the storage error path: {:?}",
        errors.borrow()
    );

    // Successful Learn writes the list and does not trigger the error handler.
    advance_for_check(&mut h.view);
    wait_until_visual(&mut h.view, "two underlines after edit", |view| {
        wavy_underlines(view).len() == 2
    });
    let flurb_pt = input_word_point(&mut h.view, &input, "editor-host", "flurb");
    h.right_click(flurb_pt);
    h.wait_for_menu_items("Learn for flurb", |items| {
        items.iter().any(|i| i.label == "Learn in this app")
    });
    h.click_menu_item("Learn in this app");
    wait_until_visual(&mut h.view, "flurb underline removed", |view| {
        wavy_underlines(view).len() == 1
    });
    settle_visual(&mut h.view);
    assert!(
        errors.borrow().is_empty(),
        "successful Learn must not trigger the error handler: {:?}",
        errors.borrow()
    );
    no_system_dictionary_call(&backend);
}
