//! Contract tests for `c4-text-delete` (YARD #114/#115 slice 5, #191 items 1 and 8):
//! deletion ranges, word/line deletion keys, undo restoration, masked rules,
//! read-only/disabled/no-op behaviour, clipboard alternate keys, and soft-wrap caret row.

#[cfg(not(target_os = "macos"))]
use gpui::ClipboardItem;
use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Entity, EntityInputHandler as _,
    FocusHandle, Focusable, InteractiveElement as _, IntoElement, KeyUpEvent, Keystroke,
    ParentElement as _, Pixels, Render, Styled as _, TestAppContext, UTF16Selection,
    VisualTestContext, Window, div, px, size,
};
use std::{cell::Cell, cell::RefCell, ops::Range, rc::Rc};
use theme::ActiveTheme as _;
use unicode_segmentation::UnicodeSegmentation;
use yard_ui::{
    Affinity, CompletionItem, CompletionProvider, CompletionQuery, CompletionResult,
    StaticCompletions, TextArea, TextInput, TextInputEvent, bind_text_area_keys,
    bind_text_input_keys, v_flex,
};

#[cfg(target_os = "macos")]
const WORD_BACKWARD_DELETE: &str = "alt-backspace";
#[cfg(not(target_os = "macos"))]
const WORD_BACKWARD_DELETE: &str = "ctrl-backspace";

#[cfg(target_os = "macos")]
const WORD_FORWARD_DELETE: &str = "alt-delete";
#[cfg(not(target_os = "macos"))]
const WORD_FORWARD_DELETE: &str = "ctrl-delete";

#[cfg(target_os = "macos")]
const WORD_LEFT: &str = "alt-left";
#[cfg(not(target_os = "macos"))]
const WORD_LEFT: &str = "ctrl-left";

#[cfg(target_os = "macos")]
const WORD_RIGHT: &str = "alt-right";
#[cfg(not(target_os = "macos"))]
const WORD_RIGHT: &str = "ctrl-right";

#[cfg(target_os = "macos")]
const UNDO_KEY: &str = "cmd-z";
#[cfg(not(target_os = "macos"))]
const UNDO_KEY: &str = "ctrl-z";

#[cfg(not(target_os = "macos"))]
const SELECT_ALL_KEY: &str = "ctrl-a";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FieldKind {
    Input,
    Area,
}

impl FieldKind {
    const BOTH: [Self; 2] = [Self::Input, Self::Area];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Key {
    Backspace,
    ShiftBackspace,
    Delete,
    WordBackward,
    WordForward,
    #[cfg(target_os = "macos")]
    LineStart,
    #[cfg(target_os = "macos")]
    Mac(&'static str),
}

impl Key {
    fn keystroke(self) -> &'static str {
        match self {
            Self::Backspace => "backspace",
            Self::ShiftBackspace => "shift-backspace",
            Self::Delete => "delete",
            Self::WordBackward => WORD_BACKWARD_DELETE,
            Self::WordForward => WORD_FORWARD_DELETE,
            #[cfg(target_os = "macos")]
            Self::LineStart => "cmd-backspace",
            #[cfg(target_os = "macos")]
            Self::Mac(key) => key,
        }
    }

    const ALL: &[Self] = &[
        Self::Backspace,
        Self::ShiftBackspace,
        Self::Delete,
        Self::WordBackward,
        Self::WordForward,
        #[cfg(target_os = "macos")]
        Self::LineStart,
        #[cfg(target_os = "macos")]
        Self::Mac("ctrl-h"),
        #[cfg(target_os = "macos")]
        Self::Mac("ctrl-d"),
        #[cfg(target_os = "macos")]
        Self::Mac("cmd-delete"),
        #[cfg(target_os = "macos")]
        Self::Mac("ctrl-k"),
    ];
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SelectionState {
    range: Range<usize>,
    reversed: bool,
}

impl From<UTF16Selection> for SelectionState {
    fn from(selection: UTF16Selection) -> Self {
        Self {
            range: selection.range,
            reversed: selection.reversed,
        }
    }
}

#[derive(Clone)]
enum FieldEntity {
    Input(Entity<TextInput>),
    Area(Entity<TextArea>),
}

impl FieldEntity {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self {
            Self::Input(e) => e.focus_handle(cx),
            Self::Area(e) => e.focus_handle(cx),
        }
    }

    fn text(&self, cx: &App) -> String {
        match self {
            Self::Input(e) => e.read(cx).text().to_owned(),
            Self::Area(e) => e.read(cx).text().to_owned(),
        }
    }

    fn set_text(&self, text: &str, cx: &mut App) {
        match self {
            Self::Input(e) => e.update(cx, |input, cx| input.set_text(text, cx)),
            Self::Area(e) => e.update(cx, |area, cx| area.set_text(text, cx)),
        }
    }

    fn selected_utf16(&self, window: &mut Window, cx: &mut App) -> SelectionState {
        match self {
            Self::Input(e) => e
                .update(cx, |input, cx| input.selected_text_range(false, window, cx))
                .expect("TextInput reports selection")
                .into(),
            Self::Area(e) => e
                .update(cx, |area, cx| area.selected_text_range(false, window, cx))
                .expect("TextArea reports selection")
                .into(),
        }
    }

    fn set_selected_utf16(&self, range: Range<usize>, window: &mut Window, cx: &mut App) {
        match self {
            Self::Input(e) => e.update(cx, |input, cx| {
                input.set_selected_text_range(range, window, cx)
            }),
            Self::Area(e) => e.update(cx, |area, cx| {
                area.set_selected_text_range(range, window, cx)
            }),
        }
    }

    fn marked_utf16(&self, window: &mut Window, cx: &mut App) -> Option<Range<usize>> {
        match self {
            Self::Input(e) => e.update(cx, |input, cx| input.marked_text_range(window, cx)),
            Self::Area(e) => e.update(cx, |area, cx| area.marked_text_range(window, cx)),
        }
    }

    fn mark(&self, text: &str, selected: Option<Range<usize>>, window: &mut Window, cx: &mut App) {
        match self {
            Self::Input(e) => e.update(cx, |input, cx| {
                input.replace_and_mark_text_in_range(None, text, selected, window, cx);
            }),
            Self::Area(e) => e.update(cx, |area, cx| {
                area.replace_and_mark_text_in_range(None, text, selected, window, cx);
            }),
        }
    }

    fn commit(&self, text: &str, window: &mut Window, cx: &mut App) {
        match self {
            Self::Input(e) => e.update(cx, |input, cx| {
                input.replace_text_in_range(None, text, window, cx);
            }),
            Self::Area(e) => e.update(cx, |area, cx| {
                area.replace_text_in_range(None, text, window, cx);
            }),
        }
    }

    fn render_element(&self) -> AnyElement {
        match self {
            Self::Input(e) => e.clone().into_any_element(),
            Self::Area(e) => e.clone().into_any_element(),
        }
    }
}

struct Host {
    field: FieldEntity,
    width: Pixels,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        v_flex().size_full().p(px(16.)).child(
            div()
                .w(self.width)
                .debug_selector(|| "field-wrapper".into())
                .child(self.field.render_element()),
        )
    }
}

fn draw(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    visual.run_until_parked();
}

#[derive(Default)]
struct Options {
    width: f32,
    rows: usize,
    read_only: bool,
    disabled: bool,
    masked: bool,
    max_length: Option<usize>,
    provider: Option<Rc<dyn CompletionProvider>>,
}

impl Options {
    fn standard() -> Self {
        Self {
            width: 320.,
            rows: 6,
            ..Self::default()
        }
    }
}

struct Fixture {
    kind: FieldKind,
    field: FieldEntity,
    changed: Rc<Cell<usize>>,
    visual: VisualTestContext,
}

