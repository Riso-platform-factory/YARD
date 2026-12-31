//! Contract tests for `c4-text-input` section 3: one rule for every text that enters.
//!
//! - Line breaks (`CRLF`, `CR`, `LF`, `NEL`, `LS`, `PS`, `VT`, `FF`) become one
//!   space in `TextInput` and `LF` in `TextArea`.
//! - Tab becomes one space in `TextInput` and four spaces in `TextArea`.
//! - All other control characters (`U+0000..=U+001F`, `U+007F..=U+009F`) and
//!   `U+FEFF` are removed.
//! - Everything else (including `U+200B`, joiners, direction marks, variation
//!   selectors) is kept.
//! - Text that had only removed characters is no edit (leaves value, selection,
//!   undo/redo, and events untouched). An empty composition stays an empty composition.
//! - Selection inside a composed text maps through the rule in both components.
//! - Maximum length counts what is left. Masked fields follow the same rule.
//! - Removed characters are logged at `trace` by count, never by character.
//!
//! Every test in this binary holds `LOG_LOCK` so `tracing`'s per-callsite
//! interest cache cannot race with the trace-capture test.

use gpui::{
    AccessibleAction, AppContext, ClipboardItem, Entity, EntityInputHandler, Focusable, Keystroke,
    ParentElement, Styled, TestAppContext, VisualTestContext, accesskit::ActionData, div, px, size,
};
use std::{
    cell::Cell,
    ops::Range,
    rc::Rc,
    sync::{Arc, Mutex},
};
use yard_ui::{
    CompletionItem, StaticCompletions, TextArea, TextInput, TextInputEvent, bind_text_area_keys,
    bind_text_input_keys, v_flex,
};

#[cfg(target_os = "macos")]
const PASTE: &str = "cmd-v";
#[cfg(not(target_os = "macos"))]
const PASTE: &str = "ctrl-v";

#[cfg(target_os = "macos")]
const UNDO: &str = "cmd-z";
#[cfg(not(target_os = "macos"))]
const UNDO: &str = "ctrl-z";

#[cfg(target_os = "macos")]
const REDO: &str = "cmd-shift-z";
#[cfg(not(target_os = "macos"))]
const REDO: &str = "ctrl-shift-z";

static LOG_LOCK: Mutex<()> = Mutex::new(());

fn lock_binary() -> std::sync::MutexGuard<'static, ()> {
    LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Input,
    Area,
}

enum Field {
    Input(Entity<TextInput>),
    Area(Entity<TextArea>),
}

struct Host {
    field: Field,
}

impl gpui::Render for Host {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        let child = match &self.field {
            Field::Input(e) => div().w(px(360.)).child(e.clone()),
            Field::Area(e) => div().w(px(360.)).child(e.clone()),
        };
        v_flex().size_full().child(child)
    }
}

struct Harness {
    field: Field,
    cx: VisualTestContext,
    changed: Rc<Cell<usize>>,
}

impl Harness {
    fn open(cx: &mut TestAppContext, kind: Kind) -> Self {
        Self::open_with(cx, kind, None, false, None)
    }

