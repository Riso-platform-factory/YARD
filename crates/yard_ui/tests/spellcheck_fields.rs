#![cfg(feature = "dev")]
//! Field option (`.spellcheck(...)`), live `set_spellcheck`, per-field
//! `spellcheck_status`, turning off, and late-result dropping on `TextInput`,
//! `TextArea`, and `TextField` (#78 part B).
//!
//! Assumed API and seams are documented in `support/spellcheck_fields.rs`.

#[allow(dead_code)]
#[path = "support/spellcheck_fields.rs"]
mod support;

use gpui::{
    AppContext as _, Context, Entity, IntoElement, ParentElement, Render, Styled, TestAppContext,
    VisualTestContext, Window, div, px, size,
};
use support::*;
use yard_ui::{
    Spellcheck, SpellcheckBackend, SpellcheckStatus, SpellcheckUnavailable, TextArea, TextField,
    TextInput, v_flex,
};

fn english_and_vietnamese() -> SpellcheckBackend {
    let backend = memory(&["en-US", "vi-VN"]);
    backend.set_preferred_languages(&["en-US", "vi-VN"]);
    backend.misspell("en-US", "speling", &["spelling"]);
    backend.misspell("en-US", "teh", &["the"]);
    backend.misspell("vi-VN", "saitinh", &["sai"]);
    backend
}

#[gpui::test]
fn default_spellcheck_is_off_on_text_input_text_area_and_text_field(cx: &mut TestAppContext) {
    let backend = english_and_vietnamese();
    let _data = setup_env(cx, &backend, None);

    struct AllThree {
        input: Entity<TextInput>,
        area: Entity<TextArea>,
        field: Entity<TextField>,
    }

    impl Render for AllThree {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            v_flex()
                .w(px(360.))
                .child(self.input.clone())
                .child(self.area.clone())
                .child(self.field.clone())
        }
    }

    let window = cx.open_window(size(px(640.), px(480.)), |window, cx| AllThree {
        input: cx.new(|cx| TextInput::new(window, cx)),
        area: cx.new(|cx| TextArea::new(window, cx)),
        field: cx.new(|cx| TextField::new(window, cx).label("Name")),
    });
    let (input, area, field) = window
        .read_with(cx, |host, _| {
            (host.input.clone(), host.area.clone(), host.field.clone())
        })
        .unwrap();
    let mut view = VisualTestContext::from_window(window.into(), cx);
    draw_frame(&mut view);

    view.update(|_, cx| {
        assert_eq!(input.read(cx).spellcheck_status(cx), SpellcheckStatus::Off);
        assert_eq!(area.read(cx).spellcheck_status(cx), SpellcheckStatus::Off);
        assert_eq!(field.read(cx).spellcheck_status(cx), SpellcheckStatus::Off);
        input.update(cx, |e, cx| e.set_text("hello speling", cx));
        area.update(cx, |e, cx| e.set_text("hello speling", cx));
        field.update(cx, |e, cx| e.set_text("hello speling", cx));
    });

    advance_for_check(&mut view);
    settle_visual(&mut view);

    assert!(
        checks(&backend).is_empty(),
        "default Spellcheck::Off fields must not send checks: {:?}",
        checks(&backend)
    );
    assert!(
        wavy_underlines(&mut view).is_empty(),
        "default Spellcheck::Off fields must paint no wavy underlines"
    );
    no_system_dictionary_call(&backend);
}

