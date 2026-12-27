//! Contract tests for text-selection-p1 (YARD #149, #150, #151):
//! - #149: double-click and triple-click drags preserve word/line selection mode
//!   in `TextInput`, `TextArea`, `SelectableRichText`, and `Markdown`.
//! - #150: double-clicking the right half of a word's last letter (including
//!   Vietnamese words with diacritics) selects that word, not the following
//!   space or punctuation.
//! - #151: consecutive deletions in `TextInput` and `TextArea` group into one
//!   undo step when in the same direction, adjacent, and within the typing pause
//!   limit, while word deletions, cut, paste, direction changes, pauses, and
//!   subsequent typing stay separate steps.

#[allow(dead_code)]
#[path = "support/rich_text_selectable.rs"]
mod rich_text_support;

#[allow(dead_code)]
#[path = "support/text_area.rs"]
mod text_area_support;

use gpui::{
    AppContext, Bounds, ClipboardItem, Context, Entity, EntityInputHandler, FocusHandle, Focusable,
    InteractiveElement, IntoElement, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent,
    ParentElement, Pixels, Point, Render, Styled, TestAppContext, VisualTestContext, Window, div,
    point, px, size,
};
use rich_text_support::{SelectableFixture, range_of};
use std::{ops::Range, time::Duration};
use text_area_support::Fixture as TextAreaFixture;
use yard_ui::{
    Markdown, RichText, TextArea, TextInput, bind_rich_text_keys, bind_text_input_keys, v_flex,
};

#[cfg(target_os = "macos")]
mod keys {
    pub const PRIMARY: &str = "cmd";
    pub const WORD_BACKSPACE: &str = "alt-backspace";
    pub const SELECT_WORD_LEFT: &str = "alt-shift-left";
    pub const CUT: &str = "cmd-x";
    pub const PASTE: &str = "cmd-v";
    pub const UNDO: &str = "cmd-z";
}

#[cfg(not(target_os = "macos"))]
mod keys {
    pub const PRIMARY: &str = "ctrl";
    pub const WORD_BACKSPACE: &str = "ctrl-backspace";
    pub const SELECT_WORD_LEFT: &str = "ctrl-shift-left";
    pub const CUT: &str = "ctrl-x";
    pub const PASTE: &str = "ctrl-v";
    pub const UNDO: &str = "ctrl-z";
}

// `Editing` uses `std::time::Instant::now()` directly with a 1-second typing
// pause limit, so pause tests sleep slightly past 1 second.
const PAUSE_PAST_LIMIT: Duration = Duration::from_millis(1050);

fn byte_to_utf16(text: &str, byte: usize) -> usize {
    text[..byte].encode_utf16().count()
}

fn utf16_to_byte(text: &str, utf16: usize) -> usize {
    let mut units = 0;
    for (byte, ch) in text.char_indices() {
        if units >= utf16 {
            return byte;
        }
        units += ch.len_utf16();
    }
    text.len()
}

fn last_char_range(text: &str, word_range: Range<usize>) -> Range<usize> {
    let word = &text[word_range.clone()];
    let (local_start, _) = word
        .char_indices()
        .next_back()
        .expect("word must be non-empty");
    (word_range.start + local_start)..word_range.end
}

fn right_half_of(bounds: Bounds<Pixels>) -> Point<Pixels> {
    assert!(
        bounds.size.width > px(2.),
        "character bounds must be wide enough to hit its right half: {bounds:?}"
    );
    point(bounds.left() + bounds.size.width * 0.75, bounds.center().y)
}

fn press_multi_click_hold(visual: &mut VisualTestContext, at: Point<Pixels>, click_count: usize) {
    visual.simulate_mouse_move(at, None, Modifiers::default());
    visual.simulate_event(MouseDownEvent {
        position: at,
        modifiers: Modifiers::default(),
        button: MouseButton::Left,
        click_count,
        first_mouse: false,
    });
}

fn drag_move(visual: &mut VisualTestContext, to: Point<Pixels>) {
    visual.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::default());
}

fn release_left(visual: &mut VisualTestContext, at: Point<Pixels>, click_count: usize) {
    visual.simulate_event(MouseUpEvent {
        position: at,
        modifiers: Modifiers::default(),
        button: MouseButton::Left,
        click_count,
    });
}

fn double_click_at(visual: &mut VisualTestContext, at: Point<Pixels>) {
    press_multi_click_hold(visual, at, 2);
    release_left(visual, at, 2);
}

fn settle_frames(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    visual.run_until_parked();
}

// ---------------------------------------------------------------------------
// Minimal TextInput fixture
// ---------------------------------------------------------------------------

struct InputHost {
    input: Entity<TextInput>,
    width: Pixels,
}

impl Render for InputHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        v_flex().size_full().child(
            div()
                .debug_selector(|| "P1_INPUT".into())
                .w(self.width)
                .child(self.input.clone()),
        )
    }
}

struct InputFixture {
    input: Entity<TextInput>,
    visual: VisualTestContext,
}

