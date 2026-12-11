#![cfg(feature = "dev")]
//! Menu actions for `spellcheck` (#78 part C) across `TextInput`, `TextArea`,
//! and `TextField`:
//! - choosing a suggestion replaces only that word as one undo step;
//! - stale targets (text, range, or language changed since menu open) do nothing;
//! - Ignore accepts the word in that field and language only;
//! - Learn writes the app's per-language list and survives restart;
//! - focus and selection are kept after each action.
//!
//! Assumed API and seams are documented in `support/spellcheck_menu.rs`.

#[allow(dead_code)]
#[path = "support/spellcheck_menu.rs"]
mod support;

use gpui::{
    AppContext as _, Context, Entity, FocusHandle, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, Styled as _, TestAppContext, VisualTestContext,
    Window, div, px, size,
};
use support::*;
use tempfile::TempDir;
use yard_ui::{SpellcheckBackend, TextArea, TextField, TextInput, render_menu_overlay, v_flex};

/// "vườnn" composed (v, ư, ờ, n, n).
const VUONN_NFC: &str = "v\u{1B0}\u{1EDD}nn";
/// "vườn" composed.
const VUON_NFC: &str = "v\u{1B0}\u{1EDD}n";

fn backend_for_actions() -> SpellcheckBackend {
    let backend = memory(&["en-US", "vi-VN"]);
    backend.set_preferred_languages(&["en-US", "vi-VN"]);
    backend.misspell("en-US", "speling", &["spelling", "spilling"]);
    backend.misspell("vi-VN", "speling", &["sua"]);
    backend.misspell("en-US", "teh", &["the", "tea"]);
    backend.misspell("vi-VN", "teh", &["te"]);
    backend.misspell("en-US", "flurb", &["blur"]);
    backend.misspell("en-US", "flurbb", &["blur"]);
    backend.misspell("vi-VN", "flurb", &["flu"]);
    backend.misspell("vi-VN", VUONN_NFC, &[VUON_NFC]);
    backend
}