    fn open_with(
        cx: &mut TestAppContext,
        kind: Kind,
        max_length: Option<usize>,
        masked: bool,
        completions: Option<Rc<StaticCompletions>>,
    ) -> Self {
        cx.update(|cx| {
            yard_ui::init(cx);
            bind_text_input_keys(cx);
            bind_text_area_keys(cx);
        });
        let changed = Rc::new(Cell::new(0));
        let changed_for_sub = changed.clone();
        let window = cx.open_window(size(px(640.), px(480.)), move |window, cx| {
            let field = match kind {
                Kind::Input => {
                    let e = cx.new(|cx| {
                        let mut input = TextInput::new(window, cx).masked(masked);
                        if let Some(limit) = max_length {
                            input = input.max_length(limit);
                        }
                        if let Some(provider) = completions {
                            input = input.completions(provider);
                        }
                        input
                    });
                    cx.subscribe(&e, move |_, _, event: &TextInputEvent, _| {
                        if matches!(event, TextInputEvent::Changed) {
                            changed_for_sub.set(changed_for_sub.get() + 1);
                        }
                    })
                    .detach();
                    Field::Input(e)
                }
                Kind::Area => {
                    let e = cx.new(|cx| {
                        let mut area = TextArea::new(window, cx).rows(4);
                        if let Some(provider) = completions {
                            area = area.completions(provider);
                        }
                        area
                    });
                    cx.subscribe(&e, move |_, _, event: &TextInputEvent, _| {
                        if matches!(event, TextInputEvent::Changed) {
                            changed_for_sub.set(changed_for_sub.get() + 1);
                        }
                    })
                    .detach();
                    Field::Area(e)
                }
            };
            Host { field }
        });
        let field = window
            .root(cx)
            .expect("root view")
            .read_with(cx, |host, _| match &host.field {
                Field::Input(e) => Field::Input(e.clone()),
                Field::Area(e) => Field::Area(e.clone()),
            });
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        visual.update(|window, cx| {
            window.activate_window();
            match &field {
                Field::Input(e) => e.focus_handle(cx).focus(window, cx),
                Field::Area(e) => e.focus_handle(cx).focus(window, cx),
            }
        });
        visual.run_until_parked();
        Self {
            field,
            cx: visual,
            changed,
        }
    }

    fn set_text(&mut self, text: &str) {
        let owned = text.to_owned();
        match &self.field {
            Field::Input(e) => e.update(&mut self.cx, |f, cx| f.set_text(owned, cx)),
            Field::Area(e) => e.update(&mut self.cx, |f, cx| f.set_text(owned, cx)),
        }
    }

    fn text(&self) -> String {
        match &self.field {
            Field::Input(e) => e.read_with(&self.cx, |f, _| f.text().to_owned()),
            Field::Area(e) => e.read_with(&self.cx, |f, _| f.text().to_owned()),
        }
    }

    fn set_selected_utf16(&mut self, range: Range<usize>) {
        self.cx.update(|window, cx| match &self.field {
            Field::Input(e) => e.update(cx, |f, cx| f.set_selected_text_range(range, window, cx)),
            Field::Area(e) => e.update(cx, |f, cx| f.set_selected_text_range(range, window, cx)),
        });
    }

    fn selected_utf16(&mut self) -> Range<usize> {
        self.cx
            .update(|window, cx| match &self.field {
                Field::Input(e) => e.update(cx, |f, cx| f.selected_text_range(false, window, cx)),
                Field::Area(e) => e.update(cx, |f, cx| f.selected_text_range(false, window, cx)),
            })
            .expect("selection reported")
            .range
    }

    fn marked_utf16(&mut self) -> Option<Range<usize>> {
        self.cx.update(|window, cx| match &self.field {
            Field::Input(e) => e.update(cx, |f, cx| f.marked_text_range(window, cx)),
            Field::Area(e) => e.update(cx, |f, cx| f.marked_text_range(window, cx)),
        })
    }

    fn paste(&mut self, text: &str) {
        self.cx
            .write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
        self.cx.simulate_keystrokes(PASTE);
        self.cx.run_until_parked();
    }

    fn type_chunk(&mut self, text: &str) {
        let text = text.to_owned();
        self.cx.update(|window, cx| {
            window.dispatch_keystroke(
                Keystroke {
                    key: "a".into(),
                    key_char: Some(text),
                    ..Keystroke::default()
                },
                cx,
            );
        });
        self.cx.run_until_parked();
    }

    fn replace(&mut self, range_utf16: Option<Range<usize>>, text: &str) {
        self.cx.update(|window, cx| match &self.field {
            Field::Input(e) => e.update(cx, |f, cx| {
                f.replace_text_in_range(range_utf16, text, window, cx)
            }),
            Field::Area(e) => e.update(cx, |f, cx| {
                f.replace_text_in_range(range_utf16, text, window, cx)
            }),
        });
    }