impl InputFixture {
    fn open(cx: &mut TestAppContext, width: f32) -> Self {
        cx.update(|cx| {
            yard_ui::init(cx);
            bind_text_input_keys(cx);
        });
        let window = cx.open_window(size(px(width.max(640.)), px(240.)), move |window, cx| {
            InputHost {
                input: cx.new(|cx| TextInput::new(window, cx)),
                width: px(width),
            }
        });
        let input = window
            .root(cx)
            .expect("input window root")
            .read_with(cx, |host, _| host.input.clone());
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        visual.update(|window, cx| {
            window.activate_window();
            input.focus_handle(cx).focus(window, cx);
        });
        settle_frames(&mut visual);
        Self { input, visual }
    }

    fn set_text(&mut self, text: &str) {
        self.input
            .update(&mut self.visual, |input, cx| input.set_text(text, cx));
        settle_frames(&mut self.visual);
    }

    fn text(&mut self) -> String {
        self.input
            .read_with(&self.visual, |input, _| input.text().to_owned())
    }

    fn selection_bytes(&mut self) -> Range<usize> {
        let text = self.text();
        let range_utf16 = self.visual.update(|window, cx| {
            self.input.update(cx, |input, cx| {
                input
                    .selected_text_range(false, window, cx)
                    .expect("TextInput reports selection")
                    .range
            })
        });
        utf16_to_byte(&text, range_utf16.start)..utf16_to_byte(&text, range_utf16.end)
    }

    fn selected_text(&mut self) -> String {
        let text = self.text();
        let range = self.selection_bytes();
        text[range].to_owned()
    }

    fn bounds_for_bytes(&mut self, byte_range: Range<usize>) -> Bounds<Pixels> {
        let text = self.text();
        let wrapper = self
            .visual
            .debug_bounds("P1_INPUT")
            .expect("P1_INPUT draws");
        let utf16 = byte_to_utf16(&text, byte_range.start)..byte_to_utf16(&text, byte_range.end);
        self.visual
            .update(|window, cx| {
                self.input.update(cx, |input, cx| {
                    input.bounds_for_range(utf16, wrapper, window, cx)
                })
            })
            .expect("TextInput reports bounds for range")
    }

    fn index_at_utf16(&mut self, point: Point<Pixels>) -> usize {
        self.visual
            .update(|window, cx| {
                self.input.update(cx, |input, cx| {
                    input.character_index_for_point(point, window, cx)
                })
            })
            .expect("TextInput maps point to character index")
    }

    fn keys(&mut self, seq: &str) {
        self.visual.simulate_keystrokes(seq);
    }

    fn paste(&mut self, text: &str) {
        self.visual
            .write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
        self.keys(keys::PASTE);
    }
}

// ---------------------------------------------------------------------------
// Minimal Markdown fixture
// ---------------------------------------------------------------------------

struct MarkdownHost {
    markdown: Entity<Markdown>,
    width: Pixels,
    focus: FocusHandle,
}

impl Render for MarkdownHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .p_4()
            .track_focus(&self.focus)
            .child(div().w(self.width).child(self.markdown.clone()))
            .child(yard_ui::render_menu_overlay(&self.focus, window, cx))
    }
}

struct MarkdownFixture {
    markdown: Entity<Markdown>,
    visual: VisualTestContext,
}

impl MarkdownFixture {
    fn open(cx: &mut TestAppContext, width: f32, source: &str) -> Self {
        cx.update(|cx| {
            yard_settings::init(cx);
            yard_i18n::init(cx);
            yard_ui::init(cx);
            yard_ui::register_text_menu_provider(cx);
            bind_rich_text_keys(cx);
            yard_i18n::set_system_locale_for_tests(cx, Some("en"));
        });
        let owned = source.to_owned();
        let window = cx.open_window(size(px(width.max(640.)), px(480.)), move |window, cx| {
            MarkdownHost {
                markdown: cx.new(|cx| Markdown::new(owned.as_str(), window, cx).label("Doc")),
                width: px(width),
                focus: cx.focus_handle(),
            }
        });
        let markdown = window
            .root(cx)
            .expect("markdown window root")
            .read_with(cx, |host, _| host.markdown.clone());
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        let focus = visual.read(|cx| markdown.focus_handle(cx));
        visual.update(|window, cx| {
            window.activate_window();
            focus.focus(window, cx);
        });
        settle_frames(&mut visual);
        Self { markdown, visual }
    }

    fn plain_text(&self) -> String {
        self.markdown
            .read_with(&self.visual, |md, _| md.plain_text().to_owned())
    }

    fn bounds_for_bytes(&self, range: Range<usize>) -> Bounds<Pixels> {
        let boxes = self
            .markdown
            .read_with(&self.visual, |md, _| md.bounds_for_bytes(range.clone()));
        assert!(
            !boxes.is_empty(),
            "expected layout bounds for byte range {range:?} in {:?}",
            self.plain_text()
        );
        boxes[0]
    }

