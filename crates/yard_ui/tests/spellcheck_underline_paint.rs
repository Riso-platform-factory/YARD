#![cfg(feature = "dev")]
//! Paint-level wavy underline, theme warning color, horizontal/vertical
//! scrolling, clipping, wrapping, visible-only checking, and shaping
//! invariance tests for `TextInput`, `TextArea`, and `TextField` (#78 part B).
//!
//! Assumed API and seams are documented in `support/spellcheck_fields.rs`.

#[allow(dead_code)]
#[path = "support/spellcheck_fields.rs"]
mod support;

use gpui::{
    AppContext as _, Context, Entity, EntityInputHandler as _, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Render, ScrollDelta, ScrollEvent, Styled as _,
    TestAppContext, VisualTestContext, Window, div, point, px, size,
};
use std::sync::Arc;
use support::*;
use yard_ui::{Space, Spellcheck, SpellcheckBackend, TextArea, TextField, TextInput, v_flex};

fn english_typos() -> SpellcheckBackend {
    let backend = memory(&["en-US"]);
    backend.misspell("en-US", "speling", &["spelling"]);
    backend.misspell("en-US", "teh", &["the"]);
    backend.misspell("en-US", "toptypo", &["top"]);
    backend.misspell("en-US", "bottomtypo", &["bottom"]);
    backend.misspell("en-US", "supercalifragilisticexpialidocious", &["super"]);
    backend.misspell("en-US", "clippedtypo", &["clipped"]);
    backend
}

#[gpui::test]
fn wavy_underline_uses_theme_warning_color_in_dark_and_light_under_exact_misspelled_words(
    cx: &mut TestAppContext,
) {
    let text = "good speling middle teh end";
    let speling = utf16_range(text, word_byte_range(text, "speling"));
    let teh = utf16_range(text, word_byte_range(text, "teh"));
    let mut theme_warnings = Vec::new();

    for (mode, expected_theme) in [("dark", "One Dark"), ("light", "One Light")] {
        // 1. TextInput
        {
            let mut app = cx.new_app();
            let backend = english_typos();
            let mut h =
                FieldHarness::open(&mut app, backend.clone(), 420., Some(mode), |window, cx| {
                    TextInput::new(window, cx).spellcheck(language("en-US"))
                });
            h.view
                .read(|cx| assert_eq!(yard_ui::active_theme(cx), expected_theme));
            let warning = warning_color(&mut h.view);
            theme_warnings.push(warning);

            wait_until_visual(&mut h.view, "TextInput ready", |view| {
                h.entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
            });
            h.update(|input, _, cx| input.set_text(text, cx));
            advance_for_check(&mut h.view);
            wait_for_checks_visual(&mut h.view, &backend, 1);
            wait_until_visual(&mut h.view, "TextInput two wavy underlines", |view| {
                wavy_underlines(view).len() == 2
            });

            let clip = h.editor_bounds();
            let speling_bounds = h
                .update(|input, window, cx| {
                    input.bounds_for_range(speling.clone(), clip, window, cx)
                })
                .expect("bounds for speling");
            let teh_bounds = h
                .update(|input, window, cx| input.bounds_for_range(teh.clone(), clip, window, cx))
                .expect("bounds for teh");

            let mut wavy = wavy_underlines(&mut h.view);
            wavy.sort_by(|a, b| a.bounds.left().partial_cmp(&b.bounds.left()).unwrap());
            assert_eq!(
                wavy.len(),
                2,
                "{mode}: expected underlines under speling and teh only"
            );
            assert_wavy_matches_bounds(
                &wavy[0],
                speling_bounds,
                clip,
                warning,
                "TextInput speling",
            );
            assert_wavy_matches_bounds(&wavy[1], teh_bounds, clip, warning, "TextInput teh");
            assert!(
                straight_underlines(&mut h.view).is_empty(),
                "{mode}: TextInput without IME must paint no straight underlines"
            );
        }

        // 2. TextField
        {
            let mut app = cx.new_app();
            let backend = english_typos();
            let mut h =
                FieldHarness::open(&mut app, backend.clone(), 420., Some(mode), |window, cx| {
                    TextField::new(window, cx)
                        .label("Summary")
                        .spellcheck(language("en-US"))
                });
            let warning = warning_color(&mut h.view);

            wait_until_visual(&mut h.view, "TextField ready", |view| {
                h.entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
            });
            h.update(|field, _, cx| field.set_text(text, cx));
            advance_for_check(&mut h.view);
            wait_for_checks_visual(&mut h.view, &backend, 1);
            wait_until_visual(&mut h.view, "TextField two wavy underlines", |view| {
                wavy_underlines(view).len() == 2
            });

            let field_box = h
                .view
                .debug_bounds("text-field-box")
                .expect("text-field-box bounds");
            let inner = h
                .entity
                .read_with(&h.view, |field, _| field.input().clone());
            let speling_width = h
                .view
                .update(|window, cx| {
                    inner.update(cx, |input, cx| {
                        input.bounds_for_range(speling.clone(), field_box, window, cx)
                    })
                })
                .expect("speling bounds")
                .size
                .width;
            let teh_width = h
                .view
                .update(|window, cx| {
                    inner.update(cx, |input, cx| {
                        input.bounds_for_range(teh.clone(), field_box, window, cx)
                    })
                })
                .expect("teh bounds")
                .size
                .width;

            let mut wavy = wavy_underlines(&mut h.view);
            wavy.sort_by(|a, b| a.bounds.left().partial_cmp(&b.bounds.left()).unwrap());
            assert_eq!(
                wavy.len(),
                2,
                "{mode}: TextField must underline speling and teh only"
            );
            for (underline, expected_width, label) in [
                (&wavy[0], speling_width, "TextField speling"),
                (&wavy[1], teh_width, "TextField teh"),
            ] {
                assert!(underline.wavy, "{label}: wavy");
                assert_eq!(underline.color, warning, "{label}: theme warning color");
                assert!(
                    (underline.bounds.size.width - expected_width).abs() <= px(2.),
                    "{label}: width {:?} should match word width {:?}",
                    underline.bounds.size.width,
                    expected_width
                );
                assert!(
                    field_box
                        .dilate(px(1.))
                        .contains(&underline.bounds.center()),
                    "{label}: underline {:?} must lie inside text-field-box {:?}",
                    underline.bounds,
                    field_box
                );
            }
            assert!(
                wavy[0].bounds.right() < wavy[1].bounds.left(),
                "{mode}: speling and teh underlines must be separated by 'middle'"
            );
        }

        // 3. TextArea
        {
            let mut app = cx.new_app();
            let backend = english_typos();
            let mut h =
                FieldHarness::open(&mut app, backend.clone(), 420., Some(mode), |window, cx| {
                    TextArea::new(window, cx)
                        .rows(3)
                        .spellcheck(language("en-US"))
                });
            let warning = warning_color(&mut h.view);

            wait_until_visual(&mut h.view, "TextArea ready", |view| {
                h.entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
            });
            h.update(|area, _, cx| area.set_text(text, cx));
            advance_for_check(&mut h.view);
            wait_for_checks_visual(&mut h.view, &backend, 1);
            wait_until_visual(&mut h.view, "TextArea two wavy underlines", |view| {
                wavy_underlines(view).len() == 2
            });

            let viewport = h
                .view
                .debug_bounds("yard-text-area-viewport")
                .expect("TextArea viewport");
            let speling_bounds = h
                .update(|area, window, cx| {
                    area.bounds_for_range(speling.clone(), viewport, window, cx)
                })
                .expect("TextArea speling bounds");
            let teh_bounds = h
                .update(|area, window, cx| area.bounds_for_range(teh.clone(), viewport, window, cx))
                .expect("TextArea teh bounds");

            let mut wavy = wavy_underlines(&mut h.view);
            wavy.sort_by(|a, b| a.bounds.left().partial_cmp(&b.bounds.left()).unwrap());
            assert_eq!(
                wavy.len(),
                2,
                "{mode}: TextArea must underline speling and teh only"
            );
            assert_wavy_matches_bounds(
                &wavy[0],
                speling_bounds,
                viewport,
                warning,
                "TextArea speling",
            );
            assert_wavy_matches_bounds(&wavy[1], teh_bounds, viewport, warning, "TextArea teh");
        }
    }

    assert_ne!(
        theme_warnings[0], theme_warnings[1],
        "One Dark and One Light must paint distinct theme warning colors"
    );
}