impl Fixture {
    fn open(cx: &mut TestAppContext, kind: FieldKind) -> Self {
        Self::open_with(cx, kind, Options::standard())
    }

    fn open_with(cx: &mut TestAppContext, kind: FieldKind, options: Options) -> Self {
        cx.update(|cx| {
            yard_ui::init(cx);
            bind_text_input_keys(cx);
            bind_text_area_keys(cx);
        });
        let changed = Rc::new(Cell::new(0));
        let window = cx.open_window(size(px(640.), px(480.)), move |window, cx| {
            let field = match kind {
                FieldKind::Input => FieldEntity::Input(cx.new(|cx| {
                    let mut input = TextInput::new(window, cx)
                        .read_only(options.read_only)
                        .disabled(options.disabled)
                        .masked(options.masked);
                    if let Some(limit) = options.max_length {
                        input = input.max_length(limit);
                    }
                    if let Some(provider) = options.provider {
                        input = input.completions(provider);
                    }
                    input
                })),
                FieldKind::Area => FieldEntity::Area(cx.new(|cx| {
                    let mut area = TextArea::new(window, cx)
                        .rows(options.rows)
                        .read_only(options.read_only)
                        .disabled(options.disabled);
                    if let Some(provider) = options.provider {
                        area = area.completions(provider);
                    }
                    area
                })),
            };
            Host {
                field,
                width: px(options.width),
            }
        });
        let field = window.read_with(cx, |host, _| host.field.clone()).unwrap();
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        let events = changed.clone();
        visual.update(|window, cx| {
            match &field {
                FieldEntity::Input(e) => cx
                    .subscribe(e, move |_, event: &TextInputEvent, _| {
                        if *event == TextInputEvent::Changed {
                            events.set(events.get() + 1);
                        }
                    })
                    .detach(),
                FieldEntity::Area(e) => cx
                    .subscribe(e, move |_, event: &TextInputEvent, _| {
                        if *event == TextInputEvent::Changed {
                            events.set(events.get() + 1);
                        }
                    })
                    .detach(),
            }
            window.activate_window();
            field.focus_handle(cx).focus(window, cx);
        });
        draw(&mut visual);
        Self {
            kind,
            field,
            changed,
            visual,
        }
    }

    fn text(&self) -> String {
        let field = self.field.clone();
        self.visual.read(|cx| field.text(cx))
    }

    fn set_text(&mut self, text: &str) {
        let field = self.field.clone();
        self.visual.update(|_, cx| field.set_text(text, cx));
        draw(&mut self.visual);
    }

    fn selected_utf16(&mut self) -> SelectionState {
        let field = self.field.clone();
        self.visual
            .update(|window, cx| field.selected_utf16(window, cx))
    }

    fn set_selected_utf16(&mut self, range: Range<usize>) {
        let field = self.field.clone();
        self.visual
            .update(|window, cx| field.set_selected_utf16(range, window, cx));
        draw(&mut self.visual);
    }

    fn marked_utf16(&mut self) -> Option<Range<usize>> {
        let field = self.field.clone();
        self.visual
            .update(|window, cx| field.marked_utf16(window, cx))
    }

    fn mark(&mut self, text: &str, selected: Option<Range<usize>>) {
        let field = self.field.clone();
        self.visual
            .update(|window, cx| field.mark(text, selected, window, cx));
        draw(&mut self.visual);
    }

    fn commit(&mut self, text: &str) {
        let field = self.field.clone();
        self.visual
            .update(|window, cx| field.commit(text, window, cx));
        draw(&mut self.visual);
    }

    fn key(&mut self, key: &str) {
        let os = self.visual.read(|cx| cx.platform_info().os);
        let keystroke = Keystroke::parse_with_os(key, os)
            .unwrap()
            .with_simulated_ime();
        self.visual
            .update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
        self.visual.simulate_event(KeyUpEvent { keystroke });
        draw(&mut self.visual);
    }

    fn type_text(&mut self, text: &str) {
        self.visual.simulate_input(text);
        draw(&mut self.visual);
    }

    #[cfg(not(target_os = "macos"))]
    fn write_clipboard(&mut self, text: &str) {
        self.visual
            .write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
    }

    #[cfg(not(target_os = "macos"))]
    fn clipboard(&self) -> Option<String> {
        self.visual
            .read_from_clipboard()
            .and_then(|item| item.text())
    }

    fn changed(&self) -> usize {
        self.changed.get()
    }

    fn reset_changed(&self) {
        self.changed.set(0);
    }

    fn area_entity(&self) -> Entity<TextArea> {
        match &self.field {
            FieldEntity::Area(area) => area.clone(),
            FieldEntity::Input(_) => panic!("expected TextArea"),
        }
    }

    fn area_caret(&self) -> (usize, Affinity) {
        let area = self.area_entity();
        self.visual.read(|cx| area.read(cx).caret())
    }

    fn area_undo_len(&self) -> usize {
        let area = self.area_entity();
        self.visual.read(|cx| area.read(cx).undo_len())
    }

    fn area_visual_rows(&self) -> Vec<Range<usize>> {
        let area = self.area_entity();
        self.visual.read(|cx| area.read(cx).visual_rows())
    }

    fn painted_caret_bounds(&mut self) -> Bounds<Pixels> {
        let within = self
            .visual
            .debug_bounds("field-wrapper")
            .expect("field wrapper debug bounds")
            .dilate(px(0.5));
        let carets: Vec<Bounds<Pixels>> = self.visual.update(|window, cx| {
            let color = gpui::Background::from(cx.theme().players().local().cursor);
            let scale = window.scale_factor();
            window
                .painted_quads()
                .iter()
                .filter_map(|quad| {
                    let bounds = quad.bounds.map(|pixel| px(pixel.as_f32() / scale));
                    (quad.background == color
                        && within.left() <= bounds.left()
                        && within.top() <= bounds.top()
                        && within.right() >= bounds.right()
                        && within.bottom() >= bounds.bottom())
                    .then_some(bounds)
                })
                .collect()
        });
        assert_eq!(
            carets.len(),
            1,
            "expected exactly one painted caret inside field, got {carets:?}"
        );
        carets[0]
    }
}

/// Parses a string with a selection marker:
/// - `|` marks a collapsed caret.
/// - `[...]` marks a forward selection (caret at end, `reversed = false`).
/// - `{...}` marks a reversed selection (caret at start, `reversed = true`).
fn parse_marked(marked: &str) -> (String, SelectionState) {
    let mut text = String::with_capacity(marked.len());
    let mut caret = None;
    let mut start = None;
    let mut end = None;
    let mut reversed = false;
    for ch in marked.chars() {
        match ch {
            '|' => {
                assert!(
                    caret.is_none() && start.is_none(),
                    "duplicate marker in {marked:?}"
                );
                caret = Some(text.len());
            }
            '[' => {
                assert!(
                    caret.is_none() && start.is_none(),
                    "duplicate marker in {marked:?}"
                );
                start = Some(text.len());
                reversed = false;
            }
            ']' => {
                assert!(
                    start.is_some() && !reversed && end.is_none(),
                    "unmatched ']' in {marked:?}"
                );
                end = Some(text.len());
            }
            '{' => {
                assert!(
                    caret.is_none() && start.is_none(),
                    "duplicate marker in {marked:?}"
                );
                start = Some(text.len());
                reversed = true;
            }
            '}' => {
                assert!(
                    start.is_some() && reversed && end.is_none(),
                    "unmatched '}}' in {marked:?}"
                );
                end = Some(text.len());
            }
            ch => text.push(ch),
        }
    }
    let selection = if let Some(offset) = caret {
        let u = text[..offset].encode_utf16().count();
        SelectionState {
            range: u..u,
            reversed: false,
        }
    } else if let (Some(s), Some(e)) = (start, end) {
        SelectionState {
            range: text[..s].encode_utf16().count()..text[..e].encode_utf16().count(),
            reversed,
        }
    } else {
        panic!("missing caret/selection marker in {marked:?}");
    };
    (text, selection)
}