    fn copy_selected(&mut self) -> Option<String> {
        const SENTINEL: &str = "__P1_SENTINEL__";
        self.visual
            .write_to_clipboard(ClipboardItem::new_string(SENTINEL.to_owned()));
        self.visual
            .simulate_keystrokes(&format!("{}-c", keys::PRIMARY));
        settle_frames(&mut self.visual);
        self.visual
            .read_from_clipboard()
            .and_then(|item| item.text())
            .filter(|value| value != SENTINEL)
    }
}

// ===========================================================================
// #149: double-click and triple-click drags preserve word / line selection
// ===========================================================================

#[gpui::test]
fn text_input_double_click_drag_keeps_word_mode(cx: &mut TestAppContext) {
    let mut f = InputFixture::open(cx, 480.);
    let text = "alpha beta gamma";
    f.set_text(text);

    let alpha = range_of(text, "alpha");
    let beta = range_of(text, "beta");
    let gamma = range_of(text, "gamma");

    let start = f.bounds_for_bytes(beta.clone()).center();
    let nudge = point(start.x + px(1.), start.y);
    let in_gamma = f.bounds_for_bytes(gamma.clone()).center();
    let in_alpha = f.bounds_for_bytes(alpha.clone()).center();

    press_multi_click_hold(&mut f.visual, start, 2);
    assert_eq!(f.selected_text(), "beta");

    drag_move(&mut f.visual, nudge);
    assert_eq!(
        f.selected_text(),
        "beta",
        "1 px drag after double-click must keep the whole word selected"
    );

    drag_move(&mut f.visual, in_gamma);
    assert_eq!(
        f.selected_text(),
        "beta gamma",
        "dragging forward into the next word must select both words whole"
    );

    drag_move(&mut f.visual, in_alpha);
    release_left(&mut f.visual, in_alpha, 2);
    assert_eq!(
        f.selected_text(),
        "alpha beta",
        "dragging back past the start must keep the first word and extend backward by whole words"
    );
}

#[gpui::test]
fn single_click_after_a_word_drag_selects_by_character(cx: &mut TestAppContext) {
    let mut f = InputFixture::open(cx, 480.);
    f.set_text("alpha beta gamma");
    let alpha = f.bounds_for_bytes(0..5).center();
    let beta = f.bounds_for_bytes(6..10).center();
    press_multi_click_hold(&mut f.visual, alpha, 2);
    drag_move(&mut f.visual, beta);
    release_left(&mut f.visual, beta, 2);
    assert_eq!(f.selected_text(), "alpha beta");

    let start = f.bounds_for_bytes(12..12).center();
    let end = f.bounds_for_bytes(14..14).center();
    press_multi_click_hold(&mut f.visual, start, 1);
    assert_eq!(f.selection_bytes(), 12..12);
    drag_move(&mut f.visual, end);
    release_left(&mut f.visual, end, 1);
    assert_eq!(f.selected_text(), "am");
}

#[gpui::test]
fn text_input_triple_click_drag_keeps_whole_text(cx: &mut TestAppContext) {
    let mut f = InputFixture::open(cx, 480.);
    let text = "alpha beta gamma";
    f.set_text(text);

    let alpha = range_of(text, "alpha");
    let beta = range_of(text, "beta");
    let gamma = range_of(text, "gamma");

    let start = f.bounds_for_bytes(beta).center();
    let nudge = point(start.x + px(1.), start.y);
    let in_gamma = f.bounds_for_bytes(gamma).center();
    let in_alpha = f.bounds_for_bytes(alpha).center();

    press_multi_click_hold(&mut f.visual, start, 3);
    assert_eq!(
        f.selected_text(),
        text,
        "triple-click in a single-line TextInput must select the whole text"
    );

    drag_move(&mut f.visual, nudge);
    assert_eq!(
        f.selected_text(),
        text,
        "1 px drag after triple-click in TextInput must keep the whole text selected"
    );

    drag_move(&mut f.visual, in_gamma);
    assert_eq!(
        f.selected_text(),
        text,
        "dragging forward after triple-click in TextInput must keep the whole text selected"
    );

    drag_move(&mut f.visual, in_alpha);
    release_left(&mut f.visual, in_alpha, 3);
    assert_eq!(
        f.selected_text(),
        text,
        "dragging backward after triple-click in TextInput must keep the whole text selected"
    );
}

#[gpui::test]
fn text_area_double_click_drag_keeps_word_mode(cx: &mut TestAppContext) {
    let mut f = TextAreaFixture::new(cx, 480., Some(4), false);
    let text = "alpha beta gamma";
    f.set_text(text);

    let alpha = range_of(text, "alpha");
    let beta = range_of(text, "beta");
    let gamma = range_of(text, "gamma");

    let start = f.bounds(beta.clone()).center();
    let nudge = point(start.x + px(1.), start.y);
    let in_gamma = f.bounds(gamma.clone()).center();
    let in_alpha = f.bounds(alpha.clone()).center();

    press_multi_click_hold(&mut f.cx, start, 2);
    assert_eq!(f.read(TextArea::selection), beta.clone());

    drag_move(&mut f.cx, nudge);
    assert_eq!(
        f.read(TextArea::selection),
        beta.clone(),
        "1 px drag after double-click must keep the whole word selected"
    );

    drag_move(&mut f.cx, in_gamma);
    assert_eq!(
        f.read(TextArea::selection),
        beta.start..gamma.end,
        "dragging forward into the next word must select both words whole"
    );

    drag_move(&mut f.cx, in_alpha);
    release_left(&mut f.cx, in_alpha, 2);
    assert_eq!(
        f.read(TextArea::selection),
        alpha.start..beta.end,
        "dragging back past the start must keep the first word and extend backward by whole words"
    );
}