#[gpui::test]
fn text_input_horizontal_scroll_clips_underline_and_checks_only_visible_text(
    cx: &mut TestAppContext,
) {
    let backend = english_typos();
    let mut h = FieldHarness::open(cx, backend.clone(), 120., None, |window, cx| {
        TextInput::new(window, cx).spellcheck(language("en-US"))
    });
    let warning = warning_color(&mut h.view);

    wait_until_visual(&mut h.view, "TextInput ready", |view| {
        h.entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
    });

    // Long single line with a misspelled word at each far end (> 350 bytes apart).
    let filler = "okword ".repeat(50);
    let long = format!("speling {filler}teh");
    let speling_utf16 = utf16_range(&long, word_byte_range(&long, "speling"));
    let teh_utf16 = utf16_range(&long, word_byte_range(&long, "teh"));
    let end_utf16 = long.encode_utf16().count();

    // Put caret at start so scroll = 0 and only the left side is visible.
    h.update(|input, window, cx| {
        input.set_text(&long, cx);
        input.set_selected_text_range(0..0, window, cx);
    });
    h.draw();

    let clip = h.editor_bounds();
    let speling_bounds = h
        .update(|input, window, cx| input.bounds_for_range(speling_utf16.clone(), clip, window, cx))
        .unwrap();
    let teh_bounds_at_start = h
        .update(|input, window, cx| input.bounds_for_range(teh_utf16.clone(), clip, window, cx))
        .unwrap();
    assert!(
        speling_bounds.left() >= clip.left() && speling_bounds.right() <= clip.right(),
        "speling must be visible at scroll=0: {speling_bounds:?} vs {clip:?}"
    );
    assert!(
        teh_bounds_at_start.left() > clip.right(),
        "teh must be off-screen to the right at scroll=0: {teh_bounds_at_start:?} vs {clip:?}"
    );

    advance_for_check(&mut h.view);
    wait_for_checks_visual(&mut h.view, &backend, 1);
    let first_sent = &check_texts(&backend)[0];
    assert!(
        first_sent.contains("speling"),
        "visible left typo must be sent for checking: {first_sent:?}"
    );
    assert!(
        !first_sent.contains("teh"),
        "off-screen right typo must NOT be sent to the checker: {first_sent:?}"
    );

    wait_until_visual(&mut h.view, "left typo underline", |view| {
        wavy_underlines(view).len() == 1
    });
    let wavy_left = wavy_underlines(&mut h.view);
    assert_wavy_matches_bounds(
        &wavy_left[0],
        speling_bounds,
        clip,
        warning,
        "left visible speling",
    );

    // Scroll to the far right by moving caret to the end.
    h.update(|input, window, cx| input.set_selected_text_range(end_utf16..end_utf16, window, cx));
    h.draw();

    let speling_bounds_at_end = h
        .update(|input, window, cx| input.bounds_for_range(speling_utf16.clone(), clip, window, cx))
        .unwrap();
    let teh_bounds_at_end = h
        .update(|input, window, cx| input.bounds_for_range(teh_utf16.clone(), clip, window, cx))
        .unwrap();
    assert!(
        speling_bounds_at_end.right() < clip.left(),
        "speling must be scrolled off-screen to the left: {speling_bounds_at_end:?} vs {clip:?}"
    );
    assert!(
        teh_bounds_at_end.left() >= clip.left() && teh_bounds_at_end.right() <= clip.right(),
        "teh must be visible after scrolling to end: {teh_bounds_at_end:?} vs {clip:?}"
    );

    advance_for_check(&mut h.view);
    wait_for_checks_visual(&mut h.view, &backend, 2);
    let second_sent = &check_texts(&backend)[1];
    assert!(
        second_sent.contains("teh"),
        "visible right typo must be sent after scroll: {second_sent:?}"
    );
    assert!(
        !second_sent.contains("speling"),
        "off-screen left typo must NOT be sent after scroll: {second_sent:?}"
    );

    wait_until_visual(&mut h.view, "right typo underline", |view| {
        let underlines = wavy_underlines(view);
        underlines.len() == 1
            && (underlines[0].bounds.left() - teh_bounds_at_end.left()).abs() <= px(2.)
    });
    let wavy_right = wavy_underlines(&mut h.view);
    assert_wavy_matches_bounds(
        &wavy_right[0],
        teh_bounds_at_end,
        clip,
        warning,
        "right visible teh",
    );

    // Partially clipped word at the right viewport edge: underline stays clipped by content_mask.
    let mut prefix = String::from("ok ");
    let clipped_text = loop {
        let candidate = format!("{prefix} clippedtypo tail");
        let range = utf16_range(&candidate, word_byte_range(&candidate, "clippedtypo"));
        h.update(|input, window, cx| {
            input.set_text(&candidate, cx);
            input.set_selected_text_range(0..0, window, cx);
        });
        h.draw();
        let word = h
            .update(|input, window, cx| input.bounds_for_range(range, clip, window, cx))
            .unwrap();
        if word.left() < clip.right() && word.right() > clip.right() {
            break candidate;
        }
        assert!(
            prefix.len() < 40,
            "could not position word across right clip edge"
        );
        prefix.push('a');
    };
    let clipped_range = utf16_range(&clipped_text, word_byte_range(&clipped_text, "clippedtypo"));
    let clipped_word_bounds = h
        .update(|input, window, cx| input.bounds_for_range(clipped_range, clip, window, cx))
        .unwrap();
    assert!(
        clipped_word_bounds.left() < clip.right() && clipped_word_bounds.right() > clip.right()
    );

    let before = checks(&backend).len();
    advance_for_check(&mut h.view);
    wait_for_checks_visual(&mut h.view, &backend, before + 1);
    wait_until_visual(&mut h.view, "clipped typo underline", |view| {
        wavy_underlines(view).len() == 1
    });
    let clipped = &wavy_underlines(&mut h.view)[0];
    assert!(clipped.wavy);
    assert_eq!(clipped.color, warning);
    assert!(
        clipped.content_mask.right() <= clip.right() + px(1.),
        "partially visible underline must be clipped to TextInput right edge: mask={:?} clip={:?}",
        clipped.content_mask,
        clip
    );
    assert!(
        clipped.visible_bounds().right() <= clip.right() + px(1.),
        "clipped underline visible rect must not extend past viewport: {:?}",
        clipped.visible_bounds()
    );
    no_system_dictionary_call(&backend);
}