fn apply_marked(f: &mut Fixture, marked: &str) -> (String, SelectionState) {
    let (text, want) = parse_marked(marked);
    f.set_text(&text);
    let stored = f.text();
    assert_eq!(
        stored, text,
        "{:?}: fixture expects normalized text for {marked:?}",
        f.kind
    );
    if want.reversed {
        f.set_selected_utf16(want.range.end..want.range.end);
        for _ in 0..=text.len() {
            if f.selected_utf16() == want {
                break;
            }
            f.key("shift-left");
        }
    } else {
        f.set_selected_utf16(want.range.clone());
    }
    assert_eq!(
        f.selected_utf16(),
        want,
        "{:?}: failed to apply selection {marked:?}",
        f.kind
    );
    (text, want)
}

fn run_case(f: &mut Fixture, label: &str, before: &str, key: Key, after: &str) {
    let (before_text, before_sel) = apply_marked(f, before);
    let (after_text, after_sel) = parse_marked(after);
    let is_noop = before_text == after_text && before_sel == after_sel;
    f.reset_changed();

    f.key(key.keystroke());
    assert_eq!(
        f.text(),
        after_text,
        "{:?} [{label}] ({key:?}): text after {before:?}",
        f.kind
    );
    assert_eq!(
        f.selected_utf16(),
        after_sel,
        "{:?} [{label}] ({key:?}): selection after {before:?}",
        f.kind
    );
    if is_noop {
        assert_eq!(
            f.changed(),
            0,
            "{:?} [{label}] ({key:?}): no-op must not emit Changed",
            f.kind
        );
        if f.kind == FieldKind::Area {
            assert_eq!(
                f.area_undo_len(),
                0,
                "{:?} [{label}] ({key:?}): no-op must not push undo",
                f.kind
            );
        }
    } else {
        assert_eq!(
            f.changed(),
            1,
            "{:?} [{label}] ({key:?}): deletion must emit one Changed",
            f.kind
        );
    }

    // Every case undoes once and verifies text, selection range, direction, and caret.
    f.key(UNDO_KEY);
    assert_eq!(
        f.text(),
        before_text,
        "{:?} [{label}] ({key:?}): text after undo",
        f.kind
    );
    assert_eq!(
        f.selected_utf16(),
        before_sel,
        "{:?} [{label}] ({key:?}): selection and caret after undo",
        f.kind
    );
}

#[derive(Clone, Copy)]
struct Case {
    label: &'static str,
    before: &'static str,
    key: Key,
    after: &'static str,
}

const SHARED_CASES: &[Case] = &[
    // Backspace and shift-backspace: ASCII, emoji with joiners, combining mark, ends.
    Case {
        label: "backspace ascii",
        before: "abc|",
        key: Key::Backspace,
        after: "ab|",
    },
    Case {
        label: "shift-backspace ascii",
        before: "abc|",
        key: Key::ShiftBackspace,
        after: "ab|",
    },
    Case {
        label: "backspace emoji zwj",
        before: "a👩🏽‍💻|b",
        key: Key::Backspace,
        after: "a|b",
    },
    Case {
        label: "shift-backspace emoji zwj",
        before: "a👩🏽‍💻|b",
        key: Key::ShiftBackspace,
        after: "a|b",
    },
    Case {
        label: "backspace combining mark",
        before: "ae\u{0302}\u{0323}|b",
        key: Key::Backspace,
        after: "a|b",
    },
    Case {
        label: "backspace at start",
        before: "|abc",
        key: Key::Backspace,
        after: "|abc",
    },
    Case {
        label: "shift-backspace at start",
        before: "|abc",
        key: Key::ShiftBackspace,
        after: "|abc",
    },
    Case {
        label: "backspace empty",
        before: "|",
        key: Key::Backspace,
        after: "|",
    },
    // Delete: ASCII, emoji with joiners, combining mark, ends.
    Case {
        label: "delete ascii",
        before: "a|bc",
        key: Key::Delete,
        after: "a|c",
    },
    Case {
        label: "delete emoji zwj",
        before: "a|👩🏽‍💻b",
        key: Key::Delete,
        after: "a|b",
    },
    Case {
        label: "delete combining mark",
        before: "a|e\u{0302}\u{0323}b",
        key: Key::Delete,
        after: "a|b",
    },
    Case {
        label: "delete at end",
        before: "abc|",
        key: Key::Delete,
        after: "abc|",
    },
    Case {
        label: "delete empty",
        before: "|",
        key: Key::Delete,
        after: "|",
    },
    // Word backward: spacing, punctuation, underscore, non-ASCII, ends.
    Case {
        label: "word back no space",
        before: "one two|",
        key: Key::WordBackward,
        after: "one |",
    },
    Case {
        label: "word back one space",
        before: "one two |",
        key: Key::WordBackward,
        after: "one |",
    },
    Case {
        label: "word back two spaces",
        before: "one two  |",
        key: Key::WordBackward,
        after: "one two|",
    },
    Case {
        label: "word back four spaces",
        before: "one two    |",
        key: Key::WordBackward,
        after: "one two|",
    },
    Case {
        label: "word back two spaces mid",
        before: "one  |two",
        key: Key::WordBackward,
        after: "one|two",
    },
    Case {
        label: "word back one space mid",
        before: "one |two",
        key: Key::WordBackward,
        after: "|two",
    },
    Case {
        label: "word back punctuation run",
        before: "one...!!!|",
        key: Key::WordBackward,
        after: "one|",
    },
    Case {
        label: "word back one space after punctuation",
        before: "one, |two",
        key: Key::WordBackward,
        after: "one|two",
    },
    Case {
        label: "word back underscore stays in word",
        before: "a foo_bar|",
        key: Key::WordBackward,
        after: "a |",
    },
    Case {
        label: "word back vietnamese",
        before: "xin chào, thế giới|",
        key: Key::WordBackward,
        after: "xin chào, thế |",
    },
    Case {
        label: "word back vietnamese one space",
        before: "xin chào, thế |",
        key: Key::WordBackward,
        after: "xin chào, |",
    },
    Case {
        label: "word back decomposed combining mark",
        before: "a e\u{0302}\u{0323}b|",
        key: Key::WordBackward,
        after: "a |",
    },
    Case {
        label: "word back cyrillic",
        before: "привет мир|",
        key: Key::WordBackward,
        after: "привет |",
    },
    Case {
        label: "word back cjk",
        before: "こんにちは 世界|",
        key: Key::WordBackward,
        after: "こんにちは |",
    },
    Case {
        label: "word back single space at start",
        before: " |abc",
        key: Key::WordBackward,
        after: "|abc",
    },
    Case {
        label: "word back at start",
        before: "|abc",
        key: Key::WordBackward,
        after: "|abc",
    },
    Case {
        label: "word back empty",
        before: "|",
        key: Key::WordBackward,
        after: "|",
    },
    // Word forward: spacing, punctuation, underscore, non-ASCII, ends.
    Case {
        label: "word fwd no space",
        before: "|one two",
        key: Key::WordForward,
        after: "| two",
    },
    Case {
        label: "word fwd one space",
        before: "one| two",
        key: Key::WordForward,
        after: "one|",
    },
    Case {
        label: "word fwd two spaces",
        before: "one|  two",
        key: Key::WordForward,
        after: "one|two",
    },
    Case {
        label: "word fwd four spaces",
        before: "one|    two",
        key: Key::WordForward,
        after: "one|two",
    },
    Case {
        label: "word fwd punctuation run",
        before: "|...!!!two",
        key: Key::WordForward,
        after: "|two",
    },
    Case {
        label: "word fwd one space before punctuation",
        before: "one| , two",
        key: Key::WordForward,
        after: "one| two",
    },
    Case {
        label: "word fwd underscore stays in word",
        before: "|foo_bar baz",
        key: Key::WordForward,
        after: "| baz",
    },
    Case {
        label: "word fwd vietnamese",
        before: "|xin chào, thế giới",
        key: Key::WordForward,
        after: "| chào, thế giới",
    },
    Case {
        label: "word fwd vietnamese one space",
        before: "xin| chào, thế giới",
        key: Key::WordForward,
        after: "xin|, thế giới",
    },
    Case {
        label: "word fwd decomposed combining mark",
        before: "|e\u{0302}\u{0323}b rest",
        key: Key::WordForward,
        after: "| rest",
    },
    Case {
        label: "word fwd cyrillic",
        before: "|привет мир",
        key: Key::WordForward,
        after: "| мир",
    },
    Case {
        label: "word fwd cjk",
        before: "|こんにちは 世界",
        key: Key::WordForward,
        after: "| 世界",
    },
    Case {
        label: "word fwd single space at end",
        before: "abc| ",
        key: Key::WordForward,
        after: "abc|",
    },
    Case {
        label: "word fwd at end",
        before: "abc|",
        key: Key::WordForward,
        after: "abc|",
    },
    Case {
        label: "word fwd empty",
        before: "|",
        key: Key::WordForward,
        after: "|",
    },
];