#[gpui::test]
fn text_area_triple_click_drag_selects_whole_lines(cx: &mut TestAppContext) {
    let mut f = TextAreaFixture::new(cx, 480., Some(5), false);
    let text = "first line alpha\nsecond line beta\nthird line gamma";
    f.set_text(text);

    let line1 = range_of(text, "first line alpha");
    let line2 = range_of(text, "second line beta");
    let line2_mid = range_of(text, "line beta");

    let start = f.bounds(range_of(text, "line alpha")).center();
    let target = f.bounds(line2_mid).center();
    assert!(
        target.y > start.y,
        "target {target:?} must be on the next line below {start:?}"
    );

    press_multi_click_hold(&mut f.cx, start, 3);
    assert_eq!(f.read(TextArea::selection), line1.clone());

    drag_move(&mut f.cx, target);
    release_left(&mut f.cx, target, 3);
    assert_eq!(
        f.read(TextArea::selection),
        line1.start..line2.end,
        "triple-click followed by a drag down one line must select both lines whole"
    );
}

#[gpui::test]
fn text_area_triple_click_on_empty_line_excludes_the_newline(cx: &mut TestAppContext) {
    let mut f = TextAreaFixture::new(cx, 480., Some(4), false);
    f.set_text("first\n\nthird");
    let empty = f.bounds(6..6).center();
    press_multi_click_hold(&mut f.cx, empty, 3);
    assert_eq!(f.read(TextArea::selection), 6..6);

    let third = f.bounds(8..9).center();
    drag_move(&mut f.cx, third);
    release_left(&mut f.cx, third, 3);
    assert_eq!(f.read(TextArea::selection), 6..12);
}

#[gpui::test]
fn rich_text_word_drag_across_a_link_selects_whole_words(cx: &mut TestAppContext) {
    let content = RichText::new()
        .text("before alpha ")
        .link("guide", "https://example.com/guide")
        .text(" gamma after")
        .on_link(|_, _, _| panic!("drag must not open a link"));
    let mut f = SelectableFixture::open_content(cx, 480., content);
    let plain = f.plain_text();
    let alpha = f.point_at_byte(range_of(&plain, "alpha").start + 2);
    let link = f.point_at_byte(range_of(&plain, "guide").start + 2);
    let gamma = f.point_at_byte(range_of(&plain, "gamma").start + 2);
    press_multi_click_hold(&mut f.visual, alpha, 2);
    drag_move(&mut f.visual, link);
    assert_eq!(f.selected_text(), "alpha guide");
    drag_move(&mut f.visual, gamma);
    release_left(&mut f.visual, gamma, 2);
    assert_eq!(f.selected_text(), "alpha guide gamma");
}

#[gpui::test]
fn rich_text_double_click_drag_keeps_word_mode(cx: &mut TestAppContext) {
    let mut f = SelectableFixture::open_content(cx, 480., RichText::new().text("alpha beta gamma"));
    let plain = f.plain_text();

    let alpha = range_of(&plain, "alpha");
    let beta = range_of(&plain, "beta");
    let gamma = range_of(&plain, "gamma");

    let start = f.bounds_for_bytes(beta.clone())[0].center();
    let nudge = point(start.x + px(1.), start.y);
    let in_gamma = f.bounds_for_bytes(gamma.clone())[0].center();
    let in_alpha = f.bounds_for_bytes(alpha.clone())[0].center();

    press_multi_click_hold(&mut f.visual, start, 2);
    assert_eq!(f.selected_text(), "beta");

    drag_move(&mut f.visual, nudge);
    assert_eq!(
        f.selected_text(),
        "beta",
        "1 px drag after double-click must keep the whole word selected"
    );

    drag_move(&mut f.visual, in_gamma);
    assert_eq!(
        f.selected_text(),
        "beta gamma",
        "dragging forward into the next word must select both words whole"
    );

    drag_move(&mut f.visual, in_alpha);
    release_left(&mut f.visual, in_alpha, 2);
    assert_eq!(
        f.selected_text(),
        "alpha beta",
        "dragging back past the start must keep the first word and extend backward by whole words"
    );
}

#[gpui::test]
fn rich_text_triple_click_drag_selects_whole_lines(cx: &mut TestAppContext) {
    let content = RichText::new().text("first line alpha\nsecond line beta\nthird line gamma");
    let mut f = SelectableFixture::open_content(cx, 480., content);
    let plain = f.plain_text();

    let line1 = range_of(&plain, "first line alpha");
    let line2 = range_of(&plain, "second line beta");

    let start = f.bounds_for_bytes(range_of(&plain, "line alpha"))[0].center();
    let target = f.bounds_for_bytes(range_of(&plain, "line beta"))[0].center();
    assert!(
        target.y > start.y,
        "target {target:?} must be on the next line below {start:?}"
    );

    press_multi_click_hold(&mut f.visual, start, 3);
    assert_eq!(f.selection(), line1.clone());

    drag_move(&mut f.visual, target);
    release_left(&mut f.visual, target, 3);
    assert_eq!(
        f.selection(),
        line1.start..line2.end,
        "triple-click followed by a drag down one line must select both lines whole"
    );
}