#[gpui::test]
fn choosing_suggestion_replaces_only_that_word_as_one_undo_step_across_all_three_fields(
    cx: &mut TestAppContext,
) {
    // 1. TextInput: pointer click + single undo/redo + emoji UTF-8 offset + wider selection keeps surrounding text
    {
        let mut app = cx.new_app();
        let backend = backend_for_actions();
        let mut h = MenuHarness::open(&mut app, backend.clone(), |window, cx| {
            TextInput::new(window, cx).spellcheck(language("en-US"))
        });
        let input = h.entity.clone();
        let focus = h.editor_focus();
        h.focus_editor();
        wait_for_input_ready(&mut h, "en-US");

        // Start with text and add a separate typed edit so we can prove Undo only undoes the suggestion.
        h.update(|e, _, cx| e.set_text("🎉 speling", cx));
        h.draw();
        let end_utf16 = "🎉 speling".encode_utf16().count();
        set_input_selection(&mut h.view, &input, end_utf16..end_utf16);
        h.draw();
        h.type_text("!");
        assert_eq!(h.read(|e| e.text().to_owned()), "🎉 speling!");

        advance_for_check(&mut h.view);
        wait_until_visual(&mut h.view, "TextInput speling underline", |view| {
            wavy_underlines(view).len() == 1
        });

        let pt = input_word_point(&mut h.view, &input, "editor-host", "speling");
        h.right_click(pt);
        let before_sel = input_selection(&mut h.view, &input);
        h.wait_for_menu_items("TextInput suggestions", |items| {
            items.first().is_some_and(|row| row.label == "spelling")
        });
        h.click_menu_item("spelling");
        h.assert_menu_closed();

        assert_eq!(
            h.read(|e| e.text().to_owned()),
            "🎉 spelling!",
            "only the misspelled word must be replaced, preserving emoji prefix and punctuation"
        );
        assert_eq!(
            h.focused(),
            Some(focus.clone()),
            "focus must return to TextInput after choosing a suggestion"
        );
        let expected_caret = "🎉 spelling".encode_utf16().count();
        assert_eq!(
            input_selection(&mut h.view, &input),
            expected_caret..expected_caret,
            "caret must land cleanly after the replaced word"
        );

        // One undo step restores "🎉 speling!" and its selection without undoing the earlier "!" edit.
        h.shortcut("z");
        assert_eq!(
            h.read(|e| e.text().to_owned()),
            "🎉 speling!",
            "one Undo must revert only the suggestion replacement"
        );
        assert_eq!(
            input_selection(&mut h.view, &input),
            before_sel,
            "Undo must restore the pre-replacement selection"
        );
        // One redo step reapplies "🎉 spelling!".
        h.shortcut("shift-z");
        assert_eq!(h.read(|e| e.text().to_owned()), "🎉 spelling!");
        // A second undo reverts to "🎉 speling!", and a third reverts the typed "!".
        h.shortcut("z");
        h.shortcut("z");
        assert_eq!(h.read(|e| e.text().to_owned()), "🎉 speling");

        // Even when a wider selection covers "ok speling", choosing a suggestion replaces ONLY "speling".
        h.update(|e, _, cx| e.set_text("ok speling tail", cx));
        advance_for_check(&mut h.view);
        wait_until_visual(
            &mut h.view,
            "TextInput underline on ok speling tail",
            |view| wavy_underlines(view).len() == 1,
        );
        set_input_selection(&mut h.view, &input, 0..10);
        h.draw();
        let pt = input_word_point(&mut h.view, &input, "editor-host", "speling");
        h.right_click(pt);
        assert_eq!(
            input_selection(&mut h.view, &input),
            0..10,
            "right-click inside wider selection must keep selection while menu opens"
        );
        h.wait_for_menu_items("TextInput wider selection suggestions", |items| {
            items.first().is_some_and(|row| row.label == "spelling")
        });
        h.click_menu_item("spelling");
        assert_eq!(
            h.read(|e| e.text().to_owned()),
            "ok spelling tail",
            "choosing a suggestion must replace only the misspelled word, never the whole selection"
        );
        assert_eq!(h.focused(), Some(focus));
        no_system_dictionary_call(&backend);
    }

    // 2. TextArea: multi-line keyboard activation + Vietnamese UTF-8 replacement + single undo/redo
    {
        let mut app = cx.new_app();
        let backend = backend_for_actions();
        let mut h = MenuHarness::open(&mut app, backend.clone(), |window, cx| {
            TextArea::new(window, cx)
                .rows(3)
                .spellcheck(language("vi-VN"))
        });
        let area = h.entity.clone();
        let focus = h.editor_focus();
        h.focus_editor();
        wait_for_area_ready(&mut h, "vi-VN");

        let text = format!("dòng một\nchào {VUONN_NFC} nhé");
        h.update(|e, _, cx| e.set_text(text.clone(), cx));
        advance_for_check(&mut h.view);
        wait_until_visual(&mut h.view, "TextArea Vietnamese underline", |view| {
            wavy_underlines(view).len() == 1
        });

        let mid = word_middle_utf16(&text, VUONN_NFC);
        set_area_selection(&mut h.view, &area, mid..mid);
        h.draw();
        h.open_via_keyboard();
        h.wait_for_menu_items("TextArea Vietnamese suggestion", |items| {
            items.first().is_some_and(|row| row.label == VUON_NFC)
        });
        h.run_menu_item_by_keyboard(VUON_NFC);
        h.assert_menu_closed();

        let expected = format!("dòng một\nchào {VUON_NFC} nhé");
        assert_eq!(h.read(|e| e.text().to_owned()), expected);
        assert_eq!(h.focused(), Some(focus.clone()));

        h.shortcut("z");
        assert_eq!(
            h.read(|e| e.text().to_owned()),
            text,
            "TextArea one Undo must revert the Vietnamese suggestion"
        );
        assert_eq!(area_selection_utf16(&mut h.view, &area), mid..mid);
        h.shortcut("shift-z");
        assert_eq!(h.read(|e| e.text().to_owned()), expected);
        assert_eq!(h.focused(), Some(focus));
        no_system_dictionary_call(&backend);
    }

    // 3. TextField: keyboard activation + single undo/redo + focus
    {
        let mut app = cx.new_app();
        let backend = backend_for_actions();
        let mut h = MenuHarness::open(&mut app, backend.clone(), |window, cx| {
            TextField::new(window, cx)
                .label("Note")
                .spellcheck(language("en-US"))
        });
        let inner = h.read(|f| f.input().clone());
        let focus = h.editor_focus();
        h.focus_editor();
        wait_for_field_ready(&mut h, "en-US");

        let text = "keep teh end";
        h.update(|e, _, cx| e.set_text(text, cx));
        advance_for_check(&mut h.view);
        wait_until_visual(&mut h.view, "TextField teh underline", |view| {
            wavy_underlines(view).len() == 1
        });

        let mid = word_middle_utf16(text, "teh");
        set_input_selection(&mut h.view, &inner, mid..mid);
        h.draw();
        h.open_via_keyboard();
        h.wait_for_menu_items("TextField teh suggestions", |items| {
            items.first().is_some_and(|row| row.label == "the")
        });
        h.run_menu_item_by_keyboard("tea");
        h.assert_menu_closed();

        assert_eq!(h.read(|e| e.text().to_owned()), "keep tea end");
        assert_eq!(h.focused(), Some(focus.clone()));

        h.shortcut("z");
        assert_eq!(h.read(|e| e.text().to_owned()), text);
        h.shortcut("shift-z");
        assert_eq!(h.read(|e| e.text().to_owned()), "keep tea end");
        assert_eq!(h.focused(), Some(focus));
        no_system_dictionary_call(&backend);
    }
}