    fn mark(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        selected_utf16: Option<Range<usize>>,
    ) {
        self.cx.update(|window, cx| match &self.field {
            Field::Input(e) => e.update(cx, |f, cx| {
                f.replace_and_mark_text_in_range(range_utf16, text, selected_utf16, window, cx)
            }),
            Field::Area(e) => e.update(cx, |f, cx| {
                f.replace_and_mark_text_in_range(range_utf16, text, selected_utf16, window, cx)
            }),
        });
    }

    fn undo(&mut self) {
        self.cx.simulate_keystrokes(UNDO);
    }

    fn redo(&mut self) {
        self.cx.simulate_keystrokes(REDO);
    }

    fn reset_changed(&self) {
        self.changed.set(0);
    }
}

fn expected_for(kind: Kind, raw: &str) -> String {
    let line_break = match kind {
        Kind::Input => " ",
        Kind::Area => "\n",
    };
    let tab = match kind {
        Kind::Input => " ",
        Kind::Area => "    ",
    };
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                chars.next_if_eq(&'\n');
                out.push_str(line_break);
            }
            '\n' | '\u{000b}' | '\u{000c}' | '\u{0085}' | '\u{2028}' | '\u{2029}' => {
                out.push_str(line_break);
            }
            '\t' => out.push_str(tab),
            '\u{0000}'..='\u{001f}' | '\u{007f}'..='\u{009f}' | '\u{feff}' => {}
            other => out.push(other),
        }
    }
    out
}

fn all_classes_sample() -> String {
    let mut s = String::new();
    // Every line break variant plus tab.
    s.push_str("a\r\nb\rc\nd\u{0085}e\u{2028}f\u{2029}g\u{000b}h\u{000c}i\tj");
    // Every removed C0 control character (excluding \t, \n, \u{000b}, \u{000c}, \r).
    for code in 0x00u32..=0x1f {
        let ch = char::from_u32(code).unwrap();
        if !matches!(ch, '\t' | '\n' | '\u{000b}' | '\u{000c}' | '\r') {
            s.push(ch);
        }
    }
    s.push('k');
    // Every removed DEL / C1 control character (excluding NEL U+0085).
    for code in 0x7fu32..=0x9f {
        let ch = char::from_u32(code).unwrap();
        if ch != '\u{0085}' {
            s.push(ch);
        }
    }
    s.push('l');
    // BOM is removed.
    s.push('\u{feff}');
    // Format characters that must be kept.
    s.push_str("ក\u{200b}ខm\u{200c}n👩\u{200d}💻o\u{200e}p\u{200f}q❤\u{fe0f}");
    s
}

