#![cfg(feature = "dev")]
//! Fields and states that must never be spellchecked (#78 part B):
//! masked (password), number fields, disabled, read-only, placeholder text,
//! and while an input method composes (marked text keeps its own look, and is
//! checked after commit).
//!
//! Assumed API and seams are documented in `support/spellcheck_fields.rs`.

#[allow(dead_code)]
#[path = "support/spellcheck_fields.rs"]
mod support;

use gpui::{
    AppContext as _, Context, Entity, EntityInputHandler as _, Focusable as _, IntoElement,
    ParentElement as _, Render, Styled as _, TestAppContext, VisualTestContext, Window, div, px,
    size,
};
use support::*;
use yard_ui::{
    NumberField, SPELLCHECK_MAX_WAIT, SpellcheckBackend, SpellcheckStatus, TextArea, TextField,
    TextInput, v_flex,
};

fn english_typos() -> SpellcheckBackend {
    let backend = memory(&["en-US"]);
    backend.misspell("en-US", "speling", &["spelling"]);
    backend.misspell("en-US", "teh", &["the"]);
    backend.misspell("en-US", "placeholdertypo", &["placeholder"]);
    backend
}

fn advance_past_max_wait(view: &mut gpui::VisualTestContext) {
    draw_frame(view);
    view.executor().advance_clock(SPELLCHECK_MAX_WAIT);
    settle_visual(view);
}

#[gpui::test]
fn masked_text_input_and_text_field_are_never_checked_and_masking_live_clears_marks(
    cx: &mut TestAppContext,
) {
    // 1. Masked TextInput is never checked.
    {
        let mut app = cx.new_app();
        let backend = english_typos();
        let mut h = FieldHarness::open(&mut app, backend.clone(), 320., None, |window, cx| {
            TextInput::new(window, cx)
                .masked(true)
                .spellcheck(language("en-US"))
        });
        h.update(|input, _, cx| input.set_text("speling teh", cx));
        advance_past_max_wait(&mut h.view);

        assert!(
            checks(&backend).is_empty(),
            "masked TextInput must never send password text to the checker: {:?}",
            checks(&backend)
        );
        assert!(
            wavy_underlines(&mut h.view).is_empty(),
            "masked TextInput must never paint wavy underlines"
        );
    }

    // 2. Masked TextField is never checked.
    {
        let mut app = cx.new_app();
        let backend = english_typos();
        let mut h = FieldHarness::open(&mut app, backend.clone(), 320., None, |window, cx| {
            TextField::new(window, cx)
                .label("Password")
                .masked(true)
                .spellcheck(language("en-US"))
        });
        h.update(|field, _, cx| field.set_text("speling teh", cx));
        advance_past_max_wait(&mut h.view);

        assert!(
            checks(&backend).is_empty(),
            "masked TextField must never send password text to the checker: {:?}",
            checks(&backend)
        );
        assert!(
            wavy_underlines(&mut h.view).is_empty(),
            "masked TextField must never paint wavy underlines"
        );
    }

    // 3. Toggling masked on live clears existing marks and blocks further checks; unmasking resumes.
    {
        let mut app = cx.new_app();
        let backend = english_typos();
        let mut h = FieldHarness::open(&mut app, backend.clone(), 320., None, |window, cx| {
            TextInput::new(window, cx).spellcheck(language("en-US"))
        });
        wait_until_visual(&mut h.view, "TextInput ready", |view| {
            h.entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
        });
        h.update(|input, _, cx| input.set_text("speling", cx));
        advance_for_check(&mut h.view);
        wait_for_checks_visual(&mut h.view, &backend, 1);
        wait_until_visual(&mut h.view, "unmasked underline", |view| {
            wavy_underlines(view).len() == 1
        });

        h.update(|input, _, cx| input.set_masked(true, cx));
        h.draw();
        assert!(
            wavy_underlines(&mut h.view).is_empty(),
            "masking live must immediately clear wavy underlines"
        );
        h.update(|input, _, cx| input.set_text("teh", cx));
        advance_past_max_wait(&mut h.view);
        assert_eq!(
            checks(&backend).len(),
            1,
            "edits while masked must never trigger a check"
        );
        assert!(wavy_underlines(&mut h.view).is_empty());

        h.update(|input, _, cx| input.set_masked(false, cx));
        advance_for_check(&mut h.view);
        wait_for_checks_visual(&mut h.view, &backend, 2);
        wait_until_visual(&mut h.view, "underline after unmask", |view| {
            wavy_underlines(view).len() == 1
        });
        no_system_dictionary_call(&backend);
    }
}