#[gpui::test]
fn text_area_wraps_misspelled_word_across_lines_with_wavy_underline_on_each_wrapped_row(
    cx: &mut TestAppContext,
) {
    let backend = english_typos();
    let mut h = FieldHarness::open(cx, backend.clone(), 90., None, |window, cx| {
        TextArea::new(window, cx)
            .rows(6)
            .spellcheck(language("en-US"))
    });
    let warning = warning_color(&mut h.view);

    wait_until_visual(&mut h.view, "TextArea ready", |view| {
        h.entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
    });

    // 1. Single long misspelled word wrapping across multiple visual rows.
    let word = "supercalifragilisticexpialidocious";
    h.update(|area, _, cx| area.set_text(word, cx));
    h.draw();

    let rows = h.entity.read_with(&h.view, |area, _| area.visual_rows());
    assert!(
        rows.len() >= 2,
        "expected long misspelled word to wrap across at least 2 rows, got {rows:?}"
    );
    let viewport = h
        .view
        .debug_bounds("yard-text-area-viewport")
        .expect("TextArea viewport");
    let expected_fragments = h.update(|area, window, cx| {
        area.selection_bounds_for_range(0..word.encode_utf16().count(), viewport, window, cx)
    });
    assert!(
        expected_fragments.len() >= 2,
        "expected >= 2 visual fragments for wrapped word, got {expected_fragments:?}"
    );

    advance_for_check(&mut h.view);
    wait_for_checks_visual(&mut h.view, &backend, 1);
    wait_until_visual(&mut h.view, "wrapped wavy underlines", |view| {
        wavy_underlines(view).len() == expected_fragments.len()
    });

    let mut wavy = wavy_underlines(&mut h.view);
    wavy.sort_by(|a, b| a.bounds.top().partial_cmp(&b.bounds.top()).unwrap());
    assert_eq!(wavy.len(), expected_fragments.len());
    for (index, (underline, fragment)) in wavy.iter().zip(&expected_fragments).enumerate() {
        assert_wavy_matches_bounds(
            underline,
            *fragment,
            viewport,
            warning,
            &format!("wrapped row {index}"),
        );
    }

    // 2. Wrapped paragraph with misspelled words on distinct rows and clean words between them.
    let paragraph = "speling alpha beta gamma delta teh";
    h.update(|area, _, cx| area.set_text(paragraph, cx));
    h.draw();
    let speling_frags = h.update(|area, window, cx| {
        area.selection_bounds_for_range(
            utf16_range(paragraph, word_byte_range(paragraph, "speling")),
            viewport,
            window,
            cx,
        )
    });
    let teh_frags = h.update(|area, window, cx| {
        area.selection_bounds_for_range(
            utf16_range(paragraph, word_byte_range(paragraph, "teh")),
            viewport,
            window,
            cx,
        )
    });
    assert!(
        speling_frags[0].top() < teh_frags[0].top(),
        "speling and teh should wrap onto different rows: {speling_frags:?} vs {teh_frags:?}"
    );

    let expected_total = speling_frags.len() + teh_frags.len();
    advance_for_check(&mut h.view);
    wait_for_checks_visual(&mut h.view, &backend, 2);
    wait_until_visual(&mut h.view, "paragraph wavy underlines", |view| {
        wavy_underlines(view).len() == expected_total
    });
    let mut wavy = wavy_underlines(&mut h.view);
    wavy.sort_by(|a, b| {
        a.bounds
            .top()
            .partial_cmp(&b.bounds.top())
            .unwrap()
            .then_with(|| a.bounds.left().partial_cmp(&b.bounds.left()).unwrap())
    });
    let expected: Vec<_> = speling_frags.into_iter().chain(teh_frags).collect();
    for (underline, fragment) in wavy.iter().zip(&expected) {
        assert_wavy_matches_bounds(
            underline,
            *fragment,
            viewport,
            warning,
            "wrapped paragraph word",
        );
    }
    no_system_dictionary_call(&backend);
}

