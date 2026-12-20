//! Work-budget acceptance tests for `#85 text-completion` (Point 8):
//! completion scanning on typing at the end and moving the caret must stay
//! bounded by a deterministic character-scan budget regardless of document size
//! (short text, 10 KiB, and 100 KiB), both with no whitespace or triggers and
//! with a trigger every 8 characters.

use gpui::{
    Action, AnyElement, App, AppContext, Context, Entity, EntityInputHandler, FocusHandle,
    Focusable, InteractiveElement, IntoElement, ParentElement, Render, Styled, TestAppContext,
    VisualTestContext, Window, div, px, size,
};
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};
use yard_ui::{
    CompletionProvider, CompletionQuery, CompletionResult, TextArea, TextInput,
    bind_text_area_keys, bind_text_input_keys, v_flex,
};

const SMALL_BYTES: usize = 10 * 1024;
const LARGE_BYTES: usize = 100 * 1024;
const TYPE_ITERS: usize = 200;
const MOVE_ITERS: usize = 600;
/// Maximum characters visited by a single completion scan: up to 256 query
/// characters, the trigger character itself, and one preceding boundary char.
const MAX_SCAN_PER_OP: usize = 258;

type CallCount = Rc<Cell<usize>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FieldKind {
    Input,
    Area,
}

impl FieldKind {
    const BOTH: [Self; 2] = [Self::Input, Self::Area];