#[gpui::test]
fn number_field_is_never_checked_even_with_draft_text_or_inner_input_spellcheck(
    cx: &mut TestAppContext,
) {
    let backend = english_typos();
    let mut h = FieldHarness::open(cx, backend.clone(), 320., None, |window, cx| {
        NumberField::new(window, cx).label("Quantity").value(42.)
    });

    // Focus the number field and type uncommitted text that would be misspelled in English.
    let inner = h
        .entity
        .read_with(&h.view, |field, _| field.input().clone());
    h.view
        .update(|window, cx| inner.focus_handle(cx).focus(window, cx));
    h.draw();
    h.view.update(|_, cx| {
        inner.update(cx, |input, cx| input.set_text("speling", cx));
    });
    advance_past_max_wait(&mut h.view);
    assert!(
        checks(&backend).is_empty(),
        "NumberField must never check spelling: {:?}",
        checks(&backend)
    );
    assert!(wavy_underlines(&mut h.view).is_empty());

    // Even if someone enables spellcheck on NumberField's inner TextInput, number fields are never checked.
    h.view.update(|_, cx| {
        inner.update(cx, |input, cx| {
            input.set_spellcheck(language("en-US"), cx);
            input.set_text("speling teh", cx);
        });
    });
    advance_past_max_wait(&mut h.view);
    assert!(
        checks(&backend).is_empty(),
        "NumberField must remain unchecked even if inner TextInput::set_spellcheck is called: {:?}",
        checks(&backend)
    );
    assert!(wavy_underlines(&mut h.view).is_empty());
    no_system_dictionary_call(&backend);
}

#[gpui::test]
fn number_field_inner_input_reports_off_before_first_render_and_never_reaches_checker(
    cx: &mut TestAppContext,
) {
    let backend = english_typos();
    let _data = setup_env(cx, &backend, None);

    struct InnerOnly {
        _owner: Entity<NumberField>,
        inner: Entity<TextInput>,
    }

    impl Render for InnerOnly {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            v_flex()
                .size_full()
                .child(div().w(px(320.)).child(self.inner.clone()))
        }
    }

    let window = cx.open_window(size(px(640.), px(480.)), |window, cx| {
        let owner = cx.new(|cx| NumberField::new(window, cx).label("Quantity").value(42.));
        let inner = owner.read(cx).input().clone();

        // Before ANY render of NumberField or its inner TextInput, enabling spellcheck must keep Off.
        inner.update(cx, |input, cx| {
            input.set_spellcheck(language("en-US"), cx);
            assert_eq!(
                input.spellcheck_status(cx),
                SpellcheckStatus::Off,
                "NumberField::input() must report Off immediately before any render"
            );
            input.set_text("speling teh", cx);
        });
        assert_eq!(
            inner.read(cx).spellcheck_status(cx),
            SpellcheckStatus::Off,
            "NumberField::input() must stay Off after setting draft text before render"
        );

        InnerOnly {
            _owner: owner,
            inner,
        }
    });

    let inner = window
        .read_with(cx, |host, _| host.inner.clone())
        .expect("inner input");
    let mut view = VisualTestContext::from_window(window.into(), cx);
    // Mount and draw ONLY the inner TextInput without ever rendering the NumberField wrapper.
    draw_frame(&mut view);
    advance_past_max_wait(&mut view);

    assert_eq!(
        inner.read_with(&view, |input, cx| input.spellcheck_status(cx)),
        SpellcheckStatus::Off,
        "NumberField::input() mounted directly without parent render must report Off"
    );
    assert_eq!(
        discovers(&backend),
        0,
        "NumberField::input() must never trigger backend discovery: {:?}",
        backend.calls()
    );
    assert!(
        checks(&backend).is_empty(),
        "NumberField::input() must never send draft text to the fake checker: {:?}",
        checks(&backend)
    );
    assert!(
        wavy_underlines(&mut view).is_empty(),
        "NumberField::input() must paint no wavy underlines"
    );
    no_system_dictionary_call(&backend);
}