#[gpui::test]
fn text_area_vertical_scroll_checks_only_visible_lines_and_paints_only_visible_underlines(
    cx: &mut TestAppContext,
) {
    let backend = english_typos();
    let mut h = FieldHarness::open(cx, backend.clone(), 280., None, |window, cx| {
        TextArea::new(window, cx)
            .rows(3)
            .spellcheck(language("en-US"))
    });
    let warning = warning_color(&mut h.view);

    wait_until_visual(&mut h.view, "TextArea ready", |view| {
        h.entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
    });

    let mut doc = String::from("toptypo line zero\n");
    for i in 1..59 {
        doc.push_str(&format!("clean filler line {i}\n"));
    }
    doc.push_str("bottomtypo line last");

    h.update(|area, _, cx| area.set_text(&doc, cx));
    h.draw();

    let viewport = h
        .view
        .debug_bounds("yard-text-area-viewport")
        .expect("TextArea viewport");

    // At scroll top: only top lines are sent and only `toptypo` is underlined.
    advance_for_check(&mut h.view);
    wait_for_checks_visual(&mut h.view, &backend, 1);
    let top_sent = &check_texts(&backend)[0];
    assert!(
        top_sent.contains("toptypo"),
        "visible top line must be sent: {top_sent:?}"
    );
    assert!(
        !top_sent.contains("bottomtypo"),
        "off-screen bottom line must NOT be sent: {top_sent:?}"
    );
    assert!(
        top_sent.lines().count() <= 8,
        "only visible lines (plus word boundary context) should be checked, got {} lines",
        top_sent.lines().count()
    );

    wait_until_visual(&mut h.view, "toptypo underline", |view| {
        wavy_underlines(view).len() == 1
    });
    let top_bounds = h
        .update(|area, window, cx| {
            area.bounds_for_range(
                utf16_range(&doc, word_byte_range(&doc, "toptypo")),
                viewport,
                window,
                cx,
            )
        })
        .unwrap();
    assert_wavy_matches_bounds(
        &wavy_underlines(&mut h.view)[0],
        top_bounds,
        viewport,
        warning,
        "visible toptypo",
    );

    // Scroll to the very bottom.
    h.view.simulate_event(ScrollEvent {
        position: viewport.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-1_000_000.))),
        ..ScrollEvent::default()
    });
    h.draw();
    assert!(
        h.entity.read_with(&h.view, |area, _| area.scroll_y()) > px(0.),
        "TextArea must have scrolled vertically"
    );

    advance_for_check(&mut h.view);
    wait_for_checks_visual(&mut h.view, &backend, 2);
    let bottom_sent = &check_texts(&backend)[1];
    assert!(
        bottom_sent.contains("bottomtypo"),
        "visible bottom line must be sent after scroll: {bottom_sent:?}"
    );
    assert!(
        !bottom_sent.contains("toptypo"),
        "off-screen top line must NOT be sent after scrolling to bottom: {bottom_sent:?}"
    );

    let bottom_bounds = h
        .update(|area, window, cx| {
            area.bounds_for_range(
                utf16_range(&doc, word_byte_range(&doc, "bottomtypo")),
                viewport,
                window,
                cx,
            )
        })
        .unwrap();
    wait_until_visual(&mut h.view, "bottomtypo underline", |view| {
        let wavy = wavy_underlines(view);
        wavy.len() == 1
            && (wavy[0].bounds.top() - bottom_bounds.top()).abs() <= bottom_bounds.size.height
    });
    assert_wavy_matches_bounds(
        &wavy_underlines(&mut h.view)[0],
        bottom_bounds,
        viewport,
        warning,
        "visible bottomtypo",
    );

    // Scroll to the middle where neither typo is visible -> zero wavy underlines painted.
    let line_height = bottom_bounds.size.height;
    h.view.simulate_event(ScrollEvent {
        position: viewport.center(),
        delta: ScrollDelta::Pixels(point(px(0.), line_height * 25.)),
        ..ScrollEvent::default()
    });
    h.draw();
    advance_for_check(&mut h.view);
    settle_visual(&mut h.view);
    assert!(
        wavy_underlines(&mut h.view).is_empty(),
        "when scrolled to clean middle lines, zero wavy underlines may be painted"
    );
    no_system_dictionary_call(&backend);
}