#[gpui::test]
fn stale_target_does_nothing_when_text_range_or_language_changes_while_menu_open(
    cx: &mut TestAppContext,
) {
    // 1. Text changed (including edit-and-revert to identical text) while menu is open
    {
        let mut app = cx.new_app();
        let backend = backend_for_actions();
        let mut h = MenuHarness::open(&mut app, backend.clone(), |window, cx| {
            TextInput::new(window, cx).spellcheck(language("en-US"))
        });
        let input = h.entity.clone();
        let focus = h.editor_focus();
        h.focus_editor();
        wait_for_input_ready(&mut h, "en-US");

        h.update(|e, _, cx| e.set_text("ok speling end", cx));
        advance_for_check(&mut h.view);
        wait_until_visual(&mut h.view, "initial underline", |view| {
            wavy_underlines(view).len() == 1
        });

        // Open menu on "speling", wait for suggestions, then mutate text while menu stays open.
        let pt = input_word_point(&mut h.view, &input, "editor-host", "speling");
        h.right_click(pt);
        h.wait_for_menu_items("suggestions before text change", |items| {
            items.first().is_some_and(|row| row.label == "spelling")
        });
        h.update(|e, _, cx| e.set_text("ok speling changed", cx));
        h.draw();
        let sel_before = input_selection(&mut h.view, &input);
        h.click_menu_item("spelling");
        h.assert_menu_closed();
        assert_eq!(
            h.read(|e| e.text().to_owned()),
            "ok speling changed",
            "stale suggestion after text edit must do nothing"
        );
        assert_eq!(input_selection(&mut h.view, &input), sel_before);
        assert_eq!(h.focused(), Some(focus.clone()));

        // Range moved: prepend "prefix " while menu is open so old range 0..7 now covers "prefix ".
        h.update(|e, _, cx| e.set_text("speling", cx));
        advance_for_check(&mut h.view);
        wait_until_visual(&mut h.view, "underline at 0..7", |view| {
            wavy_underlines(view).len() == 1
        });
        let pt = input_word_point(&mut h.view, &input, "editor-host", "speling");
        h.right_click(pt);
        h.wait_for_menu_items("suggestions before range shift", |items| {
            items.first().is_some_and(|row| row.label == "spelling")
        });
        h.update(|e, _, cx| e.set_text("prefix speling", cx));
        h.draw();
        h.click_menu_item("spelling");
        h.assert_menu_closed();
        assert_eq!(
            h.read(|e| e.text().to_owned()),
            "prefix speling",
            "stale suggestion after range shift must not overwrite the new text at 0..7"
        );

        // Edit-and-revert to identical text still bumps revision -> stale Ignore and Learn do nothing.
        advance_for_check(&mut h.view);
        wait_until_visual(&mut h.view, "underline after shift", |view| {
            wavy_underlines(view).len() == 1
        });
        for action in ["Ignore", "Learn in this app"] {
            let pt = input_word_point(&mut h.view, &input, "editor-host", "speling");
            h.right_click(pt);
            h.wait_for_menu_items("suggestions before revert", |items| {
                items.first().is_some_and(|row| row.label == "spelling")
            });
            h.update(|e, _, cx| {
                e.set_text("temporary", cx);
                e.set_text("prefix speling", cx);
            });
            advance_for_check(&mut h.view);
            wait_until_visual(&mut h.view, "re-underlined after revert", |view| {
                wavy_underlines(view).len() == 1
            });
            h.click_menu_item(action);
            h.assert_menu_closed();
            settle_visual(&mut h.view);
            assert_eq!(
                wavy_underlines(&mut h.view).len(),
                1,
                "stale {action:?} after revision bump must leave the misspelling underlined"
            );
            assert!(
                snapshot_files(&h.data_dir).is_empty(),
                "stale {action:?} must write nothing to disk"
            );
        }
        assert_eq!(h.focused(), Some(focus));
    }

    // 2. Language changed while menu is open (TextArea and TextField)
    {
        let mut app = cx.new_app();
        let backend = backend_for_actions();
        let mut h = MenuHarness::open(&mut app, backend.clone(), |window, cx| {
            TextArea::new(window, cx)
                .rows(2)
                .spellcheck(language("en-US"))
        });
        let area = h.entity.clone();
        let focus = h.editor_focus();
        h.focus_editor();
        wait_for_area_ready(&mut h, "en-US");

        h.update(|e, _, cx| e.set_text("speling", cx));
        advance_for_check(&mut h.view);
        wait_until_visual(&mut h.view, "TextArea en-US underline", |view| {
            wavy_underlines(view).len() == 1
        });

        // Switch en-US -> vi-VN while the en-US menu stays open; "speling" is also misspelled in vi-VN at 0..7.
        let pt = area_word_point(&mut h.view, &area, "speling");
        h.right_click(pt);
        h.wait_for_menu_items("TextArea en-US suggestions", |items| {
            items.first().is_some_and(|row| row.label == "spelling")
        });
        h.update(|e, _, cx| e.set_spellcheck(language("vi-VN"), cx));
        wait_for_area_ready(&mut h, "vi-VN");
        advance_for_check(&mut h.view);
        wait_until_visual(&mut h.view, "TextArea vi-VN underline", |view| {
            wavy_underlines(view).len() == 1
        });
        h.click_menu_item("spelling");
        h.assert_menu_closed();
        assert_eq!(
            h.read(|e| e.text().to_owned()),
            "speling",
            "stale suggestion after language change must do nothing"
        );
        assert_eq!(wavy_underlines(&mut h.view).len(), 1);
        assert_eq!(h.focused(), Some(focus));
    }

    {
        let mut app = cx.new_app();
        let backend = backend_for_actions();
        let mut h = MenuHarness::open(&mut app, backend.clone(), |window, cx| {
            TextField::new(window, cx)
                .label("Lang")
                .spellcheck(language("en-US"))
        });
        let inner = h.read(|f| f.input().clone());
        h.focus_editor();
        wait_for_field_ready(&mut h, "en-US");

        h.update(|e, _, cx| e.set_text("speling", cx));
        advance_for_check(&mut h.view);
        wait_until_visual(&mut h.view, "TextField en-US underline", |view| {
            wavy_underlines(view).len() == 1
        });

        let pt = input_word_point(&mut h.view, &inner, "text-field-box", "speling");
        h.right_click(pt);
        h.wait_for_menu_items("TextField en-US suggestions", |items| {
            items.first().is_some_and(|row| row.label == "spelling")
        });
        h.update(|e, _, cx| e.set_spellcheck(language("vi-VN"), cx));
        wait_for_field_ready(&mut h, "vi-VN");
        advance_for_check(&mut h.view);
        wait_until_visual(&mut h.view, "TextField vi-VN underline", |view| {
            wavy_underlines(view).len() == 1
        });
        h.click_menu_item("Ignore");
        h.assert_menu_closed();
        settle_visual(&mut h.view);
        assert_eq!(
            wavy_underlines(&mut h.view).len(),
            1,
            "stale Ignore after language change must not ignore the word in the new language"
        );
        assert!(snapshot_files(&h.data_dir).is_empty());
        no_system_dictionary_call(&backend);
    }
}