#[gpui::test]
fn every_character_class_follows_the_entry_rule_across_paths(cx: &mut TestAppContext) {
    let _guard = lock_binary();
    let raw = all_classes_sample();

    for kind in [Kind::Input, Kind::Area] {
        let expected = expected_for(kind, &raw);
        let mut h = Harness::open(cx, kind);

        // set_text
        h.set_text(&raw);
        assert_eq!(h.text(), expected, "{kind:?} set_text");

        // typing via keystroke chunk
        h.set_text("");
        h.type_chunk(&raw);
        assert_eq!(h.text(), expected, "{kind:?} keystroke typing");

        // typing / commit via input handler
        h.set_text("");
        h.replace(None, &raw);
        assert_eq!(h.text(), expected, "{kind:?} replace_text_in_range");

        // paste via clipboard + shortcut
        h.set_text("");
        h.paste(&raw);
        assert_eq!(h.text(), expected, "{kind:?} paste");

        // IME composition mark + commit
        h.set_text("");
        h.mark(None, &raw, None);
        assert_eq!(h.text(), expected, "{kind:?} IME mark");
        h.replace(None, &raw);
        assert_eq!(h.text(), expected, "{kind:?} IME commit");

        // Accessibility entry points exposed on TextInput.
        if let Field::Input(input) = &h.field {
            let input = input.clone();
            h.set_text("");
            h.cx.update(|window, cx| {
                input.update(cx, |input, cx| {
                    input.set_value_from_assistive_technology(raw.clone(), window, cx);
                });
            });
            assert_eq!(h.text(), expected, "TextInput a11y set_value");

            h.set_text("hello");
            h.set_selected_utf16(1..4);
            h.cx.update(|window, cx| {
                input.update(cx, |input, cx| {
                    input.perform_a11y_action(
                        AccessibleAction::ReplaceSelectedText,
                        Some(ActionData::Value(raw.clone().into())),
                        window,
                        cx,
                    );
                });
            });
            assert_eq!(
                h.text(),
                format!("h{expected}o"),
                "TextInput a11y ReplaceSelectedText"
            );
        }
    }

    // Completion insertion follows the same rule in both components.
    for kind in [Kind::Input, Kind::Area] {
        let provider = Rc::new(StaticCompletions::new(
            '/',
            vec![CompletionItem::new("item", "Item").insert(raw.clone())],
        ));
        let expected = expected_for(kind, &raw);
        let mut h = Harness::open_with(cx, kind, None, false, Some(provider));
        h.cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        h.cx.simulate_input("/");
        h.cx.run_until_parked();
        h.cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        h.cx.simulate_keystrokes("enter");
        h.cx.run_until_parked();
        assert_eq!(
            h.text(),
            format!("{expected} "),
            "{kind:?} completion insert"
        );
    }
}

#[gpui::test]
fn only_removed_characters_paste_and_typing_are_no_edit_over_selection(cx: &mut TestAppContext) {
    let _guard = lock_binary();
    let only_removed = "\u{0000}\u{0007}\u{001b}\u{007f}\u{009f}\u{feff}";

    for kind in [Kind::Input, Kind::Area] {
        let mut h = Harness::open(cx, kind);
        h.set_text("hello ");
        h.type_chunk("world!");
        // Undo once to leave a redo entry, then keep a non-empty selection.
        h.undo();
        assert_eq!(h.text(), "hello ");
        h.set_selected_utf16(1..5); // "ello"
        h.reset_changed();

        // Paste only removed characters over the selection.
        h.paste(only_removed);
        assert_eq!(h.text(), "hello ", "{kind:?}: paste leaves value intact");
        assert_eq!(
            h.selected_utf16(),
            1..5,
            "{kind:?}: paste leaves selection intact"
        );
        assert_eq!(
            h.changed.get(),
            0,
            "{kind:?}: paste of only removed characters sends no Changed event"
        );

        // Typing only removed characters over the selection (keystroke + input handler).
        h.type_chunk(only_removed);
        h.replace(None, only_removed);
        assert_eq!(h.text(), "hello ", "{kind:?}: typing leaves value intact");
        assert_eq!(
            h.selected_utf16(),
            1..5,
            "{kind:?}: typing leaves selection intact"
        );
        assert_eq!(
            h.changed.get(),
            0,
            "{kind:?}: typing only removed characters sends no Changed event"
        );

        // Redo stack must not have been cleared by the no-op paste or typing.
        h.redo();
        assert_eq!(
            h.text(),
            "hello world!",
            "{kind:?}: redo history survives removed-only paste and typing"
        );
        h.undo();
        assert_eq!(h.text(), "hello ", "{kind:?}: undo still matches");
    }
}