#[gpui::test]
fn text_shaping_is_unchanged_with_and_without_spelling_in_text_input_and_text_area(
    cx: &mut TestAppContext,
) {
    // 1. TextInput: identical TextRun splits and glyph bounds with and without spelling.
    {
        let recorder = RecordingTextSystem::new();
        let mut headless = TestAppContext::build_with_text_system(
            cx.dispatcher.clone(),
            None,
            Arc::new(recorder.clone()),
        );
        let backend = english_typos();
        let mut h = FieldHarness::open(&mut headless, backend.clone(), 400., None, |window, cx| {
            TextInput::new(window, cx).spellcheck(Spellcheck::Off)
        });

        let text = "hello speling world";
        let clip = h.editor_bounds();
        recorder.clear();
        h.update(|input, _, cx| input.set_text(text, cx));
        h.draw();

        let off_calls: Vec<_> = recorder
            .calls()
            .into_iter()
            .filter(|(t, _)| t == text)
            .collect();
        assert!(
            !off_calls.is_empty(),
            "expected layout_line for TextInput text"
        );
        let off_bounds: Vec<_> = ["hello", "speling", "world"]
            .into_iter()
            .map(|word| {
                let range = utf16_range(text, word_byte_range(text, word));
                h.update(|input, window, cx| input.bounds_for_range(range, clip, window, cx))
                    .unwrap()
            })
            .collect();

        // Turn spelling on and wait until the wavy underline is painted.
        recorder.clear();
        h.update(|input, _, cx| input.set_spellcheck(language("en-US"), cx));
        wait_until_visual(&mut h.view, "TextInput ready", |view| {
            h.entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
        });
        advance_for_check(&mut h.view);
        wait_for_checks_visual(&mut h.view, &backend, 1);
        wait_until_visual(&mut h.view, "TextInput underline painted", |view| {
            wavy_underlines(view).len() == 1
        });

        h.draw();
        let on_calls: Vec<_> = recorder
            .calls()
            .into_iter()
            .filter(|(t, _)| t == text)
            .collect();
        let on_bounds: Vec<_> = ["hello", "speling", "world"]
            .into_iter()
            .map(|word| {
                let range = utf16_range(text, word_byte_range(text, word));
                h.update(|input, window, cx| input.bounds_for_range(range, clip, window, cx))
                    .unwrap()
            })
            .collect();

        assert!(
            on_calls.iter().all(|call| off_calls.contains(call)),
            "TextInput shaping runs must be identical with and without spelling: {on_calls:?} vs {off_calls:?}"
        );
        assert_eq!(
            on_bounds, off_bounds,
            "TextInput word bounds must be identical with and without spelling"
        );
    }

    // 2. TextArea: arriving spelling results never reshape cached lines and keep identical runs/rows.
    {
        let recorder = RecordingTextSystem::new();
        let mut headless = TestAppContext::build_with_text_system(
            cx.dispatcher.clone(),
            None,
            Arc::new(recorder.clone()),
        );
        let backend = english_typos();
        let mut h = FieldHarness::open(&mut headless, backend.clone(), 400., None, |window, cx| {
            TextArea::new(window, cx)
                .rows(3)
                .spellcheck(Spellcheck::Off)
        });

        let text = "hello speling world\nsecond teh line";
        h.update(|area, _, cx| area.set_text(text, cx));
        h.draw();
        let viewport = h
            .view
            .debug_bounds("yard-text-area-viewport")
            .expect("TextArea viewport");
        let off_rows = h.entity.read_with(&h.view, |area, _| area.visual_rows());
        let off_bounds: Vec<_> = ["hello", "speling", "world", "teh"]
            .into_iter()
            .map(|word| {
                let range = utf16_range(text, word_byte_range(text, word));
                h.update(|area, window, cx| area.bounds_for_range(range, viewport, window, cx))
                    .unwrap()
            })
            .collect();

        // Clear shaping log after initial layout, then turn spelling on and paint underlines.
        recorder.clear();
        h.update(|area, _, cx| area.set_spellcheck(language("en-US"), cx));
        wait_until_visual(&mut h.view, "TextArea ready", |view| {
            h.entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
        });
        advance_for_check(&mut h.view);
        wait_for_checks_visual(&mut h.view, &backend, 1);
        wait_until_visual(&mut h.view, "TextArea underlines painted", |view| {
            wavy_underlines(view).len() == 2
        });

        assert!(
            recorder.calls().is_empty(),
            "enabling spellcheck and receiving marks must never reshape TextArea text: {:?}",
            recorder.calls()
        );

        let on_rows = h.entity.read_with(&h.view, |area, _| area.visual_rows());
        let on_bounds: Vec<_> = ["hello", "speling", "world", "teh"]
            .into_iter()
            .map(|word| {
                let range = utf16_range(text, word_byte_range(text, word));
                h.update(|area, window, cx| area.bounds_for_range(range, viewport, window, cx))
                    .unwrap()
            })
            .collect();
        assert_eq!(on_rows, off_rows, "TextArea visual rows must not change");
        assert_eq!(
            on_bounds, off_bounds,
            "TextArea word bounds must not change"
        );
    }
}

struct ClippedAreaHost {
    area: Entity<TextArea>,
    parent_width: Pixels,
    area_width: Pixels,
}

impl Render for ClippedAreaHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        v_flex().size_full().child(
            div()
                .debug_selector(|| "parent-clip".into())
                .w(self.parent_width)
                .overflow_hidden()
                .child(div().w(self.area_width).child(self.area.clone())),
        )
    }
}

fn open_clipped_text_area(
    cx: &mut TestAppContext,
    backend: &SpellcheckBackend,
    parent_width: Pixels,
    area_width: Pixels,
    rows: usize,
) -> (VisualTestContext, Entity<TextArea>, tempfile::TempDir) {
    let data = setup_env(cx, backend, None);
    let window = cx.open_window(size(px(640.), px(480.)), |window, cx| ClippedAreaHost {
        area: cx.new(|cx| {
            TextArea::new(window, cx)
                .rows(rows)
                .spellcheck(language("en-US"))
        }),
        parent_width,
        area_width,
    });
    let area = window
        .read_with(cx, |host, _| host.area.clone())
        .expect("clipped TextArea host");
    let mut view = VisualTestContext::from_window(window.into(), cx);
    view.update(|window, _| window.activate_window());
    draw_frame(&mut view);
    (view, area, data)
}