#[gpui::test]
fn markdown_double_click_drag_keeps_word_mode(cx: &mut TestAppContext) {
    let mut f = MarkdownFixture::open(cx, 480., "alpha beta gamma");
    let plain = f.plain_text();

    let alpha = range_of(&plain, "alpha");
    let beta = range_of(&plain, "beta");
    let gamma = range_of(&plain, "gamma");

    let start = f.bounds_for_bytes(beta).center();
    let nudge = point(start.x + px(1.), start.y);
    let in_gamma = f.bounds_for_bytes(gamma).center();
    let in_alpha = f.bounds_for_bytes(alpha).center();

    press_multi_click_hold(&mut f.visual, start, 2);
    settle_frames(&mut f.visual);
    assert_eq!(f.copy_selected().as_deref(), Some("beta"));

    drag_move(&mut f.visual, nudge);
    settle_frames(&mut f.visual);
    assert_eq!(
        f.copy_selected().as_deref(),
        Some("beta"),
        "1 px drag after double-click must keep the whole word selected"
    );

    drag_move(&mut f.visual, in_gamma);
    settle_frames(&mut f.visual);
    assert_eq!(
        f.copy_selected().as_deref(),
        Some("beta gamma"),
        "dragging forward into the next word must select both words whole"
    );

    drag_move(&mut f.visual, in_alpha);
    release_left(&mut f.visual, in_alpha, 2);
    settle_frames(&mut f.visual);
    assert_eq!(
        f.copy_selected().as_deref(),
        Some("alpha beta"),
        "dragging back past the start must keep the first word and extend backward by whole words"
    );
}

#[gpui::test]
fn markdown_triple_click_drag_selects_whole_lines(cx: &mut TestAppContext) {
    // In Markdown, triple-click selects one line inside a code block (and the
    // whole block for paragraphs/headings).
    let source = "```\nfirst line alpha\nsecond line beta\nthird line gamma\n```";
    let mut f = MarkdownFixture::open(cx, 480., source);
    let plain = f.plain_text();

    let start = f.bounds_for_bytes(range_of(&plain, "line alpha")).center();
    let target = f.bounds_for_bytes(range_of(&plain, "line beta")).center();
    assert!(
        target.y > start.y,
        "target {target:?} must be on the next line below {start:?}"
    );

    press_multi_click_hold(&mut f.visual, start, 3);
    settle_frames(&mut f.visual);
    assert_eq!(f.copy_selected().as_deref(), Some("first line alpha"));

    drag_move(&mut f.visual, target);
    release_left(&mut f.visual, target, 3);
    settle_frames(&mut f.visual);
    assert_eq!(
        f.copy_selected().as_deref(),
        Some("first line alpha\nsecond line beta"),
        "triple-click followed by a drag down one line must select both lines whole"
    );
}

#[gpui::test]
fn markdown_triple_click_drag_selects_whole_paragraphs(cx: &mut TestAppContext) {
    let source = "first paragraph alpha\n\nsecond paragraph beta\n\nthird paragraph gamma";
    let mut f = MarkdownFixture::open(cx, 480., source);
    let plain = f.plain_text();

    let start = f
        .bounds_for_bytes(range_of(&plain, "paragraph alpha"))
        .center();
    let target = f
        .bounds_for_bytes(range_of(&plain, "paragraph beta"))
        .center();
    assert!(
        target.y > start.y,
        "target {target:?} must be in the next paragraph below {start:?}"
    );

    press_multi_click_hold(&mut f.visual, start, 3);
    settle_frames(&mut f.visual);
    assert_eq!(f.copy_selected().as_deref(), Some("first paragraph alpha"));

    drag_move(&mut f.visual, target);
    release_left(&mut f.visual, target, 3);
    settle_frames(&mut f.visual);
    assert_eq!(
        f.copy_selected().as_deref(),
        Some("first paragraph alpha\n\nsecond paragraph beta"),
        "triple-click on a paragraph followed by a drag into the next paragraph must select both blocks whole"
    );
}

// ===========================================================================
// #150: double-clicking the right half of a word's last letter selects the word
// ===========================================================================

const RIGHT_HALF_TEXT: &str = "hello world, tiếng việt nam việt, thế ";
const RIGHT_HALF_WORDS: [&str; 4] = ["hello", "world", "việt", "thế"];