const AREA_CASES: &[Case] = &[
    // Line breaks (LF stored as '\n').
    Case {
        label: "backspace lf",
        before: "a\n|b",
        key: Key::Backspace,
        after: "a|b",
    },
    Case {
        label: "delete lf",
        before: "a|\nb",
        key: Key::Delete,
        after: "a|b",
    },
    // Word backward around line breaks.
    Case {
        label: "word back after line break",
        before: "one\n|two",
        key: Key::WordBackward,
        after: "one|two",
    },
    Case {
        label: "word back empty lines in a row",
        before: "one\n\n\n|two",
        key: Key::WordBackward,
        after: "one\n\n|two",
    },
    Case {
        label: "word back one space at line start",
        before: "one\n |two",
        key: Key::WordBackward,
        after: "one\n|two",
    },
    Case {
        label: "word back two spaces at line start",
        before: "one\n  |two",
        key: Key::WordBackward,
        after: "one\n|two",
    },
    Case {
        label: "word back after line with trailing spaces",
        before: "one   \n|two",
        key: Key::WordBackward,
        after: "one   |two",
    },
    Case {
        label: "word back on indented next line",
        before: "one\n    two|",
        key: Key::WordBackward,
        after: "one\n    |",
    },
    Case {
        label: "word back four spaces from normalized tab",
        before: "one    |two",
        key: Key::WordBackward,
        after: "one|two",
    },
    Case {
        label: "word back empty line at end",
        before: "one\n|",
        key: Key::WordBackward,
        after: "one|",
    },
    Case {
        label: "word back single space line",
        before: "one\n |",
        key: Key::WordBackward,
        after: "one\n|",
    },
    Case {
        label: "word back spaces only line",
        before: "one\n   |",
        key: Key::WordBackward,
        after: "one\n|",
    },
    Case {
        label: "word back punct plus space at line start",
        before: "one\n, |two",
        key: Key::WordBackward,
        after: "one\n|two",
    },
    // Word forward around line breaks.
    Case {
        label: "word fwd before line break",
        before: "one|\ntwo",
        key: Key::WordForward,
        after: "one|two",
    },
    Case {
        label: "word fwd empty lines in a row",
        before: "one|\n\n\ntwo",
        key: Key::WordForward,
        after: "one|\n\ntwo",
    },
    Case {
        label: "word fwd indented next line",
        before: "one|\n    two",
        key: Key::WordForward,
        after: "one|two",
    },
    Case {
        label: "word fwd spaces only next line stops before second break",
        before: "one|\n   \ntwo",
        key: Key::WordForward,
        after: "one|\ntwo",
    },
    Case {
        label: "word fwd trailing spaces at line end",
        before: "one|   \ntwo",
        key: Key::WordForward,
        after: "one|\ntwo",
    },
    Case {
        label: "word fwd one space at line end",
        before: "one| \ntwo",
        key: Key::WordForward,
        after: "one|\ntwo",
    },
    Case {
        label: "word fwd four spaces from normalized tab",
        before: "one|    two",
        key: Key::WordForward,
        after: "one|two",
    },
    Case {
        label: "word fwd line break at end",
        before: "one|\n",
        key: Key::WordForward,
        after: "one|",
    },
    Case {
        label: "word fwd next line starts with punctuation",
        before: "one|\n, two",
        key: Key::WordForward,
        after: "one|, two",
    },
    Case {
        label: "word fwd next line starts with space and punctuation",
        before: "one|\n , two",
        key: Key::WordForward,
        after: "one|, two",
    },
    // Multiline selections in both directions.
    Case {
        label: "word back multiline forward selection",
        before: "one [two\nthree] four",
        key: Key::WordBackward,
        after: "one | four",
    },
    Case {
        label: "word fwd multiline reversed selection",
        before: "one {two\nthree} four",
        key: Key::WordForward,
        after: "one | four",
    },
    #[cfg(target_os = "macos")]
    Case {
        label: "cmd-backspace at logical line start",
        before: "first\n|second",
        key: Key::LineStart,
        after: "first|second",
    },
    #[cfg(target_os = "macos")]
    Case {
        label: "cmd-backspace at logical line start after blank line",
        before: "first\n\n|second",
        key: Key::LineStart,
        after: "first\n|second",
    },
    #[cfg(target_os = "macos")]
    Case {
        label: "cmd-backspace at text start",
        before: "|first\nsecond",
        key: Key::LineStart,
        after: "|first\nsecond",
    },
];

#[gpui::test]
fn shared_deletion_table_against_both_fields(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let mut f = Fixture::open(&mut app, kind);
        for case in SHARED_CASES {
            run_case(&mut f, case.label, case.before, case.key, case.after);
        }
        // Every deletion key removes only the selection, in both directions.
        for &key in Key::ALL {
            run_case(
                &mut f,
                "forward selection",
                "one [two] three",
                key,
                "one | three",
            );
            run_case(
                &mut f,
                "reversed selection",
                "one {two} three",
                key,
                "one | three",
            );
        }
    }
}