#[gpui::test]
fn disabled_fields_are_never_checked_and_disabling_live_clears_marks(cx: &mut TestAppContext) {
    // 1. Disabled at construction: TextInput, TextField, TextArea.
    {
        let mut app = cx.new_app();
        let backend = english_typos();
        let mut h = FieldHarness::open(&mut app, backend.clone(), 320., None, |window, cx| {
            TextInput::new(window, cx)
                .disabled(true)
                .spellcheck(language("en-US"))
        });
        h.update(|input, _, cx| input.set_text("speling", cx));
        advance_past_max_wait(&mut h.view);
        assert!(checks(&backend).is_empty());
        assert!(wavy_underlines(&mut h.view).is_empty());
    }
    {
        let mut app = cx.new_app();
        let backend = english_typos();
        let mut h = FieldHarness::open(&mut app, backend.clone(), 320., None, |window, cx| {
            TextField::new(window, cx)
                .label("Disabled")
                .disabled(true)
                .spellcheck(language("en-US"))
        });
        h.update(|field, _, cx| field.set_text("speling", cx));
        advance_past_max_wait(&mut h.view);
        assert!(checks(&backend).is_empty());
        assert!(wavy_underlines(&mut h.view).is_empty());
    }
    {
        let mut app = cx.new_app();
        let backend = english_typos();
        let mut h = FieldHarness::open(&mut app, backend.clone(), 320., None, |window, cx| {
            TextArea::new(window, cx)
                .rows(3)
                .disabled(true)
                .spellcheck(language("en-US"))
        });
        h.update(|area, _, cx| area.set_text("speling", cx));
        advance_past_max_wait(&mut h.view);
        assert!(checks(&backend).is_empty());
        assert!(wavy_underlines(&mut h.view).is_empty());
    }

    // 2. Disabling live clears marks and re-enabling resumes checking (TextInput & TextField).
    {
        let mut app = cx.new_app();
        let backend = english_typos();
        let mut h = FieldHarness::open(&mut app, backend.clone(), 320., None, |window, cx| {
            TextField::new(window, cx)
                .label("Live")
                .spellcheck(language("en-US"))
        });
        wait_until_visual(&mut h.view, "TextField ready", |view| {
            h.entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
        });
        h.update(|field, _, cx| field.set_text("speling", cx));
        advance_for_check(&mut h.view);
        wait_for_checks_visual(&mut h.view, &backend, 1);
        wait_until_visual(&mut h.view, "underline before disable", |view| {
            wavy_underlines(view).len() == 1
        });

        h.update(|field, _, cx| field.set_disabled(true, cx));
        h.draw();
        assert!(
            wavy_underlines(&mut h.view).is_empty(),
            "disabling live must clear wavy underlines"
        );
        h.update(|field, _, cx| field.set_text("teh", cx));
        advance_past_max_wait(&mut h.view);
        assert_eq!(checks(&backend).len(), 1, "no checks while disabled");

        h.update(|field, _, cx| field.set_disabled(false, cx));
        advance_for_check(&mut h.view);
        wait_for_checks_visual(&mut h.view, &backend, 2);
        wait_until_visual(&mut h.view, "underline after re-enable", |view| {
            wavy_underlines(view).len() == 1
        });
    }
}