fn assert_word_cases_in_input(f: &mut InputFixture, words: &[(&str, usize)]) {
    let text = f.text();
    for &(word, occurrence) in words {
        let word_range = occurrence..occurrence + word.len();
        let last = last_char_range(&text, word_range.clone());
        let target = right_half_of(f.bounds_for_bytes(last));
        assert_eq!(
            f.index_at_utf16(target),
            byte_to_utf16(&text, word_range.end),
            "right half of last letter of {word:?} (at {occurrence}) must round to its end"
        );
        double_click_at(&mut f.visual, target);
        assert_eq!(
            f.selected_text(),
            word,
            "double-clicking the right half of the last letter of {word:?} (at {occurrence}) must select the word, not what follows"
        );
    }
}

#[gpui::test]
fn text_input_double_click_right_half_of_last_letter_selects_word(cx: &mut TestAppContext) {
    let mut f = InputFixture::open(cx, 560.);
    f.set_text(RIGHT_HALF_TEXT);
    let words = [
        ("hello", RIGHT_HALF_TEXT.find("hello").unwrap()),
        ("world", RIGHT_HALF_TEXT.find("world").unwrap()),
        ("việt", RIGHT_HALF_TEXT.find("việt ").unwrap()),
        ("việt", RIGHT_HALF_TEXT.find("việt,").unwrap()),
        ("thế", RIGHT_HALF_TEXT.find("thế ").unwrap()),
    ];
    assert_word_cases_in_input(&mut f, &words);
}

#[gpui::test]
fn text_area_double_click_right_half_of_last_letter_selects_word(cx: &mut TestAppContext) {
    let mut f = TextAreaFixture::new(cx, 560., Some(4), false);
    f.set_text(RIGHT_HALF_TEXT);
    let words = [
        ("hello", RIGHT_HALF_TEXT.find("hello").unwrap()),
        ("world", RIGHT_HALF_TEXT.find("world").unwrap()),
        ("việt", RIGHT_HALF_TEXT.find("việt ").unwrap()),
        ("việt", RIGHT_HALF_TEXT.find("việt,").unwrap()),
        ("thế", RIGHT_HALF_TEXT.find("thế ").unwrap()),
    ];
    for (word, start) in words {
        let word_range = start..start + word.len();
        let last = last_char_range(RIGHT_HALF_TEXT, word_range.clone());
        let utf16_last =
            byte_to_utf16(RIGHT_HALF_TEXT, last.start)..byte_to_utf16(RIGHT_HALF_TEXT, last.end);
        let target = right_half_of(f.bounds(utf16_last));
        assert_eq!(
            f.index_at(target),
            Some(byte_to_utf16(RIGHT_HALF_TEXT, word_range.end)),
            "right half of last letter of {word:?} (at {start}) must round to its end"
        );
        double_click_at(&mut f.cx, target);
        let sel = f.read(TextArea::selection);
        assert_eq!(
            &RIGHT_HALF_TEXT[sel], word,
            "double-clicking the right half of the last letter of {word:?} (at {start}) must select the word, not what follows"
        );
    }
}

#[gpui::test]
fn rich_text_double_click_right_half_of_last_letter_selects_word(cx: &mut TestAppContext) {
    let mut f = SelectableFixture::open_content(cx, 560., RichText::new().text(RIGHT_HALF_TEXT));
    let plain = f.plain_text();
    let words = [
        (RIGHT_HALF_WORDS[0], plain.find("hello").unwrap()),
        (RIGHT_HALF_WORDS[1], plain.find("world").unwrap()),
        (RIGHT_HALF_WORDS[2], plain.find("việt ").unwrap()),
        (RIGHT_HALF_WORDS[2], plain.find("việt,").unwrap()),
        (RIGHT_HALF_WORDS[3], plain.find("thế ").unwrap()),
    ];
    for (word, start) in words {
        let word_range = start..start + word.len();
        let last = last_char_range(&plain, word_range);
        let target = right_half_of(f.bounds_for_bytes(last)[0]);
        double_click_at(&mut f.visual, target);
        settle_frames(&mut f.visual);
        assert_eq!(
            f.selected_text(),
            word,
            "double-clicking the right half of the last letter of {word:?} (at {start}) must select the word, not what follows"
        );
    }
}

#[gpui::test]
fn markdown_double_click_right_half_of_last_letter_selects_word(cx: &mut TestAppContext) {
    let mut f = MarkdownFixture::open(cx, 560., RIGHT_HALF_TEXT);
    let plain = f.plain_text();
    let words = [
        ("hello", plain.find("hello").unwrap()),
        ("world", plain.find("world").unwrap()),
        ("việt", plain.find("việt ").unwrap()),
        ("việt", plain.find("việt,").unwrap()),
        ("thế", plain.find("thế").unwrap()),
    ];
    for (word, start) in words {
        let word_range = start..start + word.len();
        let last = last_char_range(&plain, word_range);
        let target = right_half_of(f.bounds_for_bytes(last));
        double_click_at(&mut f.visual, target);
        settle_frames(&mut f.visual);
        assert_eq!(
            f.copy_selected().as_deref(),
            Some(word),
            "double-clicking the right half of the last letter of {word:?} (at {start}) must select the word, not what follows"
        );
    }
}

// ===========================================================================
// #151: undo grouping for deletions in TextInput and TextArea
// ===========================================================================