#[gpui::test]
fn spellcheck_language_builder_and_live_set_spellcheck_on_all_three_fields(
    cx: &mut TestAppContext,
) {
    // 1. TextInput
    {
        let mut app = cx.new_app();
        let backend = english_and_vietnamese();
        let mut h = FieldHarness::open(&mut app, backend.clone(), 360., None, |window, cx| {
            TextInput::new(window, cx).spellcheck(language("en-US"))
        });

        wait_until_visual(&mut h.view, "TextInput en-US status", |view| {
            h.entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
        });

        h.update(|input, _, cx| input.set_text("good speling saitinh", cx));
        advance_for_check(&mut h.view);
        wait_for_checks_visual(&mut h.view, &backend, 1);
        wait_until_visual(&mut h.view, "TextInput wavy underline", |view| {
            wavy_underlines(view).len() == 1
        });
        assert_eq!(
            wavy_underlines(&mut h.view)[0].color,
            warning_color(&mut h.view)
        );

        // Turning it off live clears marks and status immediately.
        h.update(|input, _, cx| input.set_spellcheck(Spellcheck::Off, cx));
        h.draw();
        assert_eq!(
            h.entity.read_with(&h.view, |e, cx| e.spellcheck_status(cx)),
            SpellcheckStatus::Off
        );
        assert!(
            wavy_underlines(&mut h.view).is_empty(),
            "turning TextInput spellcheck Off must clear wavy underlines"
        );
        h.update(|input, _, cx| input.set_text("teh speling", cx));
        advance_for_check(&mut h.view);
        settle_visual(&mut h.view);
        assert_eq!(checks(&backend).len(), 1, "no checks while Off");

        // Switching to vi-VN live re-resolves and checks in Vietnamese.
        h.update(|input, _, cx| input.set_text("good speling saitinh", cx));
        h.update(|input, _, cx| input.set_spellcheck(language("vi-VN"), cx));
        wait_until_visual(&mut h.view, "TextInput vi-VN status", |view| {
            h.entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("vi-VN")
        });
        advance_for_check(&mut h.view);
        wait_for_checks_visual(&mut h.view, &backend, 2);
        assert_eq!(checks(&backend)[1].0, "vi-VN");
        wait_until_visual(&mut h.view, "TextInput vi-VN underline", |view| {
            wavy_underlines(view).len() == 1
        });
        no_system_dictionary_call(&backend);
    }

    // 2. TextArea
    {
        let mut app = cx.new_app();
        let backend = english_and_vietnamese();
        let mut h = FieldHarness::open(&mut app, backend.clone(), 360., None, |window, cx| {
            TextArea::new(window, cx)
                .rows(3)
                .spellcheck(language("en-US"))
        });

        wait_until_visual(&mut h.view, "TextArea en-US status", |view| {
            h.entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
        });

        h.update(|area, _, cx| area.set_text("good speling\nsaitinh", cx));
        advance_for_check(&mut h.view);
        wait_for_checks_visual(&mut h.view, &backend, 1);
        wait_until_visual(&mut h.view, "TextArea wavy underline", |view| {
            wavy_underlines(view).len() == 1
        });

        h.update(|area, _, cx| area.set_spellcheck(Spellcheck::Off, cx));
        h.draw();
        assert_eq!(
            h.entity.read_with(&h.view, |e, cx| e.spellcheck_status(cx)),
            SpellcheckStatus::Off
        );
        assert!(
            wavy_underlines(&mut h.view).is_empty(),
            "turning TextArea spellcheck Off must clear wavy underlines"
        );

        h.update(|area, _, cx| area.set_spellcheck(language("vi-VN"), cx));
        wait_until_visual(&mut h.view, "TextArea vi-VN status", |view| {
            h.entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("vi-VN")
        });
        advance_for_check(&mut h.view);
        wait_for_checks_visual(&mut h.view, &backend, 2);
        assert_eq!(checks(&backend)[1].0, "vi-VN");
        wait_until_visual(&mut h.view, "TextArea vi-VN underline", |view| {
            wavy_underlines(view).len() == 1
        });
        no_system_dictionary_call(&backend);
    }

    // 3. TextField
    {
        let mut app = cx.new_app();
        let backend = english_and_vietnamese();
        let mut h = FieldHarness::open(&mut app, backend.clone(), 360., None, |window, cx| {
            TextField::new(window, cx)
                .label("Notes")
                .spellcheck(language("en-US"))
        });

        wait_until_visual(&mut h.view, "TextField en-US status", |view| {
            h.entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
        });

        h.update(|field, _, cx| field.set_text("good speling saitinh", cx));
        advance_for_check(&mut h.view);
        wait_for_checks_visual(&mut h.view, &backend, 1);
        wait_until_visual(&mut h.view, "TextField wavy underline", |view| {
            wavy_underlines(view).len() == 1
        });
        assert_eq!(
            wavy_underlines(&mut h.view)[0].color,
            warning_color(&mut h.view)
        );

        h.update(|field, _, cx| field.set_spellcheck(Spellcheck::Off, cx));
        h.draw();
        assert_eq!(
            h.entity.read_with(&h.view, |e, cx| e.spellcheck_status(cx)),
            SpellcheckStatus::Off
        );
        assert!(
            wavy_underlines(&mut h.view).is_empty(),
            "turning TextField spellcheck Off must clear wavy underlines"
        );

        h.update(|field, _, cx| field.set_spellcheck(language("vi-VN"), cx));
        wait_until_visual(&mut h.view, "TextField vi-VN status", |view| {
            h.entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("vi-VN")
        });
        advance_for_check(&mut h.view);
        wait_for_checks_visual(&mut h.view, &backend, 2);
        assert_eq!(checks(&backend)[1].0, "vi-VN");
        wait_until_visual(&mut h.view, "TextField vi-VN underline", |view| {
            wavy_underlines(view).len() == 1
        });
        no_system_dictionary_call(&backend);
    }
}