#[gpui::test]
fn read_only_fields_are_never_checked_and_toggling_read_only_live_clears_and_resumes(
    cx: &mut TestAppContext,
) {
    // 1. Read-only at construction: TextInput, TextField, TextArea.
    {
        let mut app = cx.new_app();
        let backend = english_typos();
        let mut h = FieldHarness::open(&mut app, backend.clone(), 320., None, |window, cx| {
            TextInput::new(window, cx)
                .read_only(true)
                .spellcheck(language("en-US"))
        });
        h.update(|input, _, cx| input.set_text("speling", cx));
        advance_past_max_wait(&mut h.view);
        assert!(checks(&backend).is_empty());
        assert!(wavy_underlines(&mut h.view).is_empty());
    }
    {
        let mut app = cx.new_app();
        let backend = english_typos();
        let mut h = FieldHarness::open(&mut app, backend.clone(), 320., None, |window, cx| {
            TextField::new(window, cx)
                .label("Read only")
                .read_only(true)
                .spellcheck(language("en-US"))
        });
        h.update(|field, _, cx| field.set_text("speling", cx));
        advance_past_max_wait(&mut h.view);
        assert!(checks(&backend).is_empty());
        assert!(wavy_underlines(&mut h.view).is_empty());
    }
    {
        let mut app = cx.new_app();
        let backend = english_typos();
        let mut h = FieldHarness::open(&mut app, backend.clone(), 320., None, |window, cx| {
            TextArea::new(window, cx)
                .rows(3)
                .read_only(true)
                .spellcheck(language("en-US"))
        });
        h.update(|area, _, cx| area.set_text("speling", cx));
        advance_past_max_wait(&mut h.view);
        assert!(checks(&backend).is_empty());
        assert!(wavy_underlines(&mut h.view).is_empty());
    }

    // 2. Toggling read-only live on TextArea clears marks and blocks checks; clearing read-only resumes.
    {
        let mut app = cx.new_app();
        let backend = english_typos();
        let mut h = FieldHarness::open(&mut app, backend.clone(), 320., None, |window, cx| {
            TextArea::new(window, cx)
                .rows(3)
                .spellcheck(language("en-US"))
        });
        wait_until_visual(&mut h.view, "TextArea ready", |view| {
            h.entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
        });
        h.update(|area, _, cx| area.set_text("speling", cx));
        advance_for_check(&mut h.view);
        wait_for_checks_visual(&mut h.view, &backend, 1);
        wait_until_visual(&mut h.view, "underline before read-only", |view| {
            wavy_underlines(view).len() == 1
        });

        h.update(|area, _, cx| area.set_read_only(true, cx));
        h.draw();
        assert!(
            wavy_underlines(&mut h.view).is_empty(),
            "setting read-only live must clear wavy underlines"
        );
        h.update(|area, _, cx| area.set_text("teh", cx));
        advance_past_max_wait(&mut h.view);
        assert_eq!(checks(&backend).len(), 1, "no checks while read-only");

        h.update(|area, _, cx| area.set_read_only(false, cx));
        advance_for_check(&mut h.view);
        wait_for_checks_visual(&mut h.view, &backend, 2);
        wait_until_visual(&mut h.view, "underline after writable", |view| {
            wavy_underlines(view).len() == 1
        });
    }
}