#[gpui::test]
fn text_input_100_quick_backspaces_undo_in_one_step(cx: &mut TestAppContext) {
    let mut f = InputFixture::open(cx, 480.);
    let original = "0123456789".repeat(10);
    f.set_text(&original);
    for _ in 0..100 {
        f.keys("backspace");
    }
    assert_eq!(f.text(), "");
    f.keys(keys::UNDO);
    assert_eq!(
        f.text(),
        original,
        "100 quick Backspaces must undo in a single step"
    );
}

#[gpui::test]
fn text_area_100_quick_backspaces_undo_in_one_step(cx: &mut TestAppContext) {
    let mut f = TextAreaFixture::new(cx, 480., Some(4), false);
    let original = "0123456789".repeat(10);
    f.set_text(&original);
    for _ in 0..100 {
        f.keys("backspace");
    }
    assert_eq!(f.text(), "");
    assert_eq!(
        f.read(TextArea::undo_len),
        1,
        "100 quick Backspaces must produce one undo group"
    );
    f.shortcut("z");
    assert_eq!(
        f.text(),
        original,
        "100 quick Backspaces must undo in a single step"
    );
}

#[gpui::test]
fn text_input_redo_reapplies_the_entire_deletion_group(cx: &mut TestAppContext) {
    let mut f = InputFixture::open(cx, 480.);
    f.set_text("abcdef");
    f.keys("backspace backspace backspace");
    assert_eq!(f.text(), "abc");
    f.keys(keys::UNDO);
    assert_eq!(f.text(), "abcdef");
    f.keys(&format!("{}-shift-z", keys::PRIMARY));
    assert_eq!(f.text(), "abc");
}

#[gpui::test]
fn text_area_grouped_backspaces_preserve_prior_history_and_redo_together(cx: &mut TestAppContext) {
    let mut f = TextAreaFixture::new(cx, 480., Some(4), false);
    f.cx.simulate_input("earlier");
    let suffix = "0123456789".repeat(10);
    f.paste(&suffix);
    let original = format!("earlier{suffix}");
    assert_eq!(f.text(), original);
    assert_eq!(f.read(TextArea::undo_len), 2);

    for _ in 0..100 {
        f.keys("backspace");
    }
    assert_eq!(f.text(), "earlier");
    assert_eq!(f.read(TextArea::undo_len), 3);
    f.shortcut("z");
    assert_eq!(f.text(), original);
    f.shortcut("shift-z");
    assert_eq!(f.text(), "earlier");
    f.shortcut("z");
    assert_eq!(f.text(), original);
    f.shortcut("z");
    assert_eq!(f.text(), "earlier");
    f.shortcut("z");
    assert_eq!(f.text(), "");
}

#[gpui::test]
fn text_input_backspaces_separated_by_pause_make_two_undo_steps(cx: &mut TestAppContext) {
    let mut f = InputFixture::open(cx, 480.);
    f.set_text("abcd");
    f.keys("backspace");
    assert_eq!(f.text(), "abc");
    std::thread::sleep(PAUSE_PAST_LIMIT);
    f.keys("backspace");
    assert_eq!(f.text(), "ab");
    f.keys(keys::UNDO);
    assert_eq!(f.text(), "abc");
    f.keys(keys::UNDO);
    assert_eq!(f.text(), "abcd");
}

#[gpui::test]
fn text_area_backspaces_separated_by_pause_make_two_undo_steps(cx: &mut TestAppContext) {
    let mut f = TextAreaFixture::new(cx, 480., Some(4), false);
    f.set_text("abcd");
    f.keys("backspace");
    assert_eq!(f.text(), "abc");
    std::thread::sleep(PAUSE_PAST_LIMIT);
    f.keys("backspace");
    assert_eq!(f.text(), "ab");
    assert_eq!(f.read(TextArea::undo_len), 2);
    f.shortcut("z");
    assert_eq!(f.text(), "abc");
    f.shortcut("z");
    assert_eq!(f.text(), "abcd");
}

#[gpui::test]
fn text_input_backspace_then_delete_make_two_undo_steps(cx: &mut TestAppContext) {
    let mut f = InputFixture::open(cx, 480.);
    f.set_text("abcd");
    f.keys("left");
    f.keys("backspace");
    assert_eq!(f.text(), "abd");
    f.keys("delete");
    assert_eq!(f.text(), "ab");
    f.keys(keys::UNDO);
    assert_eq!(f.text(), "abd");
    f.keys(keys::UNDO);
    assert_eq!(f.text(), "abcd");
}

#[gpui::test]
fn text_area_backspace_then_delete_make_two_undo_steps(cx: &mut TestAppContext) {
    let mut f = TextAreaFixture::new(cx, 480., Some(4), false);
    f.set_text("abcd");
    f.keys("left");
    f.keys("backspace");
    assert_eq!(f.text(), "abd");
    f.keys("delete");
    assert_eq!(f.text(), "ab");
    assert_eq!(f.read(TextArea::undo_len), 2);
    f.shortcut("z");
    assert_eq!(f.text(), "abd");
    f.shortcut("z");
    assert_eq!(f.text(), "abcd");
}