#[gpui::test]
fn spellcheck_app_language_follows_app_locale_live_on_all_three_fields(cx: &mut TestAppContext) {
    let backend = english_and_vietnamese();
    let _data = setup_env(cx, &backend, None);

    struct AllThree {
        input: Entity<TextInput>,
        area: Entity<TextArea>,
        field: Entity<TextField>,
    }

    impl Render for AllThree {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            v_flex()
                .w(px(360.))
                .child(self.input.clone())
                .child(self.area.clone())
                .child(self.field.clone())
        }
    }

    let window = cx.open_window(size(px(640.), px(480.)), |window, cx| AllThree {
        input: cx.new(|cx| TextInput::new(window, cx).spellcheck(Spellcheck::AppLanguage)),
        area: cx.new(|cx| TextArea::new(window, cx).spellcheck(Spellcheck::AppLanguage)),
        field: cx.new(|cx| {
            TextField::new(window, cx)
                .label("Title")
                .spellcheck(Spellcheck::AppLanguage)
        }),
    });
    let (input, area, field) = window
        .read_with(cx, |host, _| {
            (host.input.clone(), host.area.clone(), host.field.clone())
        })
        .unwrap();
    let mut view = VisualTestContext::from_window(window.into(), cx);
    draw_frame(&mut view);

    // Initial app locale is "en" -> resolves to "en-US".
    wait_until_visual(&mut view, "all three fields resolve en-US", |view| {
        view.read(|cx| {
            input.read(cx).spellcheck_status(cx) == available("en-US")
                && area.read(cx).spellcheck_status(cx) == available("en-US")
                && field.read(cx).spellcheck_status(cx) == available("en-US")
        })
    });

    view.update(|_, cx| {
        input.update(cx, |e, cx| e.set_text("speling saitinh", cx));
        area.update(cx, |e, cx| e.set_text("speling saitinh", cx));
        field.update(cx, |e, cx| e.set_text("speling saitinh", cx));
    });
    advance_for_check(&mut view);
    wait_for_checks_visual(&mut view, &backend, 3);
    wait_until_visual(&mut view, "three en-US underlines", |view| {
        wavy_underlines(view).len() == 3
    });

    // Switch app locale to "vi" -> resolves to "vi-VN" and re-checks.
    set_app_locale(&mut view, "vi");
    wait_until_visual(&mut view, "all three fields resolve vi-VN", |view| {
        view.read(|cx| {
            input.read(cx).spellcheck_status(cx) == available("vi-VN")
                && area.read(cx).spellcheck_status(cx) == available("vi-VN")
                && field.read(cx).spellcheck_status(cx) == available("vi-VN")
        })
    });
    advance_for_check(&mut view);
    wait_for_checks_visual(&mut view, &backend, 6);
    assert!(
        checks(&backend)[3..]
            .iter()
            .all(|(lang, _)| lang == "vi-VN"),
        "all three fields must re-check in vi-VN: {:?}",
        checks(&backend)
    );
    wait_until_visual(&mut view, "three vi-VN underlines", |view| {
        wavy_underlines(view).len() == 3
    });

    // Switch app locale to "fr" (not installed) -> Unavailable { NoLanguage } and marks cleared.
    set_app_locale(&mut view, "fr");
    wait_until_visual(&mut view, "all three fields unavailable for fr", |view| {
        view.read(|cx| {
            let expected = unavailable(SpellcheckUnavailable::NoLanguage);
            input.read(cx).spellcheck_status(cx) == expected
                && area.read(cx).spellcheck_status(cx) == expected
                && field.read(cx).spellcheck_status(cx) == expected
        })
    });
    draw_frame(&mut view);
    assert!(
        wavy_underlines(&mut view).is_empty(),
        "switching to an unavailable app language must clear all wavy underlines"
    );
    no_system_dictionary_call(&backend);
}