#[gpui::test]
fn placeholder_text_is_never_checked_on_text_input_text_field_or_text_area(
    cx: &mut TestAppContext,
) {
    // 1. TextInput
    {
        let mut app = cx.new_app();
        let backend = english_typos();
        let mut h = FieldHarness::open(&mut app, backend.clone(), 320., None, |window, cx| {
            TextInput::new(window, cx)
                .placeholder("placeholdertypo")
                .spellcheck(language("en-US"))
        });
        wait_until_visual(&mut h.view, "TextInput ready", |view| {
            h.entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
        });
        advance_past_max_wait(&mut h.view);
        assert!(
            checks(&backend).is_empty(),
            "TextInput placeholder must never be checked: {:?}",
            checks(&backend)
        );
        assert!(wavy_underlines(&mut h.view).is_empty());

        // Real text is checked once entered.
        h.update(|input, _, cx| input.set_text("teh", cx));
        advance_for_check(&mut h.view);
        wait_for_checks_visual(&mut h.view, &backend, 1);
        assert_eq!(check_texts(&backend), vec!["teh"]);
        wait_until_visual(&mut h.view, "TextInput real text underline", |view| {
            wavy_underlines(view).len() == 1
        });
    }

    // 2. TextField
    {
        let mut app = cx.new_app();
        let backend = english_typos();
        let mut h = FieldHarness::open(&mut app, backend.clone(), 320., None, |window, cx| {
            TextField::new(window, cx)
                .label("Field")
                .placeholder("placeholdertypo")
                .spellcheck(language("en-US"))
        });
        wait_until_visual(&mut h.view, "TextField ready", |view| {
            h.entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
        });
        advance_past_max_wait(&mut h.view);
        assert!(
            checks(&backend).is_empty(),
            "TextField placeholder must never be checked: {:?}",
            checks(&backend)
        );
        assert!(wavy_underlines(&mut h.view).is_empty());
    }

    // 3. TextArea
    {
        let mut app = cx.new_app();
        let backend = english_typos();
        let mut h = FieldHarness::open(&mut app, backend.clone(), 320., None, |window, cx| {
            TextArea::new(window, cx)
                .rows(3)
                .placeholder("placeholdertypo")
                .spellcheck(language("en-US"))
        });
        wait_until_visual(&mut h.view, "TextArea ready", |view| {
            h.entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
        });
        advance_past_max_wait(&mut h.view);
        assert!(
            checks(&backend).is_empty(),
            "TextArea placeholder must never be checked: {:?}",
            checks(&backend)
        );
        assert!(wavy_underlines(&mut h.view).is_empty());
    }
}

