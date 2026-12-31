//! Contract tests for `c4-text-input` section 2: the composition's range.
//!
//! | Marked text | Range given | What is replaced |
//! |---|---|---|
//! | yes | yes | UTF-16 offset from the start of the marked text, clipped to value end |
//! | yes | no  | the marked text |
//! | no  | yes | the range in the value |
//! | no  | no  | the selection |
//!
//! Afterwards only the new text is marked. One undo still takes back the whole
//! composition. `replace_text_in_range` keeps value coordinates even while marked.

use gpui::{
    AppContext, Entity, EntityInputHandler, Focusable, ParentElement, Styled, TestAppContext,
    VisualTestContext, div, px, size,
};
use std::ops::Range;
use yard_ui::{TextArea, TextInput, bind_text_area_keys, bind_text_input_keys, v_flex};

#[cfg(target_os = "macos")]
const UNDO: &str = "cmd-z";
#[cfg(not(target_os = "macos"))]
const UNDO: &str = "ctrl-z";

#[derive(Clone, Copy, Debug)]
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
            Field::Input(e) => div().w(px(320.)).child(e.clone()),
            Field::Area(e) => div().w(px(320.)).child(e.clone()),
        };
        v_flex().size_full().child(child)
    }
}

struct Harness {
    kind: Kind,
    field: Field,
    cx: VisualTestContext,
}