#[gpui::test]
fn ignore_accepts_word_in_that_field_and_language_only_and_keeps_focus_and_selection(
    cx: &mut TestAppContext,
) {
    struct TwoFields {
        root: FocusHandle,
        first: Entity<TextInput>,
        second: Entity<TextField>,
        area: Entity<TextArea>,
    }

    impl Render for TwoFields {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .relative()
                .track_focus(&self.root)
                .p_4()
                .child(
                    v_flex()
                        .w(px(360.))
                        .gap_2()
                        .child(
                            div()
                                .debug_selector(|| "first-input".into())
                                .child(self.first.clone()),
                        )
                        .child(self.second.clone())
                        .child(self.area.clone()),
                )
                .child(render_menu_overlay(&self.root, window, cx))
        }
    }

    let backend = backend_for_actions();
    let data = setup_env(cx, &backend);
    let data_dir = data.path().join("data");

    let window = cx.open_window(size(px(640.), px(520.)), |window, cx| TwoFields {
        root: cx.focus_handle(),
        first: cx.new(|cx| TextInput::new(window, cx).spellcheck(language("en-US"))),
        second: cx.new(|cx| {
            TextField::new(window, cx)
                .label("Second")
                .spellcheck(language("en-US"))
        }),
        area: cx.new(|cx| {
            TextArea::new(window, cx)
                .rows(2)
                .spellcheck(language("en-US"))
        }),
    });
    let (first, second, area) = window
        .read_with(cx, |host, _| {
            (host.first.clone(), host.second.clone(), host.area.clone())
        })
        .unwrap();
    let second_inner = second.read_with(cx, |f, _| f.input().clone());
    let mut view = VisualTestContext::from_window(window.into(), cx);
    view.update(|window, _| window.activate_window());
    draw_frame(&mut view);

    wait_until_visual(&mut view, "all three fields ready", |view| {
        first.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
            && second.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
            && area.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
    });

    view.update(|_, cx| {
        first.update(cx, |e, cx| e.set_text("speling teh", cx));
        second.update(cx, |e, cx| e.set_text("speling", cx));
        area.update(cx, |e, cx| e.set_text("speling teh", cx));
    });
    advance_for_check(&mut view);
    // 2 in first + 1 in second + 2 in area = 5 underlines.
    wait_until_visual(&mut view, "five initial underlines", |view| {
        wavy_underlines(view).len() == 5
    });

    // Ignore "speling" in `first` while keeping a non-empty selection spanning "speling" (0..7).
    let first_focus = view.read(|cx| first.focus_handle(cx));
    view.update(|window, cx| first_focus.focus(window, cx));
    set_input_selection(&mut view, &first, 0..7);
    draw_frame(&mut view);
    let pt = input_word_point(&mut view, &first, "first-input", "speling");
    view.simulate_mouse_down(pt, gpui::MouseButton::Right, gpui::Modifiers::default());
    view.simulate_mouse_up(pt, gpui::MouseButton::Right, gpui::Modifiers::default());
    draw_frame(&mut view);

    let mut ignore_row = None;
    wait_until_visual(&mut view, "first menu Ignore row", |view| {
        let items = menu_items(view);
        ignore_row = items.iter().find(|i| i.label == "Ignore").map(|i| i.index);
        items.first().is_some_and(|i| i.label == "spelling") && ignore_row.is_some()
    });
    let at = view
        .debug_bounds(MENU_ROW_SELECTORS[ignore_row.unwrap()])
        .unwrap()
        .center();
    view.simulate_click(at, gpui::Modifiers::default());
    draw_frame(&mut view);

    // 1 underline disappeared in `first` (now 4 total: "teh" in first + "speling" in second + 2 in area).
    wait_until_visual(&mut view, "four underlines after Ignore", |view| {
        wavy_underlines(view).len() == 4
    });
    assert_eq!(
        view.update(|window, cx| window.focused(cx)),
        Some(first_focus.clone()),
        "focus must stay on TextInput after Ignore"
    );
    assert_eq!(
        input_selection(&mut view, &first),
        0..7,
        "non-empty selection must be kept after Ignore"
    );

    // Re-opening menu on "speling" in `first` now shows NO spelling section.
    view.simulate_mouse_down(pt, gpui::MouseButton::Right, gpui::Modifiers::default());
    view.simulate_mouse_up(pt, gpui::MouseButton::Right, gpui::Modifiers::default());
    draw_frame(&mut view);
    let labels: Vec<String> = menu_items(&mut view).into_iter().map(|i| i.label).collect();
    assert_eq!(
        labels, EXPECTED_EN_DEFAULTS,
        "ignored word in the same field must no longer show spelling items"
    );
    let os = view.read(|cx| cx.platform_info().os);
    let esc = gpui::Keystroke::parse_with_os("escape", os)
        .unwrap()
        .with_simulated_ime();
    view.update(|window, cx| window.dispatch_keystroke(esc.clone(), cx));
    view.simulate_event(gpui::KeyUpEvent { keystroke: esc });
    draw_frame(&mut view);

    // `second` (TextField) STILL underlines "speling" and STILL shows spelling items for it!
    let second_pt = input_word_point(&mut view, &second_inner, "text-field-box", "speling");
    view.simulate_mouse_down(
        second_pt,
        gpui::MouseButton::Right,
        gpui::Modifiers::default(),
    );
    view.simulate_mouse_up(
        second_pt,
        gpui::MouseButton::Right,
        gpui::Modifiers::default(),
    );
    draw_frame(&mut view);
    wait_until_visual(&mut view, "second field still shows suggestions", |view| {
        menu_items(view)
            .first()
            .is_some_and(|i| i.label == "spelling")
    });
    let esc = gpui::Keystroke::parse_with_os("escape", os)
        .unwrap()
        .with_simulated_ime();
    view.update(|window, cx| window.dispatch_keystroke(esc.clone(), cx));
    view.simulate_event(gpui::KeyUpEvent { keystroke: esc });
    draw_frame(&mut view);

    // Ignore in `area` via keyboard with caret inside "speling" keeps focus and caret offset.
    let area_focus = view.read(|cx| area.focus_handle(cx));
    view.update(|window, cx| area_focus.focus(window, cx));
    set_area_selection(&mut view, &area, 3..3);
    draw_frame(&mut view);
    let open = gpui::Keystroke::parse_with_os("shift-f10", os)
        .unwrap()
        .with_simulated_ime();
    view.update(|window, cx| window.dispatch_keystroke(open.clone(), cx));
    view.simulate_event(gpui::KeyUpEvent { keystroke: open });
    draw_frame(&mut view);
    let mut area_ignore = None;
    wait_until_visual(&mut view, "TextArea Ignore row", |view| {
        let items = menu_items(view);
        area_ignore = items.iter().find(|i| i.label == "Ignore").map(|i| i.index);
        items.first().is_some_and(|i| i.label == "spelling") && area_ignore.is_some()
    });
    let at = view
        .debug_bounds(MENU_ROW_SELECTORS[area_ignore.unwrap()])
        .unwrap()
        .center();
    view.simulate_click(at, gpui::Modifiers::default());
    draw_frame(&mut view);
    wait_until_visual(
        &mut view,
        "three underlines after TextArea Ignore",
        |view| wavy_underlines(view).len() == 3,
    );
    assert_eq!(
        view.update(|window, cx| window.focused(cx)),
        Some(area_focus),
        "focus must stay on TextArea after Ignore"
    );
    assert_eq!(
        area_selection_utf16(&mut view, &area),
        3..3,
        "caret position must be kept after Ignore in TextArea"
    );

    // Switching `first` to vi-VN does NOT carry the en-US ignore over: "speling" is underlined again.
    view.update(|_, cx| {
        first.update(cx, |e, cx| e.set_spellcheck(language("vi-VN"), cx));
    });
    wait_until_visual(&mut view, "first switched to vi-VN", |view| {
        first.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("vi-VN")
    });
    advance_for_check(&mut view);
    wait_until_visual(&mut view, "speling underlined again in vi-VN", |view| {
        wavy_underlines(view).len() == 4
    });

    assert!(
        snapshot_files(&data_dir).is_empty(),
        "Ignore must stay in memory and never write to the app's data folder"
    );
    no_system_dictionary_call(&backend);
}