#[gpui::test]
fn ime_composition_is_never_checked_keeps_its_own_look_and_checks_after_commit(
    cx: &mut TestAppContext,
) {
    // 1. TextInput IME composition -> commit via replace_text_in_range and unmark_text.
    {
        let mut app = cx.new_app();
        let backend = english_typos();
        let mut h = FieldHarness::open(&mut app, backend.clone(), 360., None, |window, cx| {
            TextInput::new(window, cx).spellcheck(language("en-US"))
        });
        let fg = editor_foreground(&mut h.view);
        let warning = warning_color(&mut h.view);
        wait_until_visual(&mut h.view, "TextInput ready", |view| {
            h.entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
        });
        let initial_discovers = discovers(&backend);
        assert_eq!(
            initial_discovers, 1,
            "TextInput should run one initial Discover before composing"
        );

        h.update(|input, window, cx| {
            input.set_text("hello ", cx);
            input.replace_and_mark_text_in_range(None, "speling", None, window, cx);
        });
        assert_eq!(
            h.entity.read_with(&h.view, |e, cx| e.spellcheck_status(cx)),
            available("en-US"),
            "TextInput must keep Available status immediately on IME composition start"
        );
        advance_past_max_wait(&mut h.view);
        assert_eq!(
            h.entity.read_with(&h.view, |e, cx| e.spellcheck_status(cx)),
            available("en-US"),
            "TextInput must keep Available status throughout IME composition"
        );
        assert_eq!(
            discovers(&backend),
            initial_discovers,
            "TextInput composing must not trigger extra Discover calls"
        );

        assert!(
            !check_texts(&backend).iter().any(|t| t.contains("speling")),
            "TextInput must never send composing IME text to the checker: {:?}",
            check_texts(&backend)
        );
        assert!(
            wavy_underlines(&mut h.view).is_empty(),
            "TextInput must not draw wavy spelling underlines while composing"
        );
        let ime = straight_underlines(&mut h.view);
        assert_eq!(
            ime.len(),
            1,
            "IME marked text in TextInput must keep its own straight underline: {ime:?}"
        );
        assert_eq!(
            ime[0].color, fg,
            "IME marked underline must keep its foreground text color (not warning)"
        );

        // Commit the composition: IME underline disappears and spellcheck underlines the word.
        let before = checks(&backend).len();
        h.update(|input, window, cx| {
            input.replace_text_in_range(None, "speling", window, cx);
        });
        assert_eq!(
            h.entity.read_with(&h.view, |e, cx| e.spellcheck_status(cx)),
            available("en-US"),
            "TextInput must keep Available status immediately on IME commit (never Checking/Off)"
        );
        advance_for_check(&mut h.view);
        wait_for_checks_visual(&mut h.view, &backend, before + 1);
        wait_until_visual(
            &mut h.view,
            "TextInput wavy underline after commit",
            |view| wavy_underlines(view).len() == 1,
        );
        assert_eq!(
            h.entity.read_with(&h.view, |e, cx| e.spellcheck_status(cx)),
            available("en-US")
        );
        assert_eq!(
            discovers(&backend),
            initial_discovers,
            "TextInput committing IME composition must not trigger a fresh Discover"
        );
        assert!(
            straight_underlines(&mut h.view).is_empty(),
            "IME straight underline must be gone after commit"
        );
        assert_eq!(wavy_underlines(&mut h.view)[0].color, warning);

        // Also verify unmark_text resumes checking after composing after an existing word.
        h.update(|input, window, cx| {
            input.replace_text_in_range(None, " ", window, cx);
            input.replace_and_mark_text_in_range(None, "teh", None, window, cx);
        });
        assert_eq!(
            h.entity.read_with(&h.view, |e, cx| e.spellcheck_status(cx)),
            available("en-US"),
            "TextInput must keep Available status on second IME composition"
        );
        advance_past_max_wait(&mut h.view);
        assert_eq!(
            h.entity.read_with(&h.view, |e, cx| e.spellcheck_status(cx)),
            available("en-US")
        );
        assert!(
            wavy_underlines(&mut h.view).is_empty(),
            "TextInput must hide existing wavy marks while composing"
        );
        assert!(
            !check_texts(&backend).iter().any(|t| t.contains("teh")),
            "second IME composition must not be checked before unmark_text"
        );
        assert_eq!(straight_underlines(&mut h.view).len(), 1);
        assert_eq!(straight_underlines(&mut h.view)[0].color, fg);
        assert_eq!(discovers(&backend), initial_discovers);

        let before = checks(&backend).len();
        h.update(|input, window, cx| input.unmark_text(window, cx));
        assert_eq!(
            h.entity.read_with(&h.view, |e, cx| e.spellcheck_status(cx)),
            available("en-US"),
            "TextInput must keep Available status immediately on unmark_text"
        );
        advance_for_check(&mut h.view);
        wait_for_checks_visual(&mut h.view, &backend, before + 1);
        wait_until_visual(&mut h.view, "both words underlined after unmark", |view| {
            wavy_underlines(view).len() == 2
        });
        assert_eq!(
            h.entity.read_with(&h.view, |e, cx| e.spellcheck_status(cx)),
            available("en-US")
        );
        assert_eq!(
            discovers(&backend),
            initial_discovers,
            "TextInput unmark_text must not trigger a fresh Discover"
        );
        assert!(straight_underlines(&mut h.view).is_empty());
    }

    // 2. TextArea IME composition -> commit via replace_text_in_range and unmark_text.
    {
        let mut app = cx.new_app();
        let backend = english_typos();
        let mut h = FieldHarness::open(&mut app, backend.clone(), 360., None, |window, cx| {
            TextArea::new(window, cx)
                .rows(3)
                .spellcheck(language("en-US"))
        });
        let fg = editor_foreground(&mut h.view);
        let warning = warning_color(&mut h.view);
        wait_until_visual(&mut h.view, "TextArea ready", |view| {
            h.entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
        });
        let initial_discovers = discovers(&backend);
        assert_eq!(
            initial_discovers, 1,
            "TextArea should run one initial Discover before composing"
        );

        h.update(|area, window, cx| {
            area.set_text("hello ", cx);
            let at = "speling".encode_utf16().count();
            area.replace_and_mark_text_in_range(None, "speling", Some(at..at), window, cx);
        });
        assert_eq!(
            h.entity.read_with(&h.view, |e, cx| e.spellcheck_status(cx)),
            available("en-US"),
            "TextArea must keep Available status immediately on IME composition start"
        );
        advance_past_max_wait(&mut h.view);
        assert_eq!(
            h.entity.read_with(&h.view, |e, cx| e.spellcheck_status(cx)),
            available("en-US"),
            "TextArea must keep Available status throughout IME composition"
        );
        assert_eq!(
            discovers(&backend),
            initial_discovers,
            "TextArea composing must not trigger extra Discover calls"
        );

        assert!(
            !check_texts(&backend).iter().any(|t| t.contains("speling")),
            "TextArea must never send composing IME text to the checker: {:?}",
            check_texts(&backend)
        );
        assert!(
            wavy_underlines(&mut h.view).is_empty(),
            "TextArea must not draw wavy spelling underlines while composing"
        );
        let ime = straight_underlines(&mut h.view);
        assert_eq!(
            ime.len(),
            1,
            "IME marked text in TextArea must keep its own straight underline: {ime:?}"
        );
        assert_eq!(ime[0].color, fg);

        // Commit the composition: IME underline disappears and spellcheck underlines the word.
        let before = checks(&backend).len();
        h.update(|area, window, cx| {
            area.replace_text_in_range(None, "speling", window, cx);
        });
        assert_eq!(
            h.entity.read_with(&h.view, |e, cx| e.spellcheck_status(cx)),
            available("en-US"),
            "TextArea must keep Available status immediately on IME commit (never Checking/Off)"
        );
        advance_for_check(&mut h.view);
        wait_for_checks_visual(&mut h.view, &backend, before + 1);
        wait_until_visual(
            &mut h.view,
            "TextArea wavy underline after commit",
            |view| wavy_underlines(view).len() == 1,
        );
        assert_eq!(
            h.entity.read_with(&h.view, |e, cx| e.spellcheck_status(cx)),
            available("en-US")
        );
        assert_eq!(
            discovers(&backend),
            initial_discovers,
            "TextArea committing IME composition must not trigger a fresh Discover"
        );
        assert!(straight_underlines(&mut h.view).is_empty());
        assert_eq!(wavy_underlines(&mut h.view)[0].color, warning);

        // Starting another composition and finishing via unmark_text also suspends and resumes.
        h.update(|area, window, cx| {
            area.replace_text_in_range(None, " ", window, cx);
            let at = "teh".encode_utf16().count();
            area.replace_and_mark_text_in_range(None, "teh", Some(at..at), window, cx);
        });
        assert_eq!(
            h.entity.read_with(&h.view, |e, cx| e.spellcheck_status(cx)),
            available("en-US"),
            "TextArea must keep Available status on second IME composition"
        );
        advance_past_max_wait(&mut h.view);
        assert_eq!(
            h.entity.read_with(&h.view, |e, cx| e.spellcheck_status(cx)),
            available("en-US")
        );
        assert!(
            wavy_underlines(&mut h.view).is_empty(),
            "TextArea must hide existing wavy marks while composing"
        );
        assert!(
            !check_texts(&backend).iter().any(|t| t.contains("teh")),
            "TextArea must not check composing text before unmark_text"
        );
        assert_eq!(straight_underlines(&mut h.view).len(), 1);
        assert_eq!(straight_underlines(&mut h.view)[0].color, fg);
        assert_eq!(discovers(&backend), initial_discovers);

        let before = checks(&backend).len();
        h.update(|area, window, cx| area.unmark_text(window, cx));
        assert_eq!(
            h.entity.read_with(&h.view, |e, cx| e.spellcheck_status(cx)),
            available("en-US"),
            "TextArea must keep Available status immediately on unmark_text"
        );
        advance_for_check(&mut h.view);
        wait_for_checks_visual(&mut h.view, &backend, before + 1);
        wait_until_visual(
            &mut h.view,
            "TextArea both words underlined after unmark",
            |view| wavy_underlines(view).len() == 2,
        );
        assert_eq!(
            h.entity.read_with(&h.view, |e, cx| e.spellcheck_status(cx)),
            available("en-US")
        );
        assert_eq!(
            discovers(&backend),
            initial_discovers,
            "TextArea unmark_text must not trigger a fresh Discover"
        );
        assert!(straight_underlines(&mut h.view).is_empty());
        no_system_dictionary_call(&backend);
    }
}