#[gpui::test]
fn mixed_direction_text_underlines_only_misspelled_hebrew_word_in_text_input_and_text_area_including_clipped(
    cx: &mut TestAppContext,
) {
    let text = "abc שלום עולם def";
    let hebrew_backend = || {
        let backend = memory(&["en-US"]);
        backend.misspell("en-US", "שלום", &["שלומות"]);
        backend
    };

    // Measure visual glyph spans directly from GPUI's shaped line (independent oracle).
    let (olam_left, olam_right, shalom_left, shalom_right, def_left) = {
        let mut probe_app = TestAppContext::build_with_text_system(
            cx.dispatcher.clone(),
            None,
            mixed_bidi_text_system(),
        );
        let backend = hebrew_backend();
        let mut h = FieldHarness::open(&mut probe_app, backend, 420., None, |window, cx| {
            TextInput::new(window, cx).spellcheck(language("en-US"))
        });
        let (_abc_left, abc_right) = glyph_word_x_span(&mut h.view, text, "abc");
        let (olam_left, olam_right) = glyph_word_x_span(&mut h.view, text, "עולם");
        let (shalom_left, shalom_right) = glyph_word_x_span(&mut h.view, text, "שלום");
        let (def_left, _def_right) = glyph_word_x_span(&mut h.view, text, "def");
        assert!(
            abc_right <= olam_left + px(1.),
            "expected LTR prefix 'abc' left of RTL run: abc_right={abc_right:?}, olam_left={olam_left:?}"
        );
        assert!(
            olam_right < shalom_left,
            "mixed-direction shaper must place 'עולם' visually left of 'שלום': olam=({olam_left:?}..{olam_right:?}), shalom=({shalom_left:?}..{shalom_right:?})"
        );
        assert!(
            shalom_right <= def_left + px(1.),
            "expected 'שלום' left of LTR suffix 'def': shalom_right={shalom_right:?}, def_left={def_left:?}"
        );
        assert!(
            shalom_right - shalom_left > px(8.),
            "expected non-trivial shaped width for 'שלום': ({shalom_left:?}..{shalom_right:?})"
        );
        (olam_left, olam_right, shalom_left, shalom_right, def_left)
    };

    let tolerance = px(2.);

    // 1. TextInput (unclipped): wavy underline sits strictly under `שלום` in visual order.
    {
        let mut app = TestAppContext::build_with_text_system(
            cx.dispatcher.clone(),
            None,
            mixed_bidi_text_system(),
        );
        let backend = hebrew_backend();
        let mut h = FieldHarness::open(&mut app, backend.clone(), 420., None, |window, cx| {
            TextInput::new(window, cx).spellcheck(language("en-US"))
        });
        let warning = warning_color(&mut h.view);
        wait_until_visual(&mut h.view, "TextInput ready", |view| {
            h.entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
        });

        h.update(|input, window, cx| {
            input.set_text(text, cx);
            input.set_selected_text_range(0..0, window, cx);
        });
        advance_for_check(&mut h.view);
        wait_for_checks_visual(&mut h.view, &backend, 1);
        wait_until_visual(&mut h.view, "TextInput mixed-direction underline", |view| {
            wavy_underlines(view).len() == 1
        });

        let clip = h.editor_bounds();
        let origin_x = clip.left();
        let wavy = wavy_underlines(&mut h.view);
        assert_eq!(wavy.len(), 1, "only 'שלום' should be underlined: {wavy:?}");
        assert!(wavy[0].wavy);
        assert_eq!(wavy[0].color, warning);
        assert!(
            (wavy[0].bounds.left() - (origin_x + shalom_left)).abs() <= tolerance,
            "TextInput underline left {:?} must match shaped 'שלום' left {:?} (underline={:?})",
            wavy[0].bounds.left(),
            origin_x + shalom_left,
            wavy[0]
        );
        assert!(
            (wavy[0].bounds.right() - (origin_x + shalom_right)).abs() <= tolerance,
            "TextInput underline right {:?} must match shaped 'שלום' right {:?} (underline={:?})",
            wavy[0].bounds.right(),
            origin_x + shalom_right,
            wavy[0]
        );
        assert!(
            wavy[0].bounds.left() >= origin_x + olam_right - px(1.),
            "TextInput underline must not overlap clean word 'עולם': underline={:?}, olam_right={:?}",
            wavy[0].bounds,
            origin_x + olam_right
        );
        assert!(
            wavy[0].bounds.right() <= origin_x + def_left + px(1.),
            "TextInput underline must not overlap clean suffix 'def': underline={:?}, def_left={:?}",
            wavy[0].bounds,
            origin_x + def_left
        );
        no_system_dictionary_call(&backend);
    }

    // 2. TextArea (unclipped): wavy underline sits strictly under `שלום` (never a 1 px stub at right edge).
    {
        let mut app = TestAppContext::build_with_text_system(
            cx.dispatcher.clone(),
            None,
            mixed_bidi_text_system(),
        );
        let backend = hebrew_backend();
        let mut h = FieldHarness::open(&mut app, backend.clone(), 420., None, |window, cx| {
            TextArea::new(window, cx)
                .rows(3)
                .spellcheck(language("en-US"))
        });
        let warning = warning_color(&mut h.view);
        wait_until_visual(&mut h.view, "TextArea ready", |view| {
            h.entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
        });

        h.update(|area, _, cx| area.set_text(text, cx));
        h.draw();
        assert_eq!(
            h.entity
                .read_with(&h.view, |area, _| area.visual_rows().len()),
            1,
            "unclipped TextArea must keep mixed-direction text on one row"
        );
        advance_for_check(&mut h.view);
        wait_for_checks_visual(&mut h.view, &backend, 1);
        wait_until_visual(&mut h.view, "TextArea mixed-direction underline", |view| {
            wavy_underlines(view).len() == 1
        });

        let viewport = h
            .view
            .debug_bounds("yard-text-area-viewport")
            .expect("TextArea viewport");
        let padding_x = h.view.update(|window, cx| Space::S8.px(window, cx));
        let origin_x = viewport.left() + padding_x;
        let wavy = wavy_underlines(&mut h.view);
        assert_eq!(wavy.len(), 1, "only 'שלום' should be underlined: {wavy:?}");
        assert!(wavy[0].wavy);
        assert_eq!(wavy[0].color, warning);
        assert!(
            (wavy[0].bounds.left() - (origin_x + shalom_left)).abs() <= tolerance,
            "TextArea underline left {:?} must match shaped 'שלום' left {:?} (underline={:?})",
            wavy[0].bounds.left(),
            origin_x + shalom_left,
            wavy[0]
        );
        assert!(
            (wavy[0].bounds.right() - (origin_x + shalom_right)).abs() <= tolerance,
            "TextArea underline right {:?} must match shaped 'שלום' right {:?} (underline={:?})",
            wavy[0].bounds.right(),
            origin_x + shalom_right,
            wavy[0]
        );
        assert!(
            wavy[0].bounds.left() >= origin_x + olam_right - px(1.),
            "TextArea underline must not overlap clean word 'עולם': underline={:?}, olam_right={:?}",
            wavy[0].bounds,
            origin_x + olam_right
        );
        assert!(
            wavy[0].bounds.right() <= origin_x + def_left + px(1.),
            "TextArea underline must not overlap clean suffix 'def': underline={:?}, def_left={:?}",
            wavy[0].bounds,
            origin_x + def_left
        );
        no_system_dictionary_call(&backend);
    }

    // 3a. TextInput clipped halfway through `שלום`: word is checked whole and underline is clipped to viewport.
    {
        let mut app = TestAppContext::build_with_text_system(
            cx.dispatcher.clone(),
            None,
            mixed_bidi_text_system(),
        );
        let backend = hebrew_backend();
        let half_shalom_width: f32 = ((shalom_left + shalom_right) / 2.).into();
        let mut h = FieldHarness::open(
            &mut app,
            backend.clone(),
            half_shalom_width,
            None,
            |window, cx| TextInput::new(window, cx).spellcheck(language("en-US")),
        );
        let warning = warning_color(&mut h.view);
        wait_until_visual(&mut h.view, "clipped TextInput ready", |view| {
            h.entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
        });

        h.update(|input, window, cx| {
            input.set_text(text, cx);
            input.set_selected_text_range(0..0, window, cx);
        });
        advance_for_check(&mut h.view);
        wait_until_visual(&mut h.view, "clipped TextInput check", |_| {
            !checks(&backend).is_empty()
        });
        settle_visual(&mut h.view);
        assert!(
            check_texts(&backend)
                .iter()
                .any(|sent| sent.contains("שלום")),
            "partially visible 'שלום' must be checked as a whole word: {:?}",
            check_texts(&backend)
        );
        wait_until_visual(&mut h.view, "clipped TextInput underline", |view| {
            wavy_underlines(view).len() == 1
        });

        let clip = h.editor_bounds();
        let origin_x = clip.left();
        let wavy = wavy_underlines(&mut h.view);
        let visible = wavy[0].visible_bounds();
        assert!(wavy[0].wavy);
        assert_eq!(wavy[0].color, warning);
        assert!(
            (visible.left() - (origin_x + shalom_left)).abs() <= tolerance,
            "clipped TextInput visible underline left {:?} must match 'שלום' left {:?}",
            visible.left(),
            origin_x + shalom_left
        );
        assert!(
            (visible.right() - clip.right()).abs() <= tolerance
                && visible.right() <= clip.right() + px(1.),
            "clipped TextInput visible underline right {:?} must stop at clip right {:?}",
            visible.right(),
            clip.right()
        );
        assert!(
            visible.size.width > px(2.),
            "partially visible 'שלום' must keep positive clipped underline width: {visible:?}"
        );
        assert!(
            visible.left() >= origin_x + olam_right - px(1.),
            "clipped TextInput underline must not overlap 'עולם': {visible:?}"
        );
        no_system_dictionary_call(&backend);
    }

    // 3b. TextInput clipped strictly left of `שלום` (inside `עולם`): hidden `שלום` must not be sent.
    {
        let mut app = TestAppContext::build_with_text_system(
            cx.dispatcher.clone(),
            None,
            mixed_bidi_text_system(),
        );
        let backend = hebrew_backend();
        let before_shalom_width: f32 = ((olam_left + olam_right) / 2.).into();
        let mut h = FieldHarness::open(
            &mut app,
            backend.clone(),
            before_shalom_width,
            None,
            |window, cx| TextInput::new(window, cx).spellcheck(language("en-US")),
        );
        wait_until_visual(&mut h.view, "hidden-shalom TextInput ready", |view| {
            h.entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
        });

        h.update(|input, window, cx| {
            input.set_text(text, cx);
            input.set_selected_text_range(0..0, window, cx);
        });
        advance_for_check(&mut h.view);
        wait_until_visual(&mut h.view, "hidden-shalom TextInput check", |_| {
            !checks(&backend).is_empty()
        });
        settle_visual(&mut h.view);
        assert!(
            check_texts(&backend)
                .iter()
                .all(|sent| !sent.contains("שלום")),
            "fully clipped 'שלום' in mixed-direction TextInput must NOT be sent: {:?}",
            check_texts(&backend)
        );
        assert!(
            wavy_underlines(&mut h.view).is_empty(),
            "fully clipped 'שלום' must paint no wavy underline"
        );
        no_system_dictionary_call(&backend);
    }

    // 4a. TextArea clipped by narrow overflow-hidden parent halfway through `שלום`.
    {
        let mut app = TestAppContext::build_with_text_system(
            cx.dispatcher.clone(),
            None,
            mixed_bidi_text_system(),
        );
        let backend = hebrew_backend();
        let padding_x = px(8.);
        let parent_width = padding_x + (shalom_left + shalom_right) / 2.;
        let (mut view, area, _data) =
            open_clipped_text_area(&mut app, &backend, parent_width, px(420.), 3);
        let actual_padding_x = view.update(|window, cx| Space::S8.px(window, cx));
        assert_eq!(
            actual_padding_x, padding_x,
            "expected default TextArea horizontal padding to match Space::S8"
        );
        let warning = warning_color(&mut view);
        wait_until_visual(&mut view, "clipped TextArea ready", |view| {
            area.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
        });

        view.update(|_, cx| area.update(cx, |a, cx| a.set_text(text, cx)));
        draw_frame(&mut view);
        assert_eq!(
            area.read_with(&view, |a, _| a.visual_rows().len()),
            1,
            "420 px TextArea inside narrow parent must keep mixed-direction text on one row"
        );
        advance_for_check(&mut view);
        wait_until_visual(&mut view, "clipped TextArea check", |_| {
            !checks(&backend).is_empty()
        });
        settle_visual(&mut view);
        assert!(
            check_texts(&backend)
                .iter()
                .any(|sent| sent.contains("שלום")),
            "partially visible 'שלום' in parent-clipped TextArea must be checked: {:?}",
            check_texts(&backend)
        );
        wait_until_visual(&mut view, "clipped TextArea underline", |view| {
            wavy_underlines(view).len() == 1
        });

        let parent_clip = view.debug_bounds("parent-clip").expect("parent-clip");
        let viewport = view
            .debug_bounds("yard-text-area-viewport")
            .expect("TextArea viewport");
        let origin_x = viewport.left() + actual_padding_x;
        let wavy = wavy_underlines(&mut view);
        let visible = wavy[0].visible_bounds();
        assert!(wavy[0].wavy);
        assert_eq!(wavy[0].color, warning);
        assert!(
            (visible.left() - (origin_x + shalom_left)).abs() <= tolerance,
            "clipped TextArea visible underline left {:?} must match 'שלום' left {:?}",
            visible.left(),
            origin_x + shalom_left
        );
        assert!(
            (visible.right() - parent_clip.right()).abs() <= tolerance
                && visible.right() <= parent_clip.right() + px(1.),
            "clipped TextArea visible underline right {:?} must stop at parent clip right {:?}",
            visible.right(),
            parent_clip.right()
        );
        assert!(
            visible.size.width > px(2.),
            "partially visible 'שלום' in TextArea must keep positive clipped width: {visible:?}"
        );
        assert!(
            visible.left() >= origin_x + olam_right - px(1.),
            "clipped TextArea underline must not overlap 'עולם': {visible:?}"
        );
        no_system_dictionary_call(&backend);
    }

    // 4b. TextArea clipped by narrow overflow-hidden parent strictly left of `שלום` (inside `עולם`).
    {
        let mut app = TestAppContext::build_with_text_system(
            cx.dispatcher.clone(),
            None,
            mixed_bidi_text_system(),
        );
        let backend = hebrew_backend();
        let parent_width = px(8.) + (olam_left + olam_right) / 2.;
        let (mut view, area, _data) =
            open_clipped_text_area(&mut app, &backend, parent_width, px(420.), 3);
        wait_until_visual(&mut view, "hidden-shalom TextArea ready", |view| {
            area.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
        });

        view.update(|_, cx| area.update(cx, |a, cx| a.set_text(text, cx)));
        draw_frame(&mut view);
        assert_eq!(area.read_with(&view, |a, _| a.visual_rows().len()), 1);
        advance_for_check(&mut view);
        wait_until_visual(&mut view, "hidden-shalom TextArea check", |_| {
            !checks(&backend).is_empty()
        });
        settle_visual(&mut view);
        assert!(
            check_texts(&backend)
                .iter()
                .all(|sent| !sent.contains("שלום")),
            "fully clipped 'שלום' in parent-clipped TextArea must NOT be sent: {:?}",
            check_texts(&backend)
        );
        assert!(
            wavy_underlines(&mut view).is_empty(),
            "fully clipped 'שלום' in TextArea must paint no wavy underline"
        );
        no_system_dictionary_call(&backend);
    }
}