#[test]
fn learn_writes_app_word_list_accepts_across_fields_survives_restart_and_keeps_focus_and_selection()
{
    let shared_data = TempDir::new().expect("shared data dir");

    // Session 1: Learn "flurb" from TextField menu, verify across TextInput + TextArea + vi-VN isolation.
    {
        let mut cx = TestAppContext::build(gpui::TestDispatcher::new(11), None);
        let backend = backend_for_actions();
        let settings_dir = TempDir::new().unwrap();
        setup_env_with_data_dir(&mut cx, &backend, settings_dir.path(), shared_data.path());

        struct ThreeFields {
            root: FocusHandle,
            field_en: Entity<TextField>,
            input_en: Entity<TextInput>,
            area_vi: Entity<TextArea>,
        }

        impl Render for ThreeFields {
            fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                div()
                    .size_full()
                    .relative()
                    .track_focus(&self.root)
                    .p_4()
                    .child(
                        v_flex()
                            .w(px(360.))
                            .gap_2()
                            .child(self.field_en.clone())
                            .child(
                                div()
                                    .debug_selector(|| "input-en".into())
                                    .child(self.input_en.clone()),
                            )
                            .child(self.area_vi.clone()),
                    )
                    .child(render_menu_overlay(&self.root, window, cx))
            }
        }

        let window = cx.open_window(size(px(640.), px(520.)), |window, cx| ThreeFields {
            root: cx.focus_handle(),
            field_en: cx.new(|cx| {
                TextField::new(window, cx)
                    .label("English field")
                    .spellcheck(language("en-US"))
            }),
            input_en: cx.new(|cx| TextInput::new(window, cx).spellcheck(language("en-US"))),
            area_vi: cx.new(|cx| {
                TextArea::new(window, cx)
                    .rows(2)
                    .spellcheck(language("vi-VN"))
            }),
        });
        let (field_en, input_en, area_vi) = window
            .read_with(&cx, |host, _| {
                (
                    host.field_en.clone(),
                    host.input_en.clone(),
                    host.area_vi.clone(),
                )
            })
            .unwrap();
        let field_inner = field_en.read_with(&cx, |f, _| f.input().clone());
        let mut view = VisualTestContext::from_window(window.into(), &cx);
        view.update(|window, _| window.activate_window());
        draw_frame(&mut view);

        wait_until_visual(&mut view, "three fields ready", |view| {
            field_en.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
                && input_en.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
                && area_vi.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("vi-VN")
        });

        view.update(|_, cx| {
            field_en.update(cx, |e, cx| e.set_text("flurb teh", cx));
            input_en.update(cx, |e, cx| e.set_text("flurb flurbb", cx));
            area_vi.update(cx, |e, cx| e.set_text("flurb", cx));
        });
        advance_for_check(&mut view);
        // 2 in field_en + 2 in input_en + 1 in area_vi = 5 underlines.
        wait_until_visual(&mut view, "five initial underlines", |view| {
            wavy_underlines(view).len() == 5
        });

        // Select "flurb" (0..5) in `field_en`, right-click inside selection, click "Learn in this app".
        let field_focus = view.read(|cx| field_en.focus_handle(cx));
        view.update(|window, cx| field_focus.focus(window, cx));
        set_input_selection(&mut view, &field_inner, 0..5);
        draw_frame(&mut view);
        let pt = input_word_point(&mut view, &field_inner, "text-field-box", "flurb");
        view.simulate_mouse_down(pt, gpui::MouseButton::Right, gpui::Modifiers::default());
        view.simulate_mouse_up(pt, gpui::MouseButton::Right, gpui::Modifiers::default());
        draw_frame(&mut view);

        let mut learn_row = None;
        wait_until_visual(&mut view, "Learn in this app row", |view| {
            let items = menu_items(view);
            learn_row = items
                .iter()
                .find(|i| i.label == "Learn in this app")
                .map(|i| i.index);
            items.first().is_some_and(|i| i.label == "blur") && learn_row.is_some()
        });
        let at = view
            .debug_bounds(MENU_ROW_SELECTORS[learn_row.unwrap()])
            .unwrap()
            .center();
        view.simulate_click(at, gpui::Modifiers::default());
        draw_frame(&mut view);

        // "flurb" disappears in BOTH en-US fields (2 underlines removed -> 3 left: "teh", "flurbb", vi "flurb").
        wait_until_visual(&mut view, "three underlines after Learn", |view| {
            wavy_underlines(view).len() == 3
        });
        assert_eq!(
            view.update(|window, cx| window.focused(cx)),
            Some(field_focus),
            "focus must stay on TextField after Learn"
        );
        assert_eq!(
            input_selection(&mut view, &field_inner),
            0..5,
            "selection must be kept after Learn"
        );

        // Learned word is written to the app's data folder with no leftover temp files.
        let files = snapshot_files(shared_data.path());
        assert!(
            files.keys().any(|p| p.ends_with("en-US.json")),
            "Learn must persist en-US.json in the data folder: {files:?}"
        );
        for path in files.keys() {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            assert!(
                !name.ends_with(".tmp"),
                "no temporary file should remain after atomic Learn write: {path:?}"
            );
        }

        // Learned word is accepted, never injected into suggestions for "flurbb".
        let flurbb_pt = input_word_point(&mut view, &input_en, "input-en", "flurbb");
        view.simulate_mouse_down(
            flurbb_pt,
            gpui::MouseButton::Right,
            gpui::Modifiers::default(),
        );
        view.simulate_mouse_up(
            flurbb_pt,
            gpui::MouseButton::Right,
            gpui::Modifiers::default(),
        );
        draw_frame(&mut view);
        wait_until_visual(&mut view, "flurbb suggestions", |view| {
            menu_items(view).first().is_some_and(|i| i.label == "blur")
        });
        let labels: Vec<String> = menu_items(&mut view).into_iter().map(|i| i.label).collect();
        assert!(
            !labels.iter().any(|l| l == "flurb"),
            "learned word must never be injected into suggestions: {labels:?}"
        );
        no_system_dictionary_call(&backend);
    }

    // Session 2 (restart): fresh TestAppContext & backend against the same data dir accepts "flurb" in en-US.
    {
        let mut cx = TestAppContext::build(gpui::TestDispatcher::new(12), None);
        let backend = backend_for_actions();
        let mut h = MenuHarness::open_with_data_dir(
            &mut cx,
            backend.clone(),
            shared_data.path().to_path_buf(),
            |window, cx| TextInput::new(window, cx).spellcheck(language("en-US")),
        );
        let input = h.entity.clone();
        h.focus_editor();
        wait_for_input_ready(&mut h, "en-US");

        h.update(|e, _, cx| e.set_text("flurb teh", cx));
        advance_for_check(&mut h.view);
        wait_until_visual(&mut h.view, "only teh underlined after restart", |view| {
            wavy_underlines(view).len() == 1
        });

        let flurb_pt = input_word_point(&mut h.view, &input, "editor-host", "flurb");
        h.right_click(flurb_pt);
        h.assert_default_items_only("learned word has no spelling section after restart");
        h.close_menu();
        no_system_dictionary_call(&backend);
    }
}