#[gpui::test]
fn line_breaks_and_tabs_as_each_field_stores_them(cx: &mut TestAppContext) {
    // TextInput normalizes \n, \r\n, and \t to a single space.
    {
        let mut app = cx.new_app();
        let mut f = Fixture::open(&mut app, FieldKind::Input);
        for (raw, stored, caret_utf16, key, after) in [
            ("a\nb", "a b", 2, Key::Backspace, "a|b"),
            ("a\nb", "a b", 1, Key::Delete, "a|b"),
            ("a\r\nb", "a b", 2, Key::Backspace, "a|b"),
            ("a\r\nb", "a b", 1, Key::Delete, "a|b"),
            ("a\tb", "a b", 2, Key::WordBackward, "|b"),
            ("a\tb", "a b", 1, Key::WordForward, "a|"),
        ] {
            f.set_text(raw);
            assert_eq!(f.text(), stored, "TextInput storage of {raw:?}");
            f.set_selected_utf16(caret_utf16..caret_utf16);
            let before_sel = f.selected_utf16();
            let (after_text, after_sel) = parse_marked(after);
            f.key(key.keystroke());
            assert_eq!(f.text(), after_text, "TextInput {raw:?} {key:?}");
            assert_eq!(f.selected_utf16(), after_sel, "TextInput {raw:?} {key:?}");
            f.key(UNDO_KEY);
            assert_eq!(f.text(), stored, "TextInput undo {raw:?} {key:?}");
            assert_eq!(
                f.selected_utf16(),
                before_sel,
                "TextInput undo sel {raw:?} {key:?}"
            );
        }
    }

    // TextArea normalizes \r\n to \n and \t to four spaces.
    {
        let mut app = cx.new_app();
        let mut f = Fixture::open(&mut app, FieldKind::Area);
        for (raw, stored, caret_utf16, key, after) in [
            ("a\r\nb", "a\nb", 2, Key::Backspace, "a|b"),
            ("a\r\nb", "a\nb", 1, Key::Delete, "a|b"),
            #[cfg(target_os = "macos")]
            ("a\r\nb", "a\nb", 1, Key::Mac("cmd-delete"), "a|b"),
            #[cfg(target_os = "macos")]
            ("a\r\nb", "a\nb", 1, Key::Mac("ctrl-k"), "a|b"),
            ("a\r\nb", "a\nb", 2, Key::WordBackward, "a|b"),
            ("a\r\nb", "a\nb", 1, Key::WordForward, "a|b"),
            ("a\tb", "a    b", 5, Key::WordBackward, "a|b"),
            ("a\tb", "a    b", 1, Key::WordForward, "a|b"),
        ] {
            f.set_text(raw);
            assert_eq!(f.text(), stored, "TextArea storage of {raw:?}");
            f.set_selected_utf16(caret_utf16..caret_utf16);
            let before_sel = f.selected_utf16();
            let (after_text, after_sel) = parse_marked(after);
            f.key(key.keystroke());
            assert_eq!(f.text(), after_text, "TextArea {raw:?} {key:?}");
            assert_eq!(f.selected_utf16(), after_sel, "TextArea {raw:?} {key:?}");
            f.key(UNDO_KEY);
            assert_eq!(f.text(), stored, "TextArea undo {raw:?} {key:?}");
            assert_eq!(
                f.selected_utf16(),
                before_sel,
                "TextArea undo sel {raw:?} {key:?}"
            );
        }
    }
}

#[gpui::test]
fn text_area_line_break_deletion_table(cx: &mut TestAppContext) {
    let mut f = Fixture::open(cx, FieldKind::Area);
    for case in AREA_CASES {
        run_case(&mut f, case.label, case.before, case.key, case.after);
    }
}