    fn left_action_name(self) -> &'static str {
        match self {
            Self::Input => "text_input::Left",
            Self::Area => "text_area::Left",
        }
    }

    fn right_action_name(self) -> &'static str {
        match self {
            Self::Input => "text_input::Right",
            Self::Area => "text_area::Right",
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

    fn set_text(&self, text: &str, cx: &mut App) {
        match self {
            Self::Input(e) => e.update(cx, |i, cx| i.set_text(text, cx)),
            Self::Area(e) => e.update(cx, |a, cx| a.set_text(text, cx)),
        }
    }

    fn text_len(&self, cx: &App) -> usize {
        match self {
            Self::Input(e) => e.read(cx).text().len(),
            Self::Area(e) => e.read(cx).text().len(),
        }
    }

    fn completion_chars_scanned(&self, cx: &App) -> usize {
        match self {
            Self::Input(e) => e.read(cx).completion_chars_scanned(),
            Self::Area(e) => e.read(cx).completion_chars_scanned(),
        }
    }

    fn caret_utf16(&self, window: &mut Window, cx: &mut App) -> usize {
        match self {
            Self::Input(e) => {
                e.update(cx, |i, cx| i.selected_text_range(false, window, cx))
                    .expect("TextInput reports selection")
                    .range
                    .end
            }
            Self::Area(e) => {
                e.update(cx, |a, cx| a.selected_text_range(false, window, cx))
                    .expect("TextArea reports selection")
                    .range
                    .end
            }
        }
    }

    fn type_char(&self, ch: &str, window: &mut Window, cx: &mut App) {
        match self {
            Self::Input(e) => e.update(cx, |i, cx| {
                i.replace_text_in_range(None, ch, window, cx);
            }),
            Self::Area(e) => e.update(cx, |a, cx| {
                a.replace_text_in_range(None, ch, window, cx);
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

struct CountingProvider {
    calls: CallCount,
}

impl CountingProvider {
    fn new() -> (Rc<Self>, CallCount) {
        let calls: CallCount = Rc::new(Cell::new(0));
        let provider = Rc::new(Self {
            calls: calls.clone(),
        });
        (provider, calls)
    }
}

impl CompletionProvider for CountingProvider {
    fn triggers(&self) -> &[char] {
        &['@']
    }

    fn complete(&self, _: &CompletionQuery, _: &mut App) -> CompletionResult {
        self.calls.set(self.calls.get() + 1);
        CompletionResult::Ready(Vec::new())
    }
}

struct WorkHost {
    root: FocusHandle,
    field: FieldEntity,
}

impl Render for WorkHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .relative()
            .track_focus(&self.root)
            .p(px(8.))
            .child(div().w(px(320.)).child(self.field.render_element()))
            .child(yard_ui::render_menu_overlay(&self.root, window, cx))
    }
}

struct WorkFixture {
    kind: FieldKind,
    field: FieldEntity,
    calls: CallCount,
    visual: VisualTestContext,
}

impl WorkFixture {
    fn open(cx: &mut TestAppContext, kind: FieldKind) -> Self {
        cx.update(|cx| {
            yard_ui::init(cx);
            bind_text_input_keys(cx);
            bind_text_area_keys(cx);
        });
        let (provider, calls) = CountingProvider::new();
        let window = cx.open_window(size(px(640.), px(320.)), move |window, cx| {
            let root = cx.focus_handle();
            let field = match kind {
                FieldKind::Input => FieldEntity::Input(cx.new(|cx| {
                    TextInput::new(window, cx)
                        .label("Work")
                        .completions(provider)
                })),
                FieldKind::Area => FieldEntity::Area(cx.new(|cx| {
                    TextArea::new(window, cx)
                        .label("Work")
                        .rows(3)
                        .completions(provider)
                })),
            };
            WorkHost { root, field }
        });
        let field = window.read_with(cx, |host, _| host.field.clone()).unwrap();
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        visual.update(|window, cx| {
            window.activate_window();
            field.focus_handle(cx).focus(window, cx);
        });
        visual.run_until_parked();
        Self {
            kind,
            field,
            calls,
            visual,
        }
    }

    fn set_text(&mut self, text: &str) {
        let field = self.field.clone();
        self.visual.update(|_, cx| field.set_text(text, cx));
        self.visual.run_until_parked();
    }

    fn left_right_actions(&mut self) -> (Box<dyn Action>, Box<dyn Action>) {
        let left_name = self.kind.left_action_name();
        let right_name = self.kind.right_action_name();
        self.visual.update(|window, cx| {
            let available = window.available_actions(cx);
            let left = available
                .iter()
                .find(|a| a.name() == left_name)
                .map(|a| a.boxed_clone())
                .unwrap_or_else(|| panic!("missing action {left_name}"));
            let right = available
                .iter()
                .find(|a| a.name() == right_name)
                .map(|a| a.boxed_clone())
                .unwrap_or_else(|| panic!("missing action {right_name}"));
            (left, right)
        })
    }

    /// Measures one `left` and one `right` caret move, one typed character at
    /// the end, `TYPE_ITERS` typed characters at the end, and informational
    /// wall-clock timings for both operations inside single update turns.
    fn measure(&mut self, initial: &str) -> Measurement {
        self.set_text(initial);
        let (left, right) = self.left_right_actions();
        let field = self.field.clone();
        let calls = self.calls.clone();

        // Phase 1: moving the caret at the end (does not mutate the text).
        // The first left/right pair measures single-move scan counts and warms
        // Editing's per-revision grapheme cache before informational timing.
        let (left_scanned, right_scanned, move_calls, move_elapsed) =
            self.visual.update(|window, cx| {
                let focus = field.focus_handle(cx);
                let calls_before = calls.get();

                let before = field.completion_chars_scanned(cx);
                focus.dispatch_action(left.as_ref(), window, cx);
                let left_scanned = scan_delta(before, field.completion_chars_scanned(cx));
                assert_eq!(field.caret_utf16(window, cx), initial.len() - 1);

                let before = field.completion_chars_scanned(cx);
                focus.dispatch_action(right.as_ref(), window, cx);
                let right_scanned = scan_delta(before, field.completion_chars_scanned(cx));
                assert_eq!(field.caret_utf16(window, cx), initial.len());

                let start = Instant::now();
                for _ in 0..(MOVE_ITERS / 2) {
                    focus.dispatch_action(left.as_ref(), window, cx);
                    focus.dispatch_action(right.as_ref(), window, cx);
                }
                let elapsed = start.elapsed();
                let delta_calls = calls.get() - calls_before;
                (left_scanned, right_scanned, delta_calls, elapsed)
            });

        // Phase 2: typing at the end. The first character measures the
        // single-char scan count and starts the typing undo group so Editing
        // does not snapshot the whole string during the informational batch
        // timing.
        let (one_type_scanned, one_type_calls, batch_type_scanned, batch_type_calls, type_elapsed) =
            self.visual.update(|window, cx| {
                let calls_before = calls.get();
                let before = field.completion_chars_scanned(cx);
                field.type_char("x", window, cx);
                let one_type_scanned = scan_delta(before, field.completion_chars_scanned(cx));
                let one_type_calls = calls.get() - calls_before;
                assert_eq!(field.text_len(cx), initial.len() + 1);

                let calls_before = calls.get();
                let before = field.completion_chars_scanned(cx);
                let start = Instant::now();
                for _ in 0..TYPE_ITERS {
                    field.type_char("x", window, cx);
                }
                let elapsed = start.elapsed();
                let batch_type_scanned = scan_delta(before, field.completion_chars_scanned(cx));
                let batch_type_calls = calls.get() - calls_before;
                assert_eq!(field.text_len(cx), initial.len() + 1 + TYPE_ITERS);
                (
                    one_type_scanned,
                    one_type_calls,
                    batch_type_scanned,
                    batch_type_calls,
                    elapsed,
                )
            });

        Measurement {
            left_scanned,
            right_scanned,
            one_type_scanned,
            batch_type_scanned,
            one_type_calls,
            batch_type_calls,
            move_calls,
            move_elapsed,
            type_elapsed,
        }
    }
}

struct Measurement {
    left_scanned: usize,
    right_scanned: usize,
    one_type_scanned: usize,
    batch_type_scanned: usize,
    one_type_calls: usize,
    batch_type_calls: usize,
    move_calls: usize,
    move_elapsed: Duration,
    type_elapsed: Duration,
}

fn scan_delta(before: usize, after: usize) -> usize {
    after
        .checked_sub(before)
        .unwrap_or_else(|| panic!("completion_chars_scanned decreased: {before} -> {after}"))
}

fn assert_budget(
    label: &str,
    size_label: &str,
    kind: FieldKind,
    m: &Measurement,
    expected_one_type_calls: usize,
    expected_batch_type_calls: usize,
) {
    assert!(
        (1..=MAX_SCAN_PER_OP).contains(&m.one_type_scanned),
        "{kind:?} {label} {size_label}: typing 1 char scanned {} chars (budget 1..={MAX_SCAN_PER_OP})",
        m.one_type_scanned,
    );
    assert!(
        m.left_scanned <= MAX_SCAN_PER_OP,
        "{kind:?} {label} {size_label}: 1 left move scanned {} chars (budget <= {MAX_SCAN_PER_OP})",
        m.left_scanned,
    );
    assert!(
        m.right_scanned <= MAX_SCAN_PER_OP,
        "{kind:?} {label} {size_label}: 1 right move scanned {} chars (budget <= {MAX_SCAN_PER_OP})",
        m.right_scanned,
    );
    let batch_budget = TYPE_ITERS * MAX_SCAN_PER_OP;
    assert!(
        (1..=batch_budget).contains(&m.batch_type_scanned),
        "{kind:?} {label} {size_label}: typing {TYPE_ITERS} chars scanned {} chars (budget 1..={batch_budget})",
        m.batch_type_scanned,
    );
    assert_eq!(
        m.one_type_calls, expected_one_type_calls,
        "{kind:?} {label} {size_label}: single-char typing provider calls"
    );
    assert_eq!(
        m.batch_type_calls, expected_batch_type_calls,
        "{kind:?} {label} {size_label}: {TYPE_ITERS}-char typing provider calls"
    );
    assert_eq!(
        m.move_calls, 0,
        "{kind:?} {label} {size_label}: caret move provider calls"
    );
}

fn check_scaled_work_budget(
    cx: &TestAppContext,
    label: &str,
    make_text: impl Fn(usize) -> String,
    expected_one_type_calls: usize,
    expected_batch_type_calls: usize,
) {
    let small_text = make_text(SMALL_BYTES);
    let large_text = make_text(LARGE_BYTES);
    assert_eq!(small_text.len(), SMALL_BYTES);
    assert_eq!(large_text.len(), LARGE_BYTES);

    for kind in FieldKind::BOTH {
        let mut small_app = cx.new_app();
        let mut large_app = cx.new_app();
        let mut small_fixture = WorkFixture::open(&mut small_app, kind);
        let mut large_fixture = WorkFixture::open(&mut large_app, kind);

        let small = small_fixture.measure(&small_text);
        let large = large_fixture.measure(&large_text);

        assert_budget(
            label,
            "10 KiB",
            kind,
            &small,
            expected_one_type_calls,
            expected_batch_type_calls,
        );
        assert_budget(
            label,
            "100 KiB",
            kind,
            &large,
            expected_one_type_calls,
            expected_batch_type_calls,
        );

        assert_eq!(
            small.one_type_scanned, large.one_type_scanned,
            "{kind:?} {label}: 10 KiB vs 100 KiB single-char typing scan counts"
        );
        assert_eq!(
            small.left_scanned, large.left_scanned,
            "{kind:?} {label}: 10 KiB vs 100 KiB left-move scan counts"
        );
        assert_eq!(
            small.right_scanned, large.right_scanned,
            "{kind:?} {label}: 10 KiB vs 100 KiB right-move scan counts"
        );
        assert_eq!(
            small.batch_type_scanned, large.batch_type_scanned,
            "{kind:?} {label}: 10 KiB vs 100 KiB {TYPE_ITERS}-char typing scan counts"
        );

        eprintln!(
            "[text_completion_work] {kind:?} {label}: \
             10 KiB (type {TYPE_ITERS}x={:?} scanned={}, one={}, move {MOVE_ITERS}x={:?} left={} right={}) | \
             100 KiB (type {TYPE_ITERS}x={:?} scanned={}, one={}, move {MOVE_ITERS}x={:?} left={} right={})",
            small.type_elapsed,
            small.batch_type_scanned,
            small.one_type_scanned,
            small.move_elapsed,
            small.left_scanned,
            small.right_scanned,
            large.type_elapsed,
            large.batch_type_scanned,
            large.one_type_scanned,
            large.move_elapsed,
            large.left_scanned,
            large.right_scanned,
        );
    }
}

fn check_short_work_budget(
    cx: &TestAppContext,
    label: &str,
    text: &str,
    expected_one_type_calls: usize,
    expected_batch_type_calls: usize,
) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let mut fixture = WorkFixture::open(&mut app, kind);
        let m = fixture.measure(text);

        assert_budget(
            label,
            "short",
            kind,
            &m,
            expected_one_type_calls,
            expected_batch_type_calls,
        );

        eprintln!(
            "[text_completion_work] {kind:?} {label}: \
             short ({} B) (type {TYPE_ITERS}x={:?} scanned={}, one={}, move {MOVE_ITERS}x={:?} left={} right={})",
            text.len(),
            m.type_elapsed,
            m.batch_type_scanned,
            m.one_type_scanned,
            m.move_elapsed,
            m.left_scanned,
            m.right_scanned,
        );
    }
}

#[gpui::test]
fn completion_work_does_not_grow_on_100_kib_without_whitespace_or_trigger(cx: &mut TestAppContext) {
    check_scaled_work_budget(
        cx,
        "no-whitespace-no-trigger",
        |bytes| "a".repeat(bytes),
        0,
        0,
    );
}

#[gpui::test]
fn completion_work_does_not_grow_on_100_kib_with_trigger_every_8_chars(cx: &mut TestAppContext) {
    // Trigger every 8 characters without whitespace: no valid trigger within 256 chars of end.
    check_scaled_work_budget(
        cx,
        "trigger-every-8-chars-no-space",
        |bytes| "@abcdefg".repeat(bytes / 8),
        0,
        0,
    );
    // Space-delimited valid trigger every 8 characters: typing at the end updates the last
    // query (<= 256 chars across 200 chars -> 1 + 200 provider calls), caret moves ask 0 times.
    check_scaled_work_budget(
        cx,
        "trigger-every-8-chars-spaced",
        |bytes| " @abcdef".repeat(bytes / 8),
        1,
        TYPE_ITERS,
    );
}

#[gpui::test]
fn completion_work_is_bounded_on_short_text(cx: &mut TestAppContext) {
    check_short_work_budget(cx, "short-no-trigger", "hello", 0, 0);
    check_short_work_budget(cx, "short-with-trigger", "hello @al", 1, TYPE_ITERS);
}