impl Harness {
    fn open(cx: &mut TestAppContext, kind: Kind) -> Self {
        cx.update(|cx| {
            yard_ui::init(cx);
            bind_text_input_keys(cx);
            bind_text_area_keys(cx);
        });
        let window = cx.open_window(size(px(480.), px(320.)), move |window, cx| {
            let field = match kind {
                Kind::Input => Field::Input(cx.new(|cx| TextInput::new(window, cx))),
                Kind::Area => Field::Area(cx.new(|cx| TextArea::new(window, cx).rows(4))),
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
            kind,
            field,
            cx: visual,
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

    fn mark(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        selected_utf16: Option<Range<usize>>,
    ) {
        self.cx.update(|window, cx| match &self.field {
            Field::Input(e) => e.update(cx, |f, cx| {
                f.replace_and_mark_text_in_range(range_utf16, new_text, selected_utf16, window, cx)
            }),
            Field::Area(e) => e.update(cx, |f, cx| {
                f.replace_and_mark_text_in_range(range_utf16, new_text, selected_utf16, window, cx)
            }),
        });
    }

    fn replace(&mut self, range_utf16: Option<Range<usize>>, new_text: &str) {
        self.cx.update(|window, cx| match &self.field {
            Field::Input(e) => e.update(cx, |f, cx| {
                f.replace_text_in_range(range_utf16, new_text, window, cx)
            }),
            Field::Area(e) => e.update(cx, |f, cx| {
                f.replace_text_in_range(range_utf16, new_text, window, cx)
            }),
        });
    }

    fn unmark(&mut self) {
        self.cx.update(|window, cx| match &self.field {
            Field::Input(e) => e.update(cx, |f, cx| f.unmark_text(window, cx)),
            Field::Area(e) => e.update(cx, |f, cx| f.unmark_text(window, cx)),
        });
    }

    fn undo(&mut self) {
        self.cx.simulate_keystrokes(UNDO);
    }
}

fn for_both(cx: &mut TestAppContext, mut body: impl FnMut(&mut Harness)) {
    for kind in [Kind::Input, Kind::Area] {
        let mut h = Harness::open(cx, kind);
        body(&mut h);
    }
}

#[gpui::test]
fn marked_relative_range_after_surrogate_pair_prefix(cx: &mut TestAppContext) {
    for_both(cx, |h| {
        // "😀🚀 " is 2 + 2 + 1 = 5 UTF-16 units; "target" is 5..11.
        h.set_text("😀🚀 target end");
        h.set_selected_utf16(5..11);
        h.mark(None, "ab😀cd", None);
        assert_eq!(h.text(), "😀🚀 ab😀cd end", "{:?}", h.kind);
        assert_eq!(h.marked_utf16(), Some(5..11), "{:?}", h.kind);

        // Relative UTF-16 range 2..4 inside "ab😀cd" is the surrogate pair "😀" (value 7..9).
        h.mark(Some(2..4), "漢", None);
        assert_eq!(h.text(), "😀🚀 ab漢cd end", "{:?}", h.kind);
        assert_eq!(
            h.marked_utf16(),
            Some(7..8),
            "{:?}: only the new text stays marked",
            h.kind
        );
        assert_eq!(h.selected_utf16(), 8..8, "{:?}", h.kind);

        h.replace(None, "漢");
        assert_eq!(h.text(), "😀🚀 ab漢cd end", "{:?}", h.kind);
        assert_eq!(h.marked_utf16(), None, "{:?}", h.kind);

        h.undo();
        assert_eq!(
            h.text(),
            "😀🚀 target end",
            "{:?}: one undo reverts the whole composition",
            h.kind
        );
    });
}

#[gpui::test]
fn marked_partial_range_at_start_and_end_of_marked_text(cx: &mut TestAppContext) {
    for_both(cx, |h| {
        // Start of marked text.
        h.set_text("😀prefix tail");
        h.set_selected_utf16(2..8);
        h.mark(None, "123456", None);
        assert_eq!(h.marked_utf16(), Some(2..8), "{:?}", h.kind);

        h.mark(Some(0..2), "AB", None);
        assert_eq!(h.text(), "😀AB3456 tail", "{:?}", h.kind);
        assert_eq!(h.marked_utf16(), Some(2..4), "{:?}", h.kind);
        h.unmark();
        h.undo();
        assert_eq!(h.text(), "😀prefix tail", "{:?}", h.kind);

        // End of marked text.
        h.set_text("😀prefix tail");
        h.set_selected_utf16(2..8);
        h.mark(None, "123456", None);
        assert_eq!(h.marked_utf16(), Some(2..8), "{:?}", h.kind);

        h.mark(Some(4..6), "XY", None);
        assert_eq!(h.text(), "😀1234XY tail", "{:?}", h.kind);
        assert_eq!(h.marked_utf16(), Some(6..8), "{:?}", h.kind);
        h.unmark();
        h.undo();
        assert_eq!(h.text(), "😀prefix tail", "{:?}", h.kind);
    });
}

#[gpui::test]
fn marked_range_past_marked_text_is_clipped_to_value_end(cx: &mut TestAppContext) {
    for_both(cx, |h| {
        // "😀abXY" has 6 UTF-16 units; "ab" is 2..4.
        h.set_text("😀abXY");
        h.set_selected_utf16(2..4);
        h.mark(None, "ab", None);
        assert_eq!(h.marked_utf16(), Some(2..4), "{:?}", h.kind);

        // Relative 1..99 from marked start 2 is value 3..101, clipped to 3..6 ("bXY").
        h.mark(Some(1..99), "Z", None);
        assert_eq!(h.text(), "😀aZ", "{:?}", h.kind);
        assert_eq!(h.marked_utf16(), Some(3..4), "{:?}", h.kind);

        h.unmark();
        h.undo();
        assert_eq!(h.text(), "😀abXY", "{:?}", h.kind);
    });
}

#[gpui::test]
fn marked_with_no_range_replaces_entire_marked_text(cx: &mut TestAppContext) {
    for_both(cx, |h| {
        h.set_text("😀hello!");
        h.set_selected_utf16(2..7);
        h.mark(None, "kan", None);
        assert_eq!(h.text(), "😀kan!", "{:?}", h.kind);
        assert_eq!(h.marked_utf16(), Some(2..5), "{:?}", h.kind);

        h.mark(None, "kanji", None);
        assert_eq!(h.text(), "😀kanji!", "{:?}", h.kind);
        assert_eq!(h.marked_utf16(), Some(2..7), "{:?}", h.kind);
    });
}

#[gpui::test]
fn unmarked_with_explicit_range_replaces_value_range(cx: &mut TestAppContext) {
    for_both(cx, |h| {
        // "😀" (2) + "before " (7) = 9; "target" is 9..15; "after" is 16..21.
        h.set_text("😀before target after");
        h.set_selected_utf16(16..21);
        assert_eq!(h.marked_utf16(), None, "{:?}", h.kind);

        h.mark(Some(9..15), "NEW", None);
        assert_eq!(h.text(), "😀before NEW after", "{:?}", h.kind);
        assert_eq!(h.marked_utf16(), Some(9..12), "{:?}", h.kind);

        h.unmark();
        h.undo();
        assert_eq!(h.text(), "😀before target after", "{:?}", h.kind);
    });
}

#[gpui::test]
fn unmarked_with_no_range_replaces_selection(cx: &mut TestAppContext) {
    for_both(cx, |h| {
        h.set_text("😀hello world");
        h.set_selected_utf16(8..13);
        assert_eq!(h.marked_utf16(), None, "{:?}", h.kind);

        h.mark(None, "rust", None);
        assert_eq!(h.text(), "😀hello rust", "{:?}", h.kind);
        assert_eq!(h.marked_utf16(), Some(8..12), "{:?}", h.kind);
    });
}

#[gpui::test]
fn two_compositions_of_same_phrase_undo_in_one_step(cx: &mut TestAppContext) {
    for_both(cx, |h| {
        h.set_text("😀start ");
        h.set_selected_utf16(8..8);

        // Two composition updates carrying the exact same phrase, followed by commit.
        h.mark(None, "nihao", None);
        assert_eq!(h.text(), "😀start nihao", "{:?}", h.kind);
        assert_eq!(h.marked_utf16(), Some(8..13), "{:?}", h.kind);

        h.mark(Some(0..5), "nihao", None);
        assert_eq!(h.text(), "😀start nihao", "{:?}", h.kind);
        assert_eq!(h.marked_utf16(), Some(8..13), "{:?}", h.kind);

        h.replace(None, "nihao");
        assert_eq!(h.text(), "😀start nihao", "{:?}", h.kind);
        assert_eq!(h.marked_utf16(), None, "{:?}", h.kind);

        h.undo();
        assert_eq!(
            h.text(),
            "😀start ",
            "{:?}: one undo reverts the whole composition",
            h.kind
        );
    });
}

#[gpui::test]
fn composition_with_partial_replace_and_unmark_undoes_in_one_step(cx: &mut TestAppContext) {
    for_both(cx, |h| {
        h.set_text("😀base");
        h.set_selected_utf16(6..6);
        h.mark(None, "abcd", None);
        h.mark(Some(1..3), "XY", None);
        assert_eq!(h.text(), "😀baseaXYd", "{:?}", h.kind);
        assert_eq!(h.marked_utf16(), Some(7..9), "{:?}", h.kind);

        h.unmark();
        assert_eq!(h.marked_utf16(), None, "{:?}", h.kind);

        h.undo();
        assert_eq!(
            h.text(),
            "😀base",
            "{:?}: unmarking after partial range update creates one undo entry",
            h.kind
        );
    });
}

#[gpui::test]
fn replace_text_in_range_keeps_value_coordinates_while_marked(cx: &mut TestAppContext) {
    for_both(cx, |h| {
        // "😀" = 0..2, "AA" = 2..4, " " = 4..5, "BB" = 5..7, " CC" = 7..10.
        h.set_text("😀AA BB CC");
        h.set_selected_utf16(5..7);
        h.mark(None, "BB", None);
        assert_eq!(h.marked_utf16(), Some(5..7), "{:?}", h.kind);

        // replace_text_in_range must still interpret 2..4 in value coordinates ("AA").
        h.replace(Some(2..4), "XX");
        assert_eq!(h.text(), "😀XX BB CC", "{:?}", h.kind);
        assert_eq!(h.marked_utf16(), None, "{:?}", h.kind);
    });
}