#[gpui::test]
fn text_area_inside_narrow_overflow_hidden_parent_never_sends_clipped_word(
    cx: &mut TestAppContext,
) {
    let backend = memory(&["en-US"]);
    backend.misspell("en-US", "visible", &["seen"]);
    backend.misspell("en-US", "second", &["next"]);
    backend.misspell("en-US", "hiddentypo", &["hidden"]);
    backend.misspell("en-US", "hiddentypo2", &["hidden"]);

    let (mut view, area, _data) = open_clipped_text_area(cx, &backend, px(70.), px(400.), 3);
    let warning = warning_color(&mut view);
    wait_until_visual(&mut view, "TextArea ready", |view| {
        area.read_with(view, |e, cx| e.spellcheck_status(cx)) == available("en-US")
    });

    // 1. Single 400 px row clipped to 70 px by an overflow-hidden parent.
    let single_row = "visible xxxxxx xxxxxx xxxxxx hiddentypo";
    view.update(|_, cx| area.update(cx, |a, cx| a.set_text(single_row, cx)));
    draw_frame(&mut view);
    assert_eq!(
        area.read_with(&view, |a, _| a.visual_rows().len()),
        1,
        "400 px TextArea must keep the line on one unwrapped visual row"
    );

    let parent_clip = view.debug_bounds("parent-clip").expect("parent-clip");
    let viewport = view
        .debug_bounds("yard-text-area-viewport")
        .expect("TextArea viewport");
    let visible_bounds = view
        .update(|window, cx| {
            area.update(cx, |a, cx| {
                a.bounds_for_range(
                    utf16_range(single_row, word_byte_range(single_row, "visible")),
                    viewport,
                    window,
                    cx,
                )
            })
        })
        .expect("bounds for visible");
    let hidden_bounds = view
        .update(|window, cx| {
            area.update(cx, |a, cx| {
                a.bounds_for_range(
                    utf16_range(single_row, word_byte_range(single_row, "hiddentypo")),
                    viewport,
                    window,
                    cx,
                )
            })
        })
        .expect("bounds for hiddentypo");
    assert!(
        visible_bounds.left() < parent_clip.right(),
        "visible word must intersect the 70 px parent clip: {visible_bounds:?} vs {parent_clip:?}"
    );
    assert!(
        hidden_bounds.left() > parent_clip.right(),
        "hiddentypo must lie strictly outside the 70 px parent clip: {hidden_bounds:?} vs {parent_clip:?}"
    );

    advance_for_check(&mut view);
    wait_until_visual(&mut view, "parent-clipped single-row check", |_| {
        !checks(&backend).is_empty()
    });
    settle_visual(&mut view);

    let first_payloads = check_texts(&backend);
    assert!(
        first_payloads.iter().any(|sent| sent.contains("visible")),
        "visible word inside parent clip must be sent: {first_payloads:?}"
    );
    assert!(
        first_payloads
            .iter()
            .all(|sent| !sent.contains("hiddentypo")),
        "fully parent-clipped 'hiddentypo' must NEVER be sent to the checker: {first_payloads:?}"
    );
    wait_until_visual(&mut view, "visible word underline", |view| {
        wavy_underlines(view).len() == 1
    });
    let wavy = wavy_underlines(&mut view);
    assert_eq!(wavy.len(), 1);
    assert_eq!(wavy[0].color, warning);
    assert!(
        wavy[0].visible_bounds().right() <= parent_clip.right() + px(1.),
        "underline must remain clipped inside parent: {:?} vs {parent_clip:?}",
        wavy[0].visible_bounds()
    );

    // 2. Two clipped rows: visible words on row 0 and row 1 are disjoint in byte order,
    // with `hiddentypo` sitting strictly between them. The hidden middle must NOT be sent.
    let two_rows =
        "visible xxxxxx xxxxxx xxxxxx hiddentypo\nsecond xxxxxx xxxxxx xxxxxx hiddentypo2";
    let before = checks(&backend).len();
    view.update(|_, cx| area.update(cx, |a, cx| a.set_text(two_rows, cx)));
    draw_frame(&mut view);
    assert_eq!(
        area.read_with(&view, |a, _| a.visual_rows().len()),
        2,
        "400 px TextArea must keep each logical line on its own row"
    );

    advance_for_check(&mut view);
    wait_until_visual(&mut view, "parent-clipped two-row checks", |_| {
        let texts = check_texts(&backend);
        texts[before..].iter().any(|sent| sent.contains("second"))
    });
    settle_visual(&mut view);

    let second_payloads = &check_texts(&backend)[before..];
    assert!(
        second_payloads.iter().any(|sent| sent.contains("visible")),
        "row 0 visible word must be checked: {second_payloads:?}"
    );
    assert!(
        second_payloads.iter().any(|sent| sent.contains("second")),
        "row 1 visible word must be checked: {second_payloads:?}"
    );
    assert!(
        second_payloads
            .iter()
            .all(|sent| !sent.contains("hiddentypo") && !sent.contains("hiddentypo2")),
        "disjoint parent-clipped visible slices must NOT bridge over hidden 'hiddentypo' / 'hiddentypo2': {second_payloads:?}"
    );
    no_system_dictionary_call(&backend);
}