#[gpui::test]
fn text_input_word_delete_cut_and_paste_stay_separate_undo_steps(cx: &mut TestAppContext) {
    let mut f = InputFixture::open(cx, 480.);
    f.set_text("one two!");
    f.keys("backspace backspace");
    assert_eq!(f.text(), "one tw");
    f.keys(keys::WORD_BACKSPACE);
    assert_eq!(f.text(), "one ");
    f.paste("THREE");
    assert_eq!(f.text(), "one THREE");
    f.keys(keys::SELECT_WORD_LEFT);
    f.keys(keys::CUT);
    assert_eq!(f.text(), "one ");

    f.keys(keys::UNDO);
    assert_eq!(f.text(), "one THREE", "cut stays its own undo step");
    f.keys(keys::UNDO);
    assert_eq!(f.text(), "one ", "paste stays its own undo step");
    f.keys(keys::UNDO);
    assert_eq!(f.text(), "one tw", "word delete stays its own undo step");
    f.keys(keys::UNDO);
    assert_eq!(
        f.text(),
        "one two!",
        "the preceding quick Backspaces undo together as one step"
    );
}

#[gpui::test]
fn text_area_word_delete_cut_and_paste_stay_separate_undo_steps(cx: &mut TestAppContext) {
    let mut f = TextAreaFixture::new(cx, 480., Some(4), false);
    f.set_text("one two!");
    f.keys("backspace backspace");
    assert_eq!(f.text(), "one tw");
    f.keys(keys::WORD_BACKSPACE);
    assert_eq!(f.text(), "one ");
    f.paste("THREE");
    assert_eq!(f.text(), "one THREE");
    f.keys(keys::SELECT_WORD_LEFT);
    f.keys(keys::CUT);
    assert_eq!(f.text(), "one ");
    assert_eq!(f.read(TextArea::undo_len), 4);

    f.shortcut("z");
    assert_eq!(f.text(), "one THREE", "cut stays its own undo step");
    f.shortcut("z");
    assert_eq!(f.text(), "one ", "paste stays its own undo step");
    f.shortcut("z");
    assert_eq!(f.text(), "one tw", "word delete stays its own undo step");
    f.shortcut("z");
    assert_eq!(
        f.text(),
        "one two!",
        "the preceding quick Backspaces undo together as one step"
    );
}

#[gpui::test]
fn text_input_typing_after_deleting_starts_new_undo_step(cx: &mut TestAppContext) {
    let mut f = InputFixture::open(cx, 480.);
    f.set_text("abcd");
    f.keys("backspace backspace");
    assert_eq!(f.text(), "ab");
    f.visual.simulate_input("XY");
    assert_eq!(f.text(), "abXY");
    f.keys(keys::UNDO);
    assert_eq!(
        f.text(),
        "ab",
        "typing after deleting must start a new undo step"
    );
    f.keys(keys::UNDO);
    assert_eq!(
        f.text(),
        "abcd",
        "the quick Backspaces before typing must undo as one step"
    );
}

#[gpui::test]
fn text_area_typing_after_deleting_starts_new_undo_step(cx: &mut TestAppContext) {
    let mut f = TextAreaFixture::new(cx, 480., Some(4), false);
    f.set_text("abcd");
    f.keys("backspace backspace");
    assert_eq!(f.text(), "ab");
    f.cx.simulate_input("XY");
    assert_eq!(f.text(), "abXY");
    assert_eq!(f.read(TextArea::undo_len), 2);
    f.shortcut("z");
    assert_eq!(
        f.text(),
        "ab",
        "typing after deleting must start a new undo step"
    );
    f.shortcut("z");
    assert_eq!(
        f.text(),
        "abcd",
        "the quick Backspaces before typing must undo as one step"
    );
}

#[gpui::test]
fn text_input_quick_forward_deletes_undo_in_one_step(cx: &mut TestAppContext) {
    let mut f = InputFixture::open(cx, 480.);
    f.set_text("abcdefghij");
    f.keys("home");
    #[cfg(target_os = "macos")]
    f.keys("cmd-left");
    for _ in 0..10 {
        f.keys("delete");
    }
    assert_eq!(f.text(), "");
    f.keys(keys::UNDO);
    assert_eq!(
        f.text(),
        "abcdefghij",
        "10 quick forward Deletes must undo in a single step"
    );
}

#[gpui::test]
fn text_area_quick_forward_deletes_undo_in_one_step(cx: &mut TestAppContext) {
    let mut f = TextAreaFixture::new(cx, 480., Some(4), false);
    f.set_text("abcdefghij");
    #[cfg(target_os = "macos")]
    f.keys("cmd-up");
    #[cfg(not(target_os = "macos"))]
    f.keys("ctrl-home");
    for _ in 0..10 {
        f.keys("delete");
    }
    assert_eq!(f.text(), "");
    assert_eq!(f.read(TextArea::undo_len), 1);
    f.shortcut("z");
    assert_eq!(
        f.text(),
        "abcdefghij",
        "10 quick forward Deletes must undo in a single step"
    );
}