#[gpui::test]
fn status_is_independent_per_field_and_stable_across_later_check_failures(cx: &mut TestAppContext) {
    let backend = memory(&["en-US"]);
    backend.misspell("en-US", "speling", &["spelling"]);
    backend.misspell("en-US", "teh", &["the"]);
    let _data = setup_env(cx, &backend, None);

    struct Multi {
        english: Entity<TextInput>,
        vietnamese: Entity<TextArea>,
        off: Entity<TextField>,
    }

    impl Render for Multi {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            v_flex()
                .w(px(360.))
                .child(div().child(self.english.clone()))
                .child(div().child(self.vietnamese.clone()))
                .child(div().child(self.off.clone()))
        }
    }

    let window = cx.open_window(size(px(640.), px(480.)), |window, cx| Multi {
        english: cx.new(|cx| TextInput::new(window, cx).spellcheck(language("en-US"))),
        vietnamese: cx.new(|cx| TextArea::new(window, cx).spellcheck(language("vi-VN"))),
        off: cx.new(|cx| {
            TextField::new(window, cx)
                .label("Plain")
                .spellcheck(Spellcheck::Off)
        }),
    });
    let (english, vietnamese, off) = window
        .read_with(cx, |host, _| {
            (
                host.english.clone(),
                host.vietnamese.clone(),
                host.off.clone(),
            )
        })
        .unwrap();
    let mut view = VisualTestContext::from_window(window.into(), cx);
    draw_frame(&mut view);

    wait_until_visual(&mut view, "independent statuses", |view| {
        view.read(|cx| {
            english.read(cx).spellcheck_status(cx) == available("en-US")
                && vietnamese.read(cx).spellcheck_status(cx)
                    == unavailable(SpellcheckUnavailable::NoLanguage)
                && off.read(cx).spellcheck_status(cx) == SpellcheckStatus::Off
        })
    });

    // Establish an underline on the English field, then fail the next check.
    view.update(|_, cx| {
        english.update(cx, |e, cx| e.set_text("a speling", cx));
        vietnamese.update(cx, |e, cx| e.set_text("a speling", cx));
        off.update(cx, |e, cx| e.set_text("a speling", cx));
    });
    advance_for_check(&mut view);
    wait_for_checks_visual(&mut view, &backend, 1);
    wait_until_visual(&mut view, "English field underline", |view| {
        wavy_underlines(view).len() == 1
    });

    backend.fail_next_check();
    view.update(|_, cx| english.update(cx, |e, cx| e.set_text("a teh", cx)));
    advance_for_check(&mut view);
    wait_for_checks_visual(&mut view, &backend, 2);
    settle_visual(&mut view);

    assert_eq!(
        english.read_with(&view, |e, cx| e.spellcheck_status(cx)),
        available("en-US"),
        "a failed check after resolution must keep Available status"
    );
    assert!(
        wavy_underlines(&mut view).is_empty(),
        "a failed check must leave no wavy underlines for that text"
    );
    no_system_dictionary_call(&backend);
}