#[gpui::test]
fn only_removed_characters_in_composition_behaves_like_empty_composition(cx: &mut TestAppContext) {
    let _guard = lock_binary();
    let only_removed = "\u{0000}\u{001b}\u{feff}";

    for kind in [Kind::Input, Kind::Area] {
        let mut h = Harness::open(cx, kind);
        h.set_text("hello");
        h.set_selected_utf16(5..5);

        // Active composition cancelled by removed-only marked text.
        h.mark(None, "abc", None);
        assert_eq!(h.text(), "helloabc", "{kind:?}");
        assert_eq!(h.marked_utf16(), Some(5..8), "{kind:?}");

        h.mark(None, only_removed, None);
        assert_eq!(h.text(), "hello", "{kind:?}: composition cleared");
        assert_eq!(h.marked_utf16(), None, "{kind:?}: no marked text left");

        // Compare with empty composition when there is a selection and no mark.
        let mut empty = Harness::open(cx, kind);
        empty.set_text("hello");
        empty.set_selected_utf16(1..4);
        empty.mark(None, "", None);

        let mut removed = Harness::open(cx, kind);
        removed.set_text("hello");
        removed.set_selected_utf16(1..4);
        removed.mark(None, only_removed, None);

        assert_eq!(
            removed.text(),
            empty.text(),
            "{kind:?}: removed-only composition matches empty composition"
        );
        assert_eq!(
            removed.marked_utf16(),
            empty.marked_utf16(),
            "{kind:?}: marked range matches empty composition"
        );
        assert_eq!(
            removed.selected_utf16(),
            empty.selected_utf16(),
            "{kind:?}: selection matches empty composition"
        );
    }
}

#[gpui::test]
fn only_removed_characters_commit_while_marked_matches_empty_commit(cx: &mut TestAppContext) {
    let _guard = lock_binary();
    let only_removed = "\u{0000}\u{001b}\u{feff}";

    for kind in [Kind::Input, Kind::Area] {
        let mut empty = Harness::open(cx, kind);
        empty.set_text("hello world");
        empty.set_selected_utf16(6..11);
        empty.mark(None, "abc", None);
        empty.replace(None, "");

        let mut removed = Harness::open(cx, kind);
        removed.set_text("hello world");
        removed.set_selected_utf16(6..11);
        removed.mark(None, "abc", None);
        assert!(removed.marked_utf16().is_some(), "{kind:?}: text is marked");
        removed.replace(None, only_removed);

        assert_eq!(
            removed.marked_utf16(),
            None,
            "{kind:?}: removed-only commit ends composition"
        );
        assert_eq!(
            removed.text(),
            empty.text(),
            "{kind:?}: removed-only commit value matches empty commit"
        );
        assert_eq!(
            removed.selected_utf16(),
            empty.selected_utf16(),
            "{kind:?}: removed-only commit selection matches empty commit"
        );

        empty.undo();
        removed.undo();
        assert_eq!(
            removed.text(),
            empty.text(),
            "{kind:?}: undo after removed-only commit matches empty commit"
        );
        assert_eq!(
            removed.selected_utf16(),
            empty.selected_utf16(),
            "{kind:?}: selection after undo matches empty commit"
        );
    }
}

#[gpui::test]
fn only_removed_characters_set_text_and_a11y_set_value_empty_field(cx: &mut TestAppContext) {
    let _guard = lock_binary();
    let only_removed = "\u{0000}\u{0007}\u{001b}\u{007f}\u{009f}\u{feff}";

    for kind in [Kind::Input, Kind::Area] {
        let mut h = Harness::open(cx, kind);
        h.set_text("hello");
        assert_eq!(h.text(), "hello", "{kind:?}");
        h.set_text(only_removed);
        assert_eq!(
            h.text(),
            "",
            "{kind:?}: set_text with only removed characters empties the field"
        );

        if let Field::Input(input) = &h.field {
            let input = input.clone();
            h.set_text("hello");
            h.cx.update(|window, cx| {
                input.update(cx, |input, cx| {
                    input.set_value_from_assistive_technology(only_removed.to_owned(), window, cx);
                });
            });
            assert_eq!(
                h.text(),
                "",
                "TextInput: a11y set_value with only removed characters empties the field"
            );
        }
    }
}