#[gpui::test]
fn same_value_mode_setters_keep_wavy_underline_without_advancing_clock(cx: &mut TestAppContext) {
    // 1. TextInput: same-value set_read_only(false), set_disabled(false), set_masked(false).
    {
        let mut app = cx.new_app();
        let backend = english_typos();
        let mut h = FieldHarness::open(&mut app, backend.clone(), 320., None, |window, cx| {
            TextInput::new(window, cx).spellcheck(language("en-US"))
        });
        wait_until_visual(&mut h.view, "TextInput ready", |view| {
            h.entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
        });
        h.update(|input, _, cx| input.set_text("speling", cx));
        advance_for_check(&mut h.view);
        wait_for_checks_visual(&mut h.view, &backend, 1);
        wait_until_visual(&mut h.view, "TextInput initial wave", |view| {
            wavy_underlines(view).len() == 1
        });
        let baseline = wavy_underlines(&mut h.view);

        h.update(|input, _, cx| input.set_read_only(false, cx));
        h.draw();
        assert_eq!(
            wavy_underlines(&mut h.view),
            baseline,
            "TextInput::set_read_only(false) on an editable input must keep the wave without advancing the clock"
        );
        assert_eq!(
            h.entity.read_with(&h.view, |e, cx| e.spellcheck_status(cx)),
            available("en-US")
        );
        assert_eq!(checks(&backend).len(), 1);

        h.update(|input, _, cx| input.set_disabled(false, cx));
        h.draw();
        assert_eq!(
            wavy_underlines(&mut h.view),
            baseline,
            "TextInput::set_disabled(false) on an enabled input must keep the wave without advancing the clock"
        );
        assert_eq!(
            h.entity.read_with(&h.view, |e, cx| e.spellcheck_status(cx)),
            available("en-US")
        );
        assert_eq!(checks(&backend).len(), 1);

        h.update(|input, _, cx| input.set_masked(false, cx));
        h.draw();
        assert_eq!(
            wavy_underlines(&mut h.view),
            baseline,
            "TextInput::set_masked(false) on an unmasked input must keep the wave without advancing the clock"
        );
        assert_eq!(checks(&backend).len(), 1);
        no_system_dictionary_call(&backend);
    }

    // 2. TextArea: same-value set_read_only(false).
    {
        let mut app = cx.new_app();
        let backend = english_typos();
        let mut h = FieldHarness::open(&mut app, backend.clone(), 320., None, |window, cx| {
            TextArea::new(window, cx)
                .rows(3)
                .spellcheck(language("en-US"))
        });
        wait_until_visual(&mut h.view, "TextArea ready", |view| {
            h.entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
        });
        h.update(|area, _, cx| area.set_text("speling", cx));
        advance_for_check(&mut h.view);
        wait_for_checks_visual(&mut h.view, &backend, 1);
        wait_until_visual(&mut h.view, "TextArea initial wave", |view| {
            wavy_underlines(view).len() == 1
        });
        let baseline = wavy_underlines(&mut h.view);

        h.update(|area, _, cx| area.set_read_only(false, cx));
        h.draw();
        assert_eq!(
            wavy_underlines(&mut h.view),
            baseline,
            "TextArea::set_read_only(false) on an editable area must keep the wave without advancing the clock"
        );
        assert_eq!(
            h.entity.read_with(&h.view, |e, cx| e.spellcheck_status(cx)),
            available("en-US")
        );
        assert_eq!(checks(&backend).len(), 1);
        no_system_dictionary_call(&backend);
    }
}