#[gpui::test]
fn edits_drop_late_results_and_paint_no_stale_underline_in_text_input_and_text_area(
    cx: &mut TestAppContext,
) {
    // 1. TextInput
    {
        let mut app = cx.new_app();
        let backend = memory(&["en-US"]);
        backend.set_manual(true);
        let mut h = FieldHarness::open(&mut app, backend.clone(), 360., None, |window, cx| {
            TextInput::new(window, cx).spellcheck(language("en-US"))
        });

        wait_until_visual(&mut h.view, "TextInput en-US ready", |view| {
            h.entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
        });

        h.update(|input, _, cx| input.set_text("hello speling", cx));
        advance_for_check(&mut h.view);
        let stale = take_pending_visual(&mut h.view, &backend);
        assert_eq!(stale.text(), "hello speling");

        // Edit to same-length clean text before the stale check replies.
        h.update(|input, _, cx| input.set_text("hello fixed!!", cx));
        h.draw();
        stale.reply_utf16(std::iter::once(6..13).collect());
        settle_visual(&mut h.view);

        assert!(
            wavy_underlines(&mut h.view).is_empty(),
            "stale TextInput result after edit must be dropped with no underline painted"
        );

        // Let the fresh check finish cleanly.
        advance_for_check(&mut h.view);
        let fresh = take_pending_visual(&mut h.view, &backend);
        assert_eq!(fresh.text(), "hello fixed!!");
        fresh.reply_utf16(Vec::new());
        settle_visual(&mut h.view);
        assert!(wavy_underlines(&mut h.view).is_empty());
    }

    // 2. TextArea
    {
        let mut app = cx.new_app();
        let backend = memory(&["en-US"]);
        backend.set_manual(true);
        let mut h = FieldHarness::open(&mut app, backend.clone(), 360., None, |window, cx| {
            TextArea::new(window, cx)
                .rows(3)
                .spellcheck(language("en-US"))
        });

        wait_until_visual(&mut h.view, "TextArea en-US ready", |view| {
            h.entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
        });

        h.update(|area, _, cx| area.set_text("hello speling", cx));
        advance_for_check(&mut h.view);
        let stale = take_pending_visual(&mut h.view, &backend);
        assert_eq!(stale.text(), "hello speling");

        // Edit before the stale check replies.
        h.update(|area, _, cx| area.set_text("hello fixed!!", cx));
        h.draw();
        stale.reply_utf16(std::iter::once(6..13).collect());
        settle_visual(&mut h.view);

        assert!(
            wavy_underlines(&mut h.view).is_empty(),
            "stale TextArea result after edit must be dropped with no underline painted"
        );

        advance_for_check(&mut h.view);
        let fresh = take_pending_visual(&mut h.view, &backend);
        assert_eq!(fresh.text(), "hello fixed!!");
        fresh.reply_utf16(Vec::new());
        settle_visual(&mut h.view);
        assert!(wavy_underlines(&mut h.view).is_empty());
    }
}

#[gpui::test]
fn turning_spellcheck_off_while_check_is_in_flight_drops_late_result(cx: &mut TestAppContext) {
    // 1. TextInput
    {
        let mut app = cx.new_app();
        let backend = memory(&["en-US"]);
        backend.set_manual(true);
        let mut h = FieldHarness::open(&mut app, backend.clone(), 360., None, |window, cx| {
            TextInput::new(window, cx).spellcheck(language("en-US"))
        });
        wait_until_visual(&mut h.view, "TextInput ready", |view| {
            h.entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
        });

        h.update(|input, _, cx| input.set_text("hello speling", cx));
        advance_for_check(&mut h.view);
        let in_flight = take_pending_visual(&mut h.view, &backend);

        h.update(|input, _, cx| input.set_spellcheck(Spellcheck::Off, cx));
        in_flight.reply_utf16(std::iter::once(6..13).collect());
        settle_visual(&mut h.view);

        assert_eq!(
            h.entity.read_with(&h.view, |e, cx| e.spellcheck_status(cx)),
            SpellcheckStatus::Off
        );
        assert!(
            wavy_underlines(&mut h.view).is_empty(),
            "late result after TextInput spellcheck Off must paint no underline"
        );
    }

    // 2. TextArea
    {
        let mut app = cx.new_app();
        let backend = memory(&["en-US"]);
        backend.set_manual(true);
        let mut h = FieldHarness::open(&mut app, backend.clone(), 360., None, |window, cx| {
            TextArea::new(window, cx)
                .rows(3)
                .spellcheck(language("en-US"))
        });
        wait_until_visual(&mut h.view, "TextArea ready", |view| {
            h.entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
        });

        h.update(|area, _, cx| area.set_text("hello speling", cx));
        advance_for_check(&mut h.view);
        let in_flight = take_pending_visual(&mut h.view, &backend);

        h.update(|area, _, cx| area.set_spellcheck(Spellcheck::Off, cx));
        in_flight.reply_utf16(std::iter::once(6..13).collect());
        settle_visual(&mut h.view);

        assert_eq!(
            h.entity.read_with(&h.view, |e, cx| e.spellcheck_status(cx)),
            SpellcheckStatus::Off
        );
        assert!(
            wavy_underlines(&mut h.view).is_empty(),
            "late result after TextArea spellcheck Off must paint no underline"
        );
    }
}