#[gpui::test]
fn composition_selection_maps_past_removed_characters_and_expansions(cx: &mut TestAppContext) {
    let _guard = lock_binary();

    for kind in [Kind::Input, Kind::Area] {
        let mut h = Harness::open(cx, kind);

        // Removed chars before and inside selection:
        // raw UTF-16: \0(0) \x1b(1) a(2) b(3) \ufeff(4) c(5) d(6) -> 3..5 is "b\ufeff"
        // normalized: "abcd" -> selection 1..2 ("b").
        h.set_text("");
        h.mark(None, "\u{0000}\u{001b}ab\u{feff}cd", Some(3..5));
        assert_eq!(h.text(), "abcd", "{kind:?}");
        assert_eq!(h.selected_utf16(), 1..2, "{kind:?}");

        // Surrogate pair + removed char + CRLF before selection:
        // raw UTF-16: 😀(0..2) \x1b(2) \r(3) \n(4) X(5) Y(6) -> 5..7 is "XY"
        // normalized: "😀 XY" or "😀\nXY" -> UTF-16 3..5 ("XY").
        h.set_text("");
        h.mark(None, "😀\u{001b}\r\nXY", Some(5..7));
        let expected = match kind {
            Kind::Input => "😀 XY",
            Kind::Area => "😀\nXY",
        };
        assert_eq!(h.text(), expected, "{kind:?}");
        assert_eq!(h.selected_utf16(), 3..5, "{kind:?}");

        // Removed char + tab before caret:
        // raw UTF-16: \x1b(0) \t(1) X(2) -> 2..2 is right after tab.
        h.set_text("");
        h.mark(None, "\u{001b}\tX", Some(2..2));
        let (expected, caret) = match kind {
            Kind::Input => (" X", 1..1),
            Kind::Area => ("    X", 4..4),
        };
        assert_eq!(h.text(), expected, "{kind:?}");
        assert_eq!(h.selected_utf16(), caret, "{kind:?}");

        // Caret inside CRLF after a removed character lands after the replacement.
        h.set_text("");
        h.mark(None, "\u{0000}\r\nX", Some(2..2));
        let expected = match kind {
            Kind::Input => " X",
            Kind::Area => "\nX",
        };
        assert_eq!(h.text(), expected, "{kind:?}");
        assert_eq!(h.selected_utf16(), 1..1, "{kind:?}");
    }
}

#[gpui::test]
fn text_input_max_length_counts_what_is_left_after_removing_controls(cx: &mut TestAppContext) {
    let _guard = lock_binary();
    let mut h = Harness::open_with(cx, Kind::Input, Some(4), false, None);

    // 6 raw chars, 4 left after removing controls -> fits completely.
    h.paste("\u{0000}ab\u{001b}cd\u{feff}");
    assert_eq!(h.text(), "abcd");

    // Longer paste with controls -> keeps first 4 real graphemes.
    h.set_text("");
    h.paste("\u{0000}a\u{001b}b\u{007f}c\u{feff}d\u{0007}e");
    assert_eq!(h.text(), "abcd");

    // Pasting only removed characters over a selection in a full field is a no-op.
    h.set_selected_utf16(1..3);
    h.reset_changed();
    h.paste("\u{0000}\u{001b}\u{feff}");
    assert_eq!(h.text(), "abcd");
    assert_eq!(h.selected_utf16(), 1..3);
    assert_eq!(h.changed.get(), 0);

    // Accessibility set_value also counts what is left.
    if let Field::Input(input) = &h.field {
        let input = input.clone();
        h.cx.update(|window, cx| {
            input.update(cx, |input, cx| {
                input.set_value_from_assistive_technology(
                    "\u{0000}1\u{001b}2\u{007f}34\u{feff}5".into(),
                    window,
                    cx,
                );
            });
        });
        assert_eq!(h.text(), "1234");
    }
}