#[gpui::test]
fn text_area_repeated_word_deletion_removes_multiline_text_step_by_step(cx: &mut TestAppContext) {
    let mut f = Fixture::open(cx, FieldKind::Area);

    let backward_steps = [
        "one two  \n  \nthree four|",
        "one two  \n  \nthree |",
        "one two  \n  \n|",
        "one two  \n  |",
        "one two  \n|",
        "one two  |",
        "one two|",
        "one |",
        "|",
    ];
    apply_marked(&mut f, backward_steps[0]);
    for expected in &backward_steps[1..] {
        let (text, sel) = parse_marked(expected);
        f.key(WORD_BACKWARD_DELETE);
        assert_eq!(f.text(), text, "backward step to {expected:?}");
        assert_eq!(f.selected_utf16(), sel, "backward caret at {expected:?}");
    }
    // Pressing again at start is a no-op.
    f.reset_changed();
    f.key(WORD_BACKWARD_DELETE);
    assert_eq!(f.text(), "");
    assert_eq!(f.changed(), 0);
    assert_eq!(f.area_undo_len(), backward_steps.len() - 1);
    for expected in backward_steps.iter().rev().skip(1) {
        let (text, sel) = parse_marked(expected);
        f.key(UNDO_KEY);
        assert_eq!(f.text(), text, "undo backward step to {expected:?}");
        assert_eq!(
            f.selected_utf16(),
            sel,
            "undo backward caret at {expected:?}"
        );
    }

    let forward_steps = [
        "|one two  \n  three\n\n  \nfour",
        "| two  \n  three\n\n  \nfour",
        "|  \n  three\n\n  \nfour",
        "|\n  three\n\n  \nfour",
        "|three\n\n  \nfour",
        "|\n\n  \nfour",
        "|\n  \nfour",
        "|\nfour",
        "|four",
        "|",
    ];
    apply_marked(&mut f, forward_steps[0]);
    for expected in &forward_steps[1..] {
        let (text, sel) = parse_marked(expected);
        f.key(WORD_FORWARD_DELETE);
        assert_eq!(f.text(), text, "forward step to {expected:?}");
        assert_eq!(f.selected_utf16(), sel, "forward caret at {expected:?}");
    }
    // Pressing again at end is a no-op.
    f.reset_changed();
    f.key(WORD_FORWARD_DELETE);
    assert_eq!(f.text(), "");
    assert_eq!(f.changed(), 0);
    assert_eq!(f.area_undo_len(), forward_steps.len() - 1);
    for expected in forward_steps.iter().rev().skip(1) {
        let (text, sel) = parse_marked(expected);
        f.key(UNDO_KEY);
        assert_eq!(f.text(), text, "undo forward step to {expected:?}");
        assert_eq!(
            f.selected_utf16(),
            sel,
            "undo forward caret at {expected:?}"
        );
    }
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn control_h_and_d_join_backspace_and_delete_undo_groups(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let mut f = Fixture::open(&mut app, kind);
        for (before, first, second) in [
            ("a👩‍💻b|c", "backspace", "ctrl-h"),
            ("a|b👩‍💻c", "delete", "ctrl-d"),
        ] {
            let original = apply_marked(&mut f, before);
            f.key(first);
            f.key(second);
            assert_eq!(
                (f.text(), f.selected_utf16()),
                parse_marked("a|c"),
                "{kind:?} {second}"
            );
            f.key(UNDO_KEY);
            assert_eq!(
                (f.text(), f.selected_utf16()),
                original,
                "{kind:?} undo {second}"
            );
        }
    }
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn deleting_to_text_end_twice_leaves_just_one_undo_step(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let mut f = Fixture::open(&mut app, kind);
        for key in ["cmd-delete", "ctrl-k"] {
            let original = apply_marked(&mut f, "one |two three");
            f.reset_changed();
            f.key(key);
            assert_eq!(
                (f.text(), f.selected_utf16()),
                parse_marked("one |"),
                "{kind:?} {key}"
            );
            f.key(key);
            assert_eq!(f.changed(), 1, "{kind:?} {key} at text end");
            f.key(UNDO_KEY);
            assert_eq!(
                (f.text(), f.selected_utf16()),
                original,
                "{kind:?} undo {key}"
            );
        }
    }
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn deleting_to_logical_line_end_crosses_wraps_then_takes_only_the_break(cx: &mut TestAppContext) {
    let mut f = Fixture::open_with(
        cx,
        FieldKind::Area,
        Options {
            width: 110.,
            ..Options::standard()
        },
    );
    for key in ["cmd-delete", "ctrl-k"] {
        let original = apply_marked(&mut f, "alpha |beta gamma delta epsilon zeta\n  next");
        assert!(f.area_visual_rows().len() > 2);
        f.key(key);
        let at_end = parse_marked("alpha |\n  next");
        assert_eq!((f.text(), f.selected_utf16()), at_end, "{key}");
        f.key(key);
        assert_eq!(
            (f.text(), f.selected_utf16()),
            parse_marked("alpha |  next"),
            "{key}"
        );
        f.key(UNDO_KEY);
        assert_eq!((f.text(), f.selected_utf16()), at_end, "undo break {key}");
        f.key(UNDO_KEY);
        assert_eq!((f.text(), f.selected_utf16()), original, "undo line {key}");
    }
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn cmd_backspace_deletes_to_text_start_in_input_and_logical_line_start_in_area(
    cx: &mut TestAppContext,
) {
    {
        let mut app = cx.new_app();
        let mut f = Fixture::open(&mut app, FieldKind::Input);
        run_case(&mut f, "input middle", "one |two", Key::LineStart, "|two");
        run_case(&mut f, "input end", "one two|", Key::LineStart, "|");
        run_case(
            &mut f,
            "input start",
            "|one two",
            Key::LineStart,
            "|one two",
        );
    }

    {
        let mut app = cx.new_app();
        let mut f = Fixture::open_with(
            &mut app,
            FieldKind::Area,
            Options {
                width: 110.,
                rows: 8,
                ..Options::default()
            },
        );
        let prefix = "first\n";
        let wrapped = "alpha beta gamma delta epsilon zeta";
        let full = format!("{prefix}{wrapped}");
        f.set_text(&full);
        let rows = f.area_visual_rows();
        let wrapped_rows: Vec<_> = rows.iter().filter(|r| r.start >= prefix.len()).collect();
        assert!(
            wrapped_rows.len() >= 2,
            "second logical line must soft-wrap at 110px: {rows:?}"
        );
        let caret = wrapped_rows[1].start + 2;
        f.set_selected_utf16(caret..caret);
        let caret_before = f.area_caret();
        let row_before = f.painted_caret_bounds().top();
        assert!(
            row_before > f.visual.debug_bounds("field-wrapper").unwrap().top() + px(16.),
            "caret starts below the first visual row of the wrapped line"
        );

        f.key("cmd-backspace");
        let expected_after = format!("{prefix}{}", &full[caret..]);
        assert_eq!(f.text(), expected_after);
        assert_eq!(f.selected_utf16().range, prefix.len()..prefix.len());

        f.key(UNDO_KEY);
        assert_eq!(f.text(), full);
        assert_eq!(f.area_caret(), caret_before);
        assert_eq!(f.painted_caret_bounds().top(), row_before);
    }
}

#[gpui::test]
fn masked_text_input_word_and_line_deletion_take_everything_to_that_side(cx: &mut TestAppContext) {
    let mut f = Fixture::open_with(
        cx,
        FieldKind::Input,
        Options {
            masked: true,
            ..Options::standard()
        },
    );
    for (before, key, after) in [
        ("one two three|", Key::WordBackward, "|"),
        ("one two |three", Key::WordBackward, "|three"),
        ("|one two three", Key::WordForward, "|"),
        ("one |two three", Key::WordForward, "one |"),
        ("one [two] three", Key::WordBackward, "one | three"),
        ("one {two} three", Key::WordForward, "one | three"),
        #[cfg(target_os = "macos")]
        ("one |two three", Key::Mac("cmd-delete"), "one |"),
        #[cfg(target_os = "macos")]
        ("one |two three", Key::Mac("ctrl-k"), "one |"),
    ] {
        run_case(&mut f, "masked", before, key, after);
    }
}

#[gpui::test]
fn read_only_and_disabled_fields_ignore_every_deletion_key(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        for (mode, read_only, disabled) in [("read-only", true, false), ("disabled", false, true)] {
            let mut app = cx.new_app();
            let mut f = Fixture::open_with(
                &mut app,
                kind,
                Options {
                    read_only,
                    disabled,
                    ..Options::standard()
                },
            );
            f.set_text("one two three");
            f.set_selected_utf16(4..7);
            let before_sel = f.selected_utf16();
            f.reset_changed();

            for &key in Key::ALL {
                f.key(key.keystroke());
                assert_eq!(
                    f.text(),
                    "one two three",
                    "{kind:?} {mode} {key:?} must not change text"
                );
                assert_eq!(
                    f.selected_utf16(),
                    before_sel,
                    "{kind:?} {mode} {key:?} must not change selection"
                );
                assert_eq!(
                    f.changed(),
                    0,
                    "{kind:?} {mode} {key:?} must not emit Changed"
                );
                if kind == FieldKind::Area {
                    assert_eq!(
                        f.area_undo_len(),
                        0,
                        "{kind:?} {mode} {key:?} must not push undo"
                    );
                }
            }
            #[cfg(not(target_os = "macos"))]
            {
                f.write_clipboard("keep");
                f.key("shift-delete");
                assert_eq!(f.text(), "one two three", "{kind:?} {mode} shift-delete");
                assert_eq!(
                    f.clipboard().as_deref(),
                    Some("keep"),
                    "{kind:?} {mode} shift-delete must not overwrite clipboard"
                );
                assert_eq!(f.changed(), 0);

                f.write_clipboard("pasted");
                f.key("shift-insert");
                assert_eq!(f.text(), "one two three", "{kind:?} {mode} shift-insert");
                assert_eq!(
                    f.selected_utf16(),
                    before_sel,
                    "{kind:?} {mode} shift-insert must not change selection"
                );
                assert_eq!(f.changed(), 0);
                if kind == FieldKind::Area {
                    assert_eq!(
                        f.area_undo_len(),
                        0,
                        "{kind:?} {mode} shift-insert must not push undo"
                    );
                }
            }
        }
    }
}

#[gpui::test]
fn word_deletion_is_its_own_undo_step_beside_typing_and_held_backspace_or_delete(
    cx: &mut TestAppContext,
) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let mut f = Fixture::open(&mut app, kind);

        // Held Backspace, then word backward, then typing.
        f.set_text("one two!");
        f.key("backspace");
        f.key("backspace");
        assert_eq!(f.text(), "one tw");
        f.key(WORD_BACKWARD_DELETE);
        assert_eq!(f.text(), "one ");
        f.type_text("xy");
        assert_eq!(f.text(), "one xy");
        for (expected, step) in [
            ("one ", "typing"),
            ("one tw", "word delete backward"),
            ("one two!", "held backspace"),
        ] {
            f.key(UNDO_KEY);
            assert_eq!(f.text(), expected, "{kind:?}: undo {step}");
        }

        // Held Delete, then word forward, then typing.
        f.set_text("!one two");
        f.set_selected_utf16(0..0);
        f.key("delete");
        f.key("delete");
        assert_eq!(f.text(), "ne two");
        f.key(WORD_FORWARD_DELETE);
        assert_eq!(f.text(), " two");
        f.type_text("z");
        assert_eq!(f.text(), "z two");
        for (expected, step) in [
            (" two", "typing"),
            ("ne two", "word delete forward"),
            ("!one two", "held delete"),
        ] {
            f.key(UNDO_KEY);
            assert_eq!(f.text(), expected, "{kind:?}: undo {step}");
        }
    }
}