#[gpui::test]
fn text_input_masked_follows_the_same_entry_rule(cx: &mut TestAppContext) {
    let _guard = lock_binary();
    let mut h = Harness::open_with(cx, Kind::Input, None, true, None);
    let raw = "\u{0000}a\r\nb\tc\u{001b}\u{000b}d\u{000c}e\u{007f}\u{009f}\u{feff}\u{200b}f";
    let expected = expected_for(Kind::Input, raw);

    h.set_text(raw);
    assert_eq!(h.text(), expected, "masked set_text");

    h.set_text("");
    h.paste(raw);
    assert_eq!(h.text(), expected, "masked paste");

    h.set_selected_utf16(1..4);
    h.reset_changed();
    h.paste("\u{0000}\u{001b}\u{feff}");
    assert_eq!(h.text(), expected, "masked removed-only paste keeps value");
    assert_eq!(
        h.selected_utf16(),
        1..4,
        "masked removed-only paste keeps selection"
    );
    assert_eq!(
        h.changed.get(),
        0,
        "masked removed-only paste sends no event"
    );
}

struct TraceRecord {
    level: tracing::Level,
    message: String,
    fields: Vec<(String, String)>,
}

impl TraceRecord {
    fn new(level: tracing::Level) -> Self {
        Self {
            level,
            message: String::new(),
            fields: Vec::new(),
        }
    }
}

#[derive(Clone, Default)]
struct CaptureSubscriber(Arc<Mutex<Vec<TraceRecord>>>);

struct FieldCollector<'a>(&'a mut TraceRecord);

impl tracing::field::Visit for FieldCollector<'_> {
    fn record_u64(&mut self, field: &tracing::field::Field, value: u64) {
        self.0
            .fields
            .push((field.name().to_owned(), value.to_string()));
    }

    fn record_i64(&mut self, field: &tracing::field::Field, value: i64) {
        self.0
            .fields
            .push((field.name().to_owned(), value.to_string()));
    }

    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        if field.name() == "message" {
            self.0.message.push_str(value);
        }
        self.0
            .fields
            .push((field.name().to_owned(), value.to_owned()));
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        let formatted = format!("{value:?}");
        if field.name() == "message" {
            self.0.message.push_str(&formatted);
        }
        self.0.fields.push((field.name().to_owned(), formatted));
    }
}

impl tracing::Subscriber for CaptureSubscriber {
    fn register_callsite(
        &self,
        _: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        tracing::subscriber::Interest::sometimes()
    }

    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let mut record = TraceRecord::new(*event.metadata().level());
        event.record(&mut FieldCollector(&mut record));
        self.0.lock().unwrap().push(record);
    }

    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

#[gpui::test]
fn removed_characters_are_logged_at_trace_with_count_and_never_their_values(
    cx: &mut TestAppContext,
) {
    let _guard = lock_binary();
    let sample = "a\u{0007}\u{001b}\u{007f}\u{feff}b";
    let forbidden = [
        "\u{0007}",
        "\u{001b}",
        "\u{007f}",
        "\u{feff}",
        "\\u{7}",
        "\\u{1b}",
        "\\x07",
        "\\x1b",
        "\\x7f",
        "\\u{feff}",
    ];

    for kind in [Kind::Input, Kind::Area] {
        let captured = CaptureSubscriber::default();
        let records = captured.0.clone();
        tracing::subscriber::with_default(captured, || {
            let mut h = Harness::open(cx, kind);
            h.paste(sample);
            assert_eq!(h.text(), "ab", "{kind:?}");
        });

        let records = records.lock().unwrap();
        let trace_with_count = records.iter().any(|record| {
            record.level == tracing::Level::TRACE
                && record
                    .fields
                    .iter()
                    .any(|(name, value)| name == "removed" && value == "4")
        });
        assert!(
            trace_with_count,
            "{kind:?}: expected a TRACE event with removed=4, got: {:?}",
            records
                .iter()
                .map(|r| (&r.level, &r.message, &r.fields))
                .collect::<Vec<_>>()
        );
        for record in records.iter() {
            let haystack = format!("{} {:?}", record.message, record.fields);
            for needle in forbidden {
                assert!(
                    !haystack.contains(needle),
                    "{kind:?}: log leaked removed character {needle:?}: {haystack}"
                );
            }
        }
    }
}