#[gpui::test]
fn text_area_caret_stays_on_right_visual_row_after_soft_wrap_word_delete_and_undo(
    cx: &mut TestAppContext,
) {
    let mut f = Fixture::open_with(
        cx,
        FieldKind::Area,
        Options {
            width: 110.,
            rows: 8,
            ..Options::default()
        },
    );
    let base = "m".repeat(30);
    f.set_text(&base);
    let boundary = f.area_visual_rows()[0].end;
    assert!(boundary < base.len(), "text must soft-wrap at 110px");

    // Punctuation right after the word fills row 0 cleanly and wraps onto row 1,
    // so deleting it lands at the exact soft boundary between row 0 and row 1.
    let text = format!("{}!!!! {}", &base[..boundary], &base[boundary..]);
    f.set_text(&text);
    f.set_selected_utf16(0..0);
    let row0_top = f.painted_caret_bounds().top();
    let rows = f.area_visual_rows();
    assert_eq!(rows[0].end, boundary, "row 0 ends at boundary: {rows:?}");
    assert_eq!(
        rows[1].start, boundary,
        "row 1 starts at boundary: {rows:?}"
    );
    let after_punct = boundary + 4;
    f.set_selected_utf16(after_punct..after_punct);
    let row1_top = f.painted_caret_bounds().top();
    assert!(row1_top > row0_top, "caret must start on visual row 1");
    let before_caret = f.area_caret();

    f.key(WORD_BACKWARD_DELETE);
    assert_eq!(
        f.text(),
        format!("{} {}", &base[..boundary], &base[boundary..])
    );
    assert_eq!(f.area_caret(), (boundary, Affinity::Downstream));
    assert_eq!(
        f.painted_caret_bounds().top(),
        row1_top,
        "painted caret remains on visual row 1 after word backward"
    );

    f.key(UNDO_KEY);
    assert_eq!(f.text(), text);
    assert_eq!(f.area_caret(), before_caret);
    assert_eq!(f.painted_caret_bounds().top(), row1_top);

    // Word forward from end of row 0 (Upstream affinity) keeps the caret on row 0.
    f.set_selected_utf16(0..0);
    let row_end_key = if cfg!(target_os = "macos") {
        "cmd-right"
    } else {
        "end"
    };
    f.key(row_end_key);
    let upstream_caret = f.area_caret();
    assert_eq!(upstream_caret, (boundary, Affinity::Upstream));
    assert_eq!(f.painted_caret_bounds().top(), row0_top);

    f.key(WORD_FORWARD_DELETE);
    assert_eq!(
        f.text(),
        format!("{} {}", &base[..boundary], &base[boundary..])
    );
    assert_eq!(f.area_caret(), upstream_caret);
    assert_eq!(
        f.painted_caret_bounds().top(),
        row0_top,
        "painted caret remains on visual row 0 after word forward"
    );

    f.key(UNDO_KEY);
    assert_eq!(f.text(), text);
    assert_eq!(f.area_caret(), upstream_caret);
    assert_eq!(f.painted_caret_bounds().top(), row0_top);
}

#[cfg(not(target_os = "macos"))]
#[gpui::test]
fn non_macos_clipboard_alternate_keys_match_ctrl_cxv_and_respect_masking(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let mut f = Fixture::open(&mut app, kind);

        f.set_text("hello world");
        f.key(SELECT_ALL_KEY);
        f.write_clipboard("stale");
        f.key("ctrl-insert");
        assert_eq!(
            f.clipboard().as_deref(),
            Some("hello world"),
            "{kind:?}: ctrl-insert copies"
        );
        assert_eq!(f.text(), "hello world");

        f.write_clipboard("stale");
        f.key("shift-delete");
        assert_eq!(
            f.clipboard().as_deref(),
            Some("hello world"),
            "{kind:?}: shift-delete cuts to clipboard"
        );
        assert_eq!(f.text(), "", "{kind:?}: shift-delete removes selection");

        f.write_clipboard("line1\nline2");
        f.key("shift-insert");
        let expected_paste = match kind {
            FieldKind::Input => "line1 line2",
            FieldKind::Area => "line1\nline2",
        };
        assert_eq!(
            f.text(),
            expected_paste,
            "{kind:?}: shift-insert pastes like ctrl-v"
        );
    }

    // Masked TextInput: ctrl-insert and shift-delete copy nothing; shift-insert still pastes.
    let mut f = Fixture::open_with(
        cx,
        FieldKind::Input,
        Options {
            masked: true,
            ..Options::standard()
        },
    );
    f.set_text("secret");
    f.key(SELECT_ALL_KEY);
    f.write_clipboard("unchanged");
    f.key("ctrl-insert");
    f.key("shift-delete");
    assert_eq!(f.clipboard().as_deref(), Some("unchanged"));
    assert_eq!(f.text(), "secret");
    f.write_clipboard("replacement");
    f.key("shift-insert");
    assert_eq!(f.text(), "replacement");
}

#[gpui::test]
fn word_movement_keeps_skipping_multiple_spaces_and_line_breaks(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let mut f = Fixture::open(&mut app, kind);
        f.set_text("one   two");
        f.set_selected_utf16(9..9);
        f.key(WORD_LEFT);
        assert_eq!(f.selected_utf16().range, 6..6, "{kind:?}: word left to two");
        f.key(WORD_LEFT);
        assert_eq!(
            f.selected_utf16().range,
            0..0,
            "{kind:?}: word left skips three spaces"
        );
        f.key(WORD_RIGHT);
        assert_eq!(f.selected_utf16().range, 3..3, "{kind:?}: word right");
        f.key(WORD_RIGHT);
        assert_eq!(
            f.selected_utf16().range,
            9..9,
            "{kind:?}: word right skips three spaces"
        );
    }

    let mut f = Fixture::open(cx, FieldKind::Area);
    f.set_text("one\n\ntwo");
    f.set_selected_utf16(5..5);
    f.key(WORD_LEFT);
    assert_eq!(
        f.selected_utf16().range,
        0..0,
        "word movement left still crosses blank lines"
    );
    f.key(WORD_RIGHT);
    assert_eq!(f.selected_utf16().range, 3..3);
    f.key(WORD_RIGHT);
    assert_eq!(
        f.selected_utf16().range,
        8..8,
        "word movement right still crosses blank lines"
    );
}

#[gpui::test]
fn deletion_keys_do_nothing_while_composition_is_open(cx: &mut TestAppContext) {
    let mut failures = Vec::new();
    for kind in FieldKind::BOTH {
        for &key in Key::ALL {
            let mut app = cx.new_app();
            let mut f = Fixture::open(&mut app, kind);
            f.set_text("x ");
            f.mark("abcde", Some(3..3));
            let before_text = f.text();
            let before_marked = f.marked_utf16();
            let before_sel = f.selected_utf16();
            f.reset_changed();

            f.key(key.keystroke());
            if f.text() != before_text
                || f.marked_utf16() != before_marked
                || f.selected_utf16() != before_sel
                || f.changed() != 0
            {
                failures.push(format!(
                    "{kind:?} {key:?}: text={:?} (want {before_text:?}), marked={:?} (want {before_marked:?}), sel={:?} (want {before_sel:?}), changed={}",
                    f.text(),
                    f.marked_utf16(),
                    f.selected_utf16(),
                    f.changed()
                ));
                continue;
            }
            f.commit("yz");
            if f.text() != "x yz" || f.marked_utf16().is_some() {
                failures.push(format!(
                    "{kind:?} {key:?}: commit after ignored key gave {:?} (marked={:?})",
                    f.text(),
                    f.marked_utf16()
                ));
            }
        }
    }

    // TextInput with max_length: pressing deletion keys while composing must not commit
    // an over-long preedit, and committing afterwards stays within the limit.
    for &key in Key::ALL {
        let mut app = cx.new_app();
        let mut f = Fixture::open_with(
            &mut app,
            FieldKind::Input,
            Options {
                max_length: Some(2),
                ..Options::standard()
            },
        );
        f.set_text("x");
        f.mark("abcde", Some(3..3));
        let before_text = f.text();
        let before_marked = f.marked_utf16();
        let before_sel = f.selected_utf16();
        f.reset_changed();

        f.key(key.keystroke());
        if f.text() != before_text
            || f.marked_utf16() != before_marked
            || f.selected_utf16() != before_sel
            || f.changed() != 0
        {
            failures.push(format!(
                "Input(max_length=2) {key:?}: text={:?} (len={}, want {before_text:?}), marked={:?} (want {before_marked:?}), sel={:?} (want {before_sel:?}), changed={}",
                f.text(),
                f.text().graphemes(true).count(),
                f.marked_utf16(),
                f.selected_utf16(),
                f.changed()
            ));
            continue;
        }
        f.commit("yz");
        let count = f.text().graphemes(true).count();
        if count > 2 || f.text() != "xy" || f.marked_utf16().is_some() {
            failures.push(format!(
                "Input(max_length=2) {key:?}: commit after ignored key gave {:?} ({count} graphemes, marked={:?})",
                f.text(),
                f.marked_utf16()
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

// Note: both TextInput::set_text and TextArea::set_text normalize '\r\n' away
// (' ' in TextInput, '\n' in TextArea), so a caret inside '\r\n' is tested in
// editing.rs unit tests rather than through either field widget.
#[gpui::test]
fn collapsed_caret_inside_grapheme_deletes_whole_grapheme_and_restores_on_undo(
    cx: &mut TestAppContext,
) {
    let cases = [
        // 'a'=0, ' '=1, 'e'=2, '\u{0301}'=3, ','=4, 'b'=5 (UTF-16)
        (
            "combining mark before punctuation",
            "a e\u{0301},b",
            3,
            "a ,b",
            2,
        ),
        // 'a'=0, ' '=1, '👩'=2..4, '🏽'=4..6, ZWJ=6..7, '💻'=7..9, ' '=9, 'b'=10
        ("joined emoji between spaces", "a 👩🏽‍💻 b", 4, "a  b", 2),
    ];
    let keys = [
        Key::Backspace,
        Key::Delete,
        Key::WordBackward,
        Key::WordForward,
    ];
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let mut f = Fixture::open(&mut app, kind);
        for (label, text, mid_utf16, expected_after, expected_caret_utf16) in cases {
            for key in keys {
                f.set_text(text);
                f.set_selected_utf16(mid_utf16..mid_utf16);
                let before_sel = f.selected_utf16();
                assert_eq!(
                    before_sel.range,
                    mid_utf16..mid_utf16,
                    "{kind:?} [{label}]: expected field to keep mid-grapheme caret"
                );
                f.key(key.keystroke());
                assert_eq!(
                    f.text(),
                    expected_after,
                    "{kind:?} [{label}] ({key:?}): text after"
                );
                assert_eq!(
                    f.selected_utf16().range,
                    expected_caret_utf16..expected_caret_utf16,
                    "{kind:?} [{label}] ({key:?}): caret after"
                );
                f.key(UNDO_KEY);
                assert_eq!(
                    f.text(),
                    text,
                    "{kind:?} [{label}] ({key:?}): text after undo"
                );
                assert_eq!(
                    f.selected_utf16(),
                    before_sel,
                    "{kind:?} [{label}] ({key:?}): caret after undo"
                );
            }
        }
    }
}

#[gpui::test]
fn nbsp_counts_as_space_and_zwsp_does_not(cx: &mut TestAppContext) {
    let cases = [
        // No-break space (U+00A0) counts as a space.
        Case {
            label: "word back nbsp after word",
            before: "one\u{00a0}two|",
            key: Key::WordBackward,
            after: "one\u{00a0}|",
        },
        Case {
            label: "word back two nbsp alone",
            before: "one\u{00a0}\u{00a0}|",
            key: Key::WordBackward,
            after: "one|",
        },
        Case {
            label: "word back one nbsp with word",
            before: "one\u{00a0}|",
            key: Key::WordBackward,
            after: "|",
        },
        Case {
            label: "word fwd two nbsp alone",
            before: "one|\u{00a0}\u{00a0}two",
            key: Key::WordForward,
            after: "one|two",
        },
        Case {
            label: "word fwd one nbsp with word",
            before: "one|\u{00a0}two",
            key: Key::WordForward,
            after: "one|",
        },
        // Zero-width space (U+200B) is not whitespace; it stays punctuation.
        Case {
            label: "word back one zwsp alone",
            before: "one\u{200b}|",
            key: Key::WordBackward,
            after: "one|",
        },
        Case {
            label: "word back two zwsp run",
            before: "one\u{200b}\u{200b}|",
            key: Key::WordBackward,
            after: "one|",
        },
        Case {
            label: "word fwd one zwsp alone",
            before: "one|\u{200b}two",
            key: Key::WordForward,
            after: "one|two",
        },
    ];
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let mut f = Fixture::open(&mut app, kind);
        for case in cases {
            run_case(&mut f, case.label, case.before, case.key, case.after);
        }
    }
}

struct ObservedProvider {
    inner: StaticCompletions,
    shown: Rc<RefCell<Option<usize>>>,
}

impl ObservedProvider {
    fn people() -> (Rc<dyn CompletionProvider>, Rc<RefCell<Option<usize>>>) {
        let shown: Rc<RefCell<Option<usize>>> = Rc::default();
        let items = vec![
            CompletionItem::new("ada", "Ada").insert("@ada"),
            CompletionItem::new("alan", "Alan").insert("@alan"),
            CompletionItem::new("linus", "Linus").insert("@linus"),
        ];
        let provider: Rc<dyn CompletionProvider> = Rc::new(Self {
            inner: StaticCompletions::new('@', items),
            shown: shown.clone(),
        });
        (provider, shown)
    }
}

impl CompletionProvider for ObservedProvider {
    fn triggers(&self) -> &[char] {
        self.inner.triggers()
    }

    fn complete(&self, query: &CompletionQuery, cx: &mut App) -> CompletionResult {
        self.inner.complete(query, cx)
    }

    fn shown(&self, count: Option<usize>, _: &mut App) {
        *self.shown.borrow_mut() = count;
    }
}

#[gpui::test]
fn open_completion_follows_word_backward_and_word_forward(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let (provider, shown) = ObservedProvider::people();
        let mut app = cx.new_app();
        let mut f = Fixture::open_with(
            &mut app,
            kind,
            Options {
                provider: Some(provider),
                ..Options::standard()
            },
        );

        // Open list updates then closes on repeated word backward.
        f.type_text("@ad");
        assert_eq!(*shown.borrow(), Some(1), "{kind:?}: @ad matches Ada");
        f.key(WORD_BACKWARD_DELETE);
        assert_eq!(f.text(), "@", "{kind:?}: word backward leaves trigger");
        assert_eq!(*shown.borrow(), Some(3), "{kind:?}: @ shows all items");
        f.key(WORD_BACKWARD_DELETE);
        assert_eq!(f.text(), "", "{kind:?}: word backward deletes trigger");
        assert_eq!(*shown.borrow(), None, "{kind:?}: empty closes completion");

        // Open list stays consistent on word forward.
        f.set_text("");
        f.type_text("@ad");
        f.key("left");
        assert_eq!(*shown.borrow(), Some(2), "{kind:?}: @a|d matches Ada, Alan");
        f.key(WORD_FORWARD_DELETE);
        assert_eq!(f.text(), "@a", "{kind:?}: word forward deletes d");
        assert_eq!(*shown.borrow(), Some(2), "{kind:?}: @a| stays open");

        // Closed list opens on word forward after trigger, matching Backspace/Delete.
        f.set_text("@ad");
        assert_eq!(
            *shown.borrow(),
            None,
            "{kind:?}: set_text keeps menu closed"
        );
        f.set_selected_utf16(1..1);
        f.key(WORD_FORWARD_DELETE);
        assert_eq!(f.text(), "@");
        assert_eq!(*shown.borrow(), Some(3), "{kind:?}: @| opens all items");

        // Deleting with caret before trigger leaves completion closed.
        f.set_text("");
        f.type_text("@ad");
        f.key("left");
        f.key("left");
        f.key("left");
        assert_eq!(*shown.borrow(), None, "{kind:?}: |@ad closes completion");
        f.key(WORD_FORWARD_DELETE);
        assert_eq!(f.text(), "ad");
        assert_eq!(
            *shown.borrow(),
            None,
            "{kind:?}: no trigger keeps it closed"
        );
    }
}
