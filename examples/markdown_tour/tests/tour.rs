//! Acceptance tests for `examples/markdown_tour` (`MARKDOWN_TOUR=1|stream|large`).

#![cfg(feature = "dev")]

use gpui::{
    AnyWindowHandle, Bounds, KeyUpEvent, Keystroke, Modifiers, MouseButton, Pixels, ScrollDelta,
    ScrollEvent, Size, TestAppContext, TouchPhase, VisualTestContext, WindowOptions,
    accesskit::Role, point, px, size,
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    io::Read,
    process::Stdio,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tracing::{
    Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
    subscriber::Interest,
};
use tracing_core::span::Current;
use yard_shell::Extension;

type FieldMap = BTreeMap<String, String>;
type TraceArc = Arc<Mutex<CapturedTrace>>;
type NodeMap<'a> = HashMap<gpui::accesskit::NodeId, &'a gpui::accesskit::Node>;

const CARD: &str = "markdown-tour-card";
const TITLE: &str = "markdown-tour-title";
const GROUP_0: &str = "markdown-tour-group-0";
const GROUP_0_HEADING: &str = "markdown-tour-group-0-heading";
const GROUP_0_STATUS: &str = "markdown-tour-group-0-status";
const VIEW_WRAPPER: &str = "markdown-tour-view";
const STREAM_START: &str = "markdown-tour-stream-start";
const LARGE_LOAD: &str = "markdown-tour-large-load";

const MARKDOWN_VIEW: &str = "markdown-view";
const CODE_0: &str = "markdown-code-0";
const CODE_CONTENT_0: &str = "markdown-code-content-0";
const TABLE_0: &str = "markdown-table-0";
const CELL_0_0: &str = "markdown-cell-0-0";
const CELL_1_0: &str = "markdown-cell-1-0";
const CELL_2_0: &str = "markdown-cell-2-0";
const QUOTE_0: &str = "markdown-quote-0";
const QUOTE_1: &str = "markdown-quote-1";
const TASK_0: &str = "markdown-task-0";
const BREAK_0: &str = "markdown-break-0";

#[cfg(target_os = "macos")]
const PRIMARY: &str = "cmd";
#[cfg(not(target_os = "macos"))]
const PRIMARY: &str = "ctrl";

const CHILD_DEADLINE: Duration = Duration::from_secs(30);

fn run_in_child(test_name: &str, case: &str) -> bool {
    const GUARD: &str = "MARKDOWN_TOUR_TEST_CHILD";
    if std::env::var(GUARD).as_deref() == Ok(test_name) {
        return false;
    }
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test_name, "--nocapture"])
        .env("MARKDOWN_TOUR", case)
        .env(GUARD, test_name)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let mut child_stdout = child.stdout.take().expect("piped child stdout");
    let mut child_stderr = child.stderr.take().expect("piped child stderr");
    let stdout_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = child_stdout.read_to_end(&mut buf);
        buf
    });
    let stderr_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = child_stderr.read_to_end(&mut buf);
        buf
    });

    let end = Instant::now() + CHILD_DEADLINE;
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break Some(status);
        }
        if Instant::now() >= end {
            let _ = child.kill();
            let reaped = child.wait();
            let stdout = stdout_reader.join().unwrap_or_default();
            let stderr = stderr_reader.join().unwrap_or_default();
            panic!(
                "child test {test_name} (MARKDOWN_TOUR={case}) exceeded deadline {CHILD_DEADLINE:?} (killed and reaped: {reaped:?}):\n--- stdout ---\n{}\n--- stderr ---\n{}",
                String::from_utf8_lossy(&stdout),
                String::from_utf8_lossy(&stderr),
            );
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    .unwrap();

    let stdout_bytes = stdout_reader.join().unwrap_or_default();
    let stderr_bytes = stderr_reader.join().unwrap_or_default();
    let stdout = String::from_utf8_lossy(&stdout_bytes);
    let stderr = String::from_utf8_lossy(&stderr_bytes);

    assert!(
        status.success(),
        "child test {test_name} (MARKDOWN_TOUR={case}) failed (status={status}):\n--- stdout ---\n{stdout}\n--- stderr ---\n{stderr}",
    );
    assert!(
        stdout.contains("1 passed; 0 failed"),
        "child test {test_name} (MARKDOWN_TOUR={case}) must run and pass exactly 1 test (`1 passed; 0 failed`), got:\n--- stdout ---\n{stdout}\n--- stderr ---\n{stderr}",
    );
    true
}

fn open_markdown_tour_with_ext(
    cx: &mut TestAppContext,
    window_size: Size<Pixels>,
) -> (VisualTestContext, Extension) {
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        yard_ui::register_text_menu_provider(cx);
        yard_ui::bind_rich_text_keys(cx);
        yard_shell::bind_default_keys(cx);
        let ext = yard_shell::Extension::new(cx, "markdown_tour").unwrap();
        markdown_tour::init(cx, &ext);
        ext
    });
    let window = {
        let __yard_open = cx.update(|cx| {
            cx.open_window(
                WindowOptions {
                    titlebar: Some(yard_ui::titlebar_options("yard")),
                    ..Default::default()
                },
                yard_shell::new_shell,
            )
        });
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        cx.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        cx.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    let handle = AnyWindowHandle::from(window);
    cx.simulate_window_resize(handle, window_size);
    handle
        .update(cx, |_, window, cx| {
            ext.open_page(window, cx, "tour:markdown_tour");
        })
        .unwrap();
    let mut visual = VisualTestContext::from_window(handle, cx);
    visual.update(|window, cx| {
        window.activate_window();
        yard_ui::debug_enable_production_a11y(window, cx);
    });
    settle_scheduled(&mut visual);
    (visual, ext)
}

fn open_markdown_tour(cx: &mut TestAppContext, window_size: Size<Pixels>) -> VisualTestContext {
    open_markdown_tour_with_ext(cx, window_size).0
}

/// Pumps only frames GPUI scheduled itself without calling `window.refresh()`.
fn settle_scheduled(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    for _ in 0..16 {
        let ran = visual.update(|window, cx| window.simulate_next_frame(cx));
        visual.run_until_parked();
        if ran == 0 {
            break;
        }
    }
}

fn bounds(visual: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
    visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing debug bounds for {selector:?}"))
}

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let pos = bounds(visual, selector).center();
    let modifiers = Modifiers::default();
    visual.simulate_mouse_move(pos, None, modifiers);
    visual.simulate_mouse_down(pos, MouseButton::Left, modifiers);
    visual.simulate_mouse_up(pos, MouseButton::Left, modifiers);
    settle_scheduled(visual);
}

fn press_key(visual: &mut VisualTestContext, key: &str) {
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os(key, os)
        .unwrap()
        .with_simulated_ime();
    visual.update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
    visual.simulate_event(KeyUpEvent { keystroke });
    settle_scheduled(visual);
}

fn status_lines(visual: &mut VisualTestContext) -> Vec<String> {
    visual.update(|window, _| {
        yard_ui::debug_text_a11y_nodes(window)
            .into_iter()
            .filter(|node| node.role == Role::Status)
            .map(|node| node.text.to_string())
            .collect()
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct StreamMetrics {
    bytes: usize,
    parses: usize,
    blocks: usize,
}

fn parse_stream_metrics(status: &str) -> Option<StreamMetrics> {
    let mut bytes = None;
    let mut parses = None;
    let mut blocks = None;

    for clause in status.split([';', ',', '·', '|']) {
        let tokens: Vec<String> = clause
            .split(|ch: char| ch.is_whitespace() || matches!(ch, ':' | '(' | ')' | '/'))
            .filter(|tok| !tok.is_empty())
            .map(|tok| tok.to_ascii_lowercase())
            .collect();
        let Some(value) = tokens.iter().find_map(|tok| tok.parse::<usize>().ok()) else {
            continue;
        };
        if tokens.iter().any(|word| word.starts_with("byte")) {
            bytes = Some(value);
        } else if tokens.iter().any(|word| word.starts_with("block")) {
            blocks = Some(value);
        } else if tokens.iter().any(|word| word.starts_with("parse")) {
            parses = Some(value);
        }
    }

    Some(StreamMetrics {
        bytes: bytes?,
        parses: parses?,
        blocks: blocks?,
    })
}

#[gpui::test]
fn case_1_shows_every_block_kind_and_scrolls_in_bounded_card(cx: &mut TestAppContext) {
    if run_in_child(
        "case_1_shows_every_block_kind_and_scrolls_in_bounded_card",
        "1",
    ) {
        return;
    }

    let mut visual = open_markdown_tour(cx, size(px(1400.), px(1400.)));

    for selector in [
        CARD,
        TITLE,
        GROUP_0,
        GROUP_0_HEADING,
        VIEW_WRAPPER,
        MARKDOWN_VIEW,
        QUOTE_0,
        QUOTE_1,
        TASK_0,
        CODE_0,
        CODE_CONTENT_0,
        TABLE_0,
        CELL_0_0,
        BREAK_0,
    ] {
        bounds(&mut visual, selector);
    }

    // Title is "Markdown" and card is bounded.
    let headings: Vec<String> = visual.update(|window, _| {
        yard_ui::debug_text_a11y_nodes(window)
            .into_iter()
            .filter(|node| node.role == Role::Heading)
            .map(|node| node.text.to_string())
            .collect()
    });
    assert!(
        headings.iter().any(|text| text == "Markdown"),
        "expected tour title Headline \"Markdown\", got {headings:?}"
    );
    let card = bounds(&mut visual, CARD);
    assert!(
        card.size.width < px(900.),
        "tour card must sit in a bounded column: {card:?}"
    );

    // Code block is wider than the card so horizontal scrolling can be exercised.
    let code = bounds(&mut visual, CODE_0);
    let code_content = bounds(&mut visual, CODE_CONTENT_0);
    assert!(
        code_content.size.width > code.size.width,
        "case 1 must include a code block wider than the card: code={code:?}, content={code_content:?}"
    );

    // Inspect accessibility snapshot to verify every semantic block kind of section 2.
    let snap = visual.update(|window, cx| yard_ui::debug_production_a11y_snapshot(window, cx));
    let count_role = |role: Role| {
        snap.nodes
            .iter()
            .filter(|(_, node)| node.role() == role)
            .count()
    };
    assert_eq!(
        count_role(Role::Document),
        1,
        "expected 1 Markdown Document"
    );
    let heading_levels: BTreeSet<usize> = snap
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::Heading)
        .filter_map(|(_, node)| node.level())
        .collect();
    assert!(
        heading_levels.len() >= 2,
        "case 1 must include headings at multiple levels: {heading_levels:?}"
    );
    assert!(count_role(Role::Paragraph) >= 1, "expected Paragraph");
    assert!(count_role(Role::List) >= 2, "expected nested Lists");
    assert!(count_role(Role::ListItem) >= 3, "expected ListItems");
    assert!(count_role(Role::CheckBox) >= 2, "expected task CheckBoxes");
    assert!(
        count_role(Role::Blockquote) >= 2,
        "expected nested Blockquotes"
    );
    assert!(count_role(Role::Code) >= 1, "expected Code block");
    assert!(count_role(Role::Table) >= 1, "expected Table");
    assert!(
        count_role(Role::ColumnHeader) >= 2,
        "expected ColumnHeaders"
    );
    assert!(count_role(Role::Cell) >= 2, "expected Table Cells");
    assert!(
        count_role(Role::Splitter) >= 1,
        "expected thematic break Splitter"
    );
    assert!(
        count_role(Role::Link) >= 2,
        "expected links (explicit link, bare URL, image alt link)"
    );

    // Inline HTML text is preserved literally in the rendered document text runs.
    let all_text: String = snap
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::TextRun)
        .filter_map(|(_, node)| node.value())
        .collect();
    assert!(
        all_text.contains('<') && all_text.contains('>'),
        "case 1 must show inline HTML literal angle-bracket text: {all_text:?}"
    );

    // Card scrolls vertically in a shorter window.
    visual.simulate_resize(size(px(1000.), px(360.)));
    settle_scheduled(&mut visual);
    let card_before = bounds(&mut visual, CARD);
    assert!(
        card_before.bottom() > px(360.),
        "case 1 card must overflow a 360 px window so scrolling can be tested: {card_before:?}"
    );
    visual.simulate_event(ScrollEvent {
        position: point(card_before.center().x, px(240.)),
        delta: ScrollDelta::Pixels(point(px(0.), px(-200.))),
        touch_phase: TouchPhase::Moved,
        ..ScrollEvent::default()
    });
    settle_scheduled(&mut visual);
    let card_after = bounds(&mut visual, CARD);
    assert!(
        card_after.top() < card_before.top(),
        "wheel event must scroll the case 1 card vertically: before={card_before:?}, after={card_after:?}"
    );
}

#[gpui::test]
fn case_stream_appends_on_timer_and_reports_bytes_parses_and_blocks_laid_out(
    cx: &mut TestAppContext,
) {
    if run_in_child(
        "case_stream_appends_on_timer_and_reports_bytes_parses_and_blocks_laid_out",
        "stream",
    ) {
        return;
    }

    let mut visual = open_markdown_tour(cx, size(px(1400.), px(1100.)));

    for selector in [
        CARD,
        TITLE,
        GROUP_0,
        GROUP_0_HEADING,
        GROUP_0_STATUS,
        STREAM_START,
        VIEW_WRAPPER,
    ] {
        bounds(&mut visual, selector);
    }

    click(&mut visual, STREAM_START);

    let mut seen_bytes = Vec::new();
    let mut seen_parses = Vec::new();
    let mut seen_blocks_deltas = Vec::new();
    let mut deltas_before_table = Vec::new();
    let mut code_heights = Vec::new();
    let mut saw_table_grow = false;
    let mut saw_cell_1 = false;
    let mut stagnant_ticks = 0usize;

    for _ in 0..300 {
        visual.executor().advance_clock(Duration::from_millis(50));
        settle_scheduled(&mut visual);

        if let Some(metrics) = status_lines(&mut visual)
            .iter()
            .find_map(|line| parse_stream_metrics(line))
        {
            if seen_bytes.last().copied() != Some(metrics.bytes)
                || seen_parses.last().copied() != Some(metrics.parses)
            {
                if let Some(&prev) = seen_bytes.last() {
                    assert!(
                        metrics.bytes >= prev,
                        "streamed bytes received must not go backwards: {prev} -> {}",
                        metrics.bytes
                    );
                }
                if let Some(&prev) = seen_parses.last() {
                    assert!(
                        metrics.parses >= prev,
                        "streamed parses run must not go backwards: {prev} -> {}",
                        metrics.parses
                    );
                }
                seen_bytes.push(metrics.bytes);
                seen_parses.push(metrics.parses);
                seen_blocks_deltas.push(metrics.blocks);
                if visual.debug_bounds(TABLE_0).is_none() {
                    deltas_before_table.push(metrics.blocks);
                }
                stagnant_ticks = 0;
            } else {
                stagnant_ticks += 1;
            }
        } else {
            stagnant_ticks += 1;
        }

        if let Some(code) = visual.debug_bounds(CODE_0)
            && code_heights.last().copied() != Some(code.size.height)
        {
            code_heights.push(code.size.height);
        }
        if visual.debug_bounds(TABLE_0).is_some() {
            if visual.debug_bounds(CELL_1_0).is_some() {
                saw_cell_1 = true;
            }
            if saw_cell_1 && visual.debug_bounds(CELL_2_0).is_some() {
                saw_table_grow = true;
            }
        }

        if seen_bytes.len() >= 5 && stagnant_ticks >= 20 {
            break;
        }
    }

    assert!(
        seen_bytes.len() >= 4,
        "clicking Stream a reply must append multiple chunks on a timer and report bytes received, parses run, and blocks laid out for the last parse: seen_bytes={seen_bytes:?}, seen_parses={seen_parses:?}, statuses={:?}",
        status_lines(&mut visual)
    );
    let final_bytes = *seen_bytes.last().unwrap();
    assert!(
        final_bytes >= 500,
        "streamed reply should deliver a substantial document (>= 500 bytes), got {final_bytes}"
    );
    let distinct_parses: BTreeSet<usize> = seen_parses.iter().copied().collect();
    assert!(
        distinct_parses.len() >= 4,
        "stream status line must report parses run growing across streamed chunks: seen_parses={seen_parses:?}"
    );
    let final_parses = *seen_parses.last().unwrap();
    assert!(
        final_parses >= 4,
        "streamed reply must run multiple parses, got {final_parses} (seen_parses={seen_parses:?})"
    );
    // Stream fixture table (`examples/markdown_tour/src/sample.rs`, `STREAM`):
    // 1 header row + 3 body rows by 2 columns = 8 cells. Appending a row to a
    // trailing table can change column widths and reshape its cells.
    const STREAM_TABLE_ROWS: usize = 4;
    const STREAM_TABLE_COLUMNS: usize = 2;
    const MAX_STREAM_CHUNK_BLOCKS: usize = STREAM_TABLE_ROWS * STREAM_TABLE_COLUMNS + 2;
    assert!(
        seen_blocks_deltas
            .iter()
            .all(|&delta| delta <= MAX_STREAM_CHUNK_BLOCKS),
        "blocks laid out for the last parse must stay within the stream table cell bound (<= {MAX_STREAM_CHUNK_BLOCKS} = {STREAM_TABLE_ROWS} rows × {STREAM_TABLE_COLUMNS} columns + 2, allowing a trailing table's cells to reshape when a row arrives): {seen_blocks_deltas:?}"
    );
    assert!(
        deltas_before_table.len() >= 4 && deltas_before_table.iter().all(|&delta| delta <= 2),
        "blocks laid out for the last parse must not grow with bytes received: parses before the table must each stay <= 2 (got {deltas_before_table:?}, all deltas={seen_blocks_deltas:?}, bytes={seen_bytes:?})"
    );
    let final_delta = *seen_blocks_deltas.last().unwrap();
    assert!(
        final_delta <= 2,
        "blocks laid out for the last parse after the table must drop back to <= 2 rather than growing with bytes received (final_delta={final_delta} at {final_bytes} bytes, all deltas={seen_blocks_deltas:?})"
    );
    assert!(
        code_heights.len() >= 2,
        "streamed reply must include an open code fence that grows across chunks: {code_heights:?}"
    );
    assert!(
        visual.debug_bounds(TABLE_0).is_some() && saw_table_grow,
        "streamed reply must include a table arriving row by row"
    );
}

#[gpui::test]
fn case_large_loads_100_kb_for_select_all_copy_and_scroll(cx: &mut TestAppContext) {
    if run_in_child(
        "case_large_loads_100_kb_for_select_all_copy_and_scroll",
        "large",
    ) {
        return;
    }

    let mut visual = open_markdown_tour(cx, size(px(1400.), px(1100.)));

    for selector in [
        CARD,
        TITLE,
        GROUP_0,
        GROUP_0_HEADING,
        LARGE_LOAD,
        VIEW_WRAPPER,
    ] {
        bounds(&mut visual, selector);
    }

    click(&mut visual, LARGE_LOAD);

    let view = bounds(&mut visual, MARKDOWN_VIEW);
    assert!(
        view.size.height > px(1500.),
        "Load 100 KB must render a long report: {view:?}"
    );

    // Focus the Markdown view, Select All, and Copy.
    let click_pt = point(view.left() + px(16.), view.top() + px(16.));
    visual.simulate_mouse_move(click_pt, None, Modifiers::default());
    visual.simulate_mouse_down(click_pt, MouseButton::Left, Modifiers::default());
    visual.simulate_mouse_up(click_pt, MouseButton::Left, Modifiers::default());
    settle_scheduled(&mut visual);

    press_key(&mut visual, &format!("{PRIMARY}-a"));
    press_key(&mut visual, &format!("{PRIMARY}-c"));
    let copied = visual
        .read_from_clipboard()
        .and_then(|item| item.text())
        .expect("Select All + Copy on 100 KB report copies text");
    assert!(
        copied.len() >= 50_000,
        "copied 100 KB report plain text should be substantial (>= 50 KB), got {} bytes",
        copied.len()
    );

    // Scroll the loaded report inside the card scroll region.
    visual.simulate_resize(size(px(1000.), px(400.)));
    settle_scheduled(&mut visual);
    let card_before = bounds(&mut visual, CARD);
    visual.simulate_event(ScrollEvent {
        position: point(card_before.center().x, px(260.)),
        delta: ScrollDelta::Pixels(point(px(0.), px(-240.))),
        touch_phase: TouchPhase::Moved,
        ..ScrollEvent::default()
    });
    settle_scheduled(&mut visual);
    let card_after = bounds(&mut visual, CARD);
    assert!(
        card_after.top() < card_before.top(),
        "wheel event must scroll the 100 KB report card: before={card_before:?}, after={card_after:?}"
    );
}

#[derive(Default)]
struct FieldRecorder(FieldMap);

impl Visit for FieldRecorder {
    fn record_u64(&mut self, field: &Field, value: u64) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().to_owned(), format!("{value:?}"));
    }
}

#[derive(Clone, Debug)]
struct CapturedSpan {
    id: u64,
    name: &'static str,
    target: &'static str,
    metadata: &'static Metadata<'static>,
    explicit_parent: Option<u64>,
    entered_parents: Vec<u64>,
}

#[derive(Clone, Debug)]
struct CapturedEvent {
    target: &'static str,
    level: Level,
    fields: FieldMap,
    entered_parents: Vec<u64>,
}

#[derive(Default, Debug)]
struct CapturedTrace {
    spans: BTreeMap<u64, CapturedSpan>,
    entered: Vec<u64>,
    events: Vec<CapturedEvent>,
    next_id: u64,
}

impl CapturedTrace {
    fn clear(&mut self) {
        self.spans.clear();
        self.events.clear();
    }

    fn ancestors_of_parents(
        &self,
        entered_parents: &[u64],
        explicit: Option<u64>,
    ) -> BTreeSet<u64> {
        let mut seen = BTreeSet::new();
        let mut stack: Vec<u64> = entered_parents.to_vec();
        if let Some(parent) = explicit {
            stack.push(parent);
        }
        while let Some(id) = stack.pop() {
            if seen.insert(id)
                && let Some(span) = self.spans.get(&id)
            {
                stack.extend(span.entered_parents.iter().copied());
                if let Some(p) = span.explicit_parent {
                    stack.push(p);
                }
            }
        }
        seen
    }
}

#[derive(Clone, Default)]
struct TourTrace(TraceArc);

impl TourTrace {
    fn clear(&self) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    fn with<R>(&self, f: impl FnOnce(&CapturedTrace) -> R) -> R {
        let guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
        f(&guard)
    }
}

impl Subscriber for TourTrace {
    fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
        Interest::sometimes()
    }

    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &Attributes<'_>) -> Id {
        let mut data = self.0.lock().unwrap_or_else(|e| e.into_inner());
        data.next_id += 1;
        let id = data.next_id;
        let explicit_parent = attributes.parent().map(Id::into_u64);
        let entered_parents = data.entered.clone();
        let metadata = attributes.metadata();
        data.spans.insert(
            id,
            CapturedSpan {
                id,
                name: metadata.name(),
                target: metadata.target(),
                metadata,
                explicit_parent,
                entered_parents,
            },
        );
        Id::from_u64(id)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut recorder = FieldRecorder::default();
        event.record(&mut recorder);
        let mut data = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let entered_parents = data.entered.clone();
        data.events.push(CapturedEvent {
            target: event.metadata().target(),
            level: *event.metadata().level(),
            fields: recorder.0,
            entered_parents,
        });
    }

    fn enter(&self, span: &Id) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entered
            .push(span.into_u64());
    }

    fn current_span(&self) -> Current {
        let data = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&id) = data.entered.last()
            && let Some(span) = data.spans.get(&id)
        {
            return Current::new(Id::from_u64(id), span.metadata);
        }
        Current::none()
    }

    fn exit(&self, span: &Id) {
        let popped = self
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entered
            .pop();
        assert_eq!(popped, Some(span.into_u64()), "span exit order mismatch");
    }
}

fn is_allowed_external_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")
}

#[derive(Clone, Debug)]
struct TourDiagnostic {
    level: log::Level,
    target: String,
    message: String,
}

static TOUR_DIAGNOSTICS: Mutex<Vec<TourDiagnostic>> = Mutex::new(Vec::new());

#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&TourDiagnosticLogger).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

struct TourDiagnosticLogger;

impl log::Log for TourDiagnosticLogger {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        TOUR_DIAGNOSTICS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(TourDiagnostic {
                level: record.level(),
                target: record.target().to_owned(),
                message: record.args().to_string(),
            });
    }

    fn flush(&self) {}
}

#[gpui::test]
fn unknown_case_logs_warn_and_draws_nothing(cx: &mut TestAppContext) {
    if run_in_child(
        "unknown_case_logs_warn_and_draws_nothing",
        "unknown-bogus-case",
    ) {
        return;
    }

    TOUR_DIAGNOSTICS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();

    let trace = TourTrace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        let mut visual = open_markdown_tour(cx, size(px(1200.), px(900.)));
        assert!(
            visual.debug_bounds(CARD).is_none(),
            "unknown MARKDOWN_TOUR case must not draw the tour card"
        );
        assert!(
            visual.debug_bounds(MARKDOWN_VIEW).is_none(),
            "unknown MARKDOWN_TOUR case must not draw a Markdown view"
        );
        let snap = visual.update(|window, cx| yard_ui::debug_production_a11y_snapshot(window, cx));
        let doc_count = snap
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == Role::Document)
            .count();
        assert_eq!(
            doc_count, 0,
            "unknown MARKDOWN_TOUR case must not publish a Markdown Document"
        );
    });

    trace.with(|captured| {
        let warns: Vec<&CapturedEvent> = captured
            .events
            .iter()
            .filter(|event| event.level == Level::WARN && event.target.starts_with("markdown_tour"))
            .collect();
        assert!(
            !warns.is_empty(),
            "unknown MARKDOWN_TOUR case must log a tracing WARN event from markdown_tour; events={:?}",
            captured.events
        );
    });

    let diags = TOUR_DIAGNOSTICS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let diag_warns: Vec<&TourDiagnostic> = diags
        .iter()
        .filter(|entry| {
            entry.level == log::Level::Warn
                && entry.target.starts_with("markdown_tour")
                && !entry.message.is_empty()
        })
        .collect();
    assert!(
        !diag_warns.is_empty(),
        "unknown MARKDOWN_TOUR case must log a diagnostic log::warn! from markdown_tour; diagnostics={diags:?}"
    );
}

#[gpui::test]
fn closing_tab_while_stream_runs_stops_stream(cx: &mut TestAppContext) {
    if run_in_child("closing_tab_while_stream_runs_stops_stream", "stream") {
        return;
    }

    let trace = TourTrace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        let (mut visual, ext) = open_markdown_tour_with_ext(cx, size(px(1400.), px(1100.)));
        click(&mut visual, STREAM_START);

        // Let a couple of chunks arrive so streaming is clearly active and mid-flight.
        let mut bytes_before_close = 0usize;
        for _ in 0..4 {
            visual.executor().advance_clock(Duration::from_millis(50));
            settle_scheduled(&mut visual);
            if let Some(metrics) = status_lines(&mut visual)
                .iter()
                .find_map(|line| parse_stream_metrics(line))
            {
                bytes_before_close = metrics.bytes;
            }
            if bytes_before_close > 0 {
                break;
            }
        }
        assert!(
            bytes_before_close > 0 && bytes_before_close < 500,
            "setup: stream should be mid-flight before closing tab, got {bytes_before_close} bytes"
        );

        // Close the tour tab while the stream is still running.
        visual.update(|window, cx| ext.close_page(window, cx, "tour:markdown_tour"));
        settle_scheduled(&mut visual);
        trace.clear();

        // Advance past the full remaining stream duration while closed.
        for _ in 0..30 {
            visual.executor().advance_clock(Duration::from_millis(50));
            settle_scheduled(&mut visual);
        }

        // No stream appends or parses may have run while the tab was closed.
        trace.with(|captured| {
            let parses_while_closed: Vec<&CapturedSpan> = captured
                .spans
                .values()
                .filter(|span| span.name == "markdown-parse")
                .collect();
            assert!(
                parses_while_closed.is_empty(),
                "closing the tour tab must stop streaming, but {} markdown-parse span(s) ran while closed",
                parses_while_closed.len()
            );
        });

        // Reopen the tab and confirm the streamed bytes did not grow while closed
        // and stay stopped without pressing Start again.
        visual.update(|window, cx| ext.open_page(window, cx, "tour:markdown_tour"));
        settle_scheduled(&mut visual);
        let bytes_on_reopen = status_lines(&mut visual)
            .iter()
            .find_map(|line| parse_stream_metrics(line))
            .map(|metrics| metrics.bytes);
        if let Some(reopened_bytes) = bytes_on_reopen {
            assert!(
                reopened_bytes <= bytes_before_close,
                "streamed bytes must stop changing after tab close: before_close={bytes_before_close}, after_reopen={reopened_bytes}"
            );
        }

        for _ in 0..10 {
            visual.executor().advance_clock(Duration::from_millis(50));
            settle_scheduled(&mut visual);
        }
        let bytes_later = status_lines(&mut visual)
            .iter()
            .find_map(|line| parse_stream_metrics(line))
            .map(|metrics| metrics.bytes);
        assert_eq!(
            bytes_later, bytes_on_reopen,
            "reopened tab must not keep advancing a stopped stream"
        );
    });
}

fn document_links_in_order(
    snap: &gpui::accesskit::TreeUpdate,
) -> Vec<(String, Option<gpui::accesskit::Rect>)> {
    let map: std::collections::HashMap<_, _> =
        snap.nodes.iter().map(|(id, node)| (*id, node)).collect();
    let Some((doc_id, _)) = snap
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Role::Document)
    else {
        return Vec::new();
    };
    let mut links = Vec::new();
    let mut stack = vec![*doc_id];
    while let Some(id) = stack.pop() {
        let Some(&node) = map.get(&id) else {
            continue;
        };
        if node.role() == Role::Link
            && let Some(url) = node.url()
        {
            links.push((url.to_owned(), node.bounds()));
        }
        for &child in node.children().iter().rev() {
            stack.push(child);
        }
    }
    links
}

#[gpui::test]
fn case_1_has_table_wider_than_card(cx: &mut TestAppContext) {
    if run_in_child("case_1_has_table_wider_than_card", "1") {
        return;
    }

    let mut visual = open_markdown_tour(cx, size(px(1400.), px(1400.)));

    let mut found_wide_table = false;
    let mut table_widths = Vec::new();
    for idx in 0..8 {
        let table_sel: &'static str = Box::leak(format!("markdown-table-{idx}").into_boxed_str());
        let grid_sel: &'static str =
            Box::leak(format!("markdown-table-grid-{idx}").into_boxed_str());
        let Some(table) = visual.debug_bounds(table_sel) else {
            break;
        };
        let grid = bounds(&mut visual, grid_sel);
        table_widths.push((idx, table.size.width, grid.size.width));
        if grid.size.width > table.size.width + px(1.) {
            found_wide_table = true;
        }
    }
    assert!(
        found_wide_table,
        "case 1 must contain a table wider than the card: observed (idx, table_w, grid_w)={table_widths:?}"
    );
}

fn scroll_selector_into_view(
    visual: &mut VisualTestContext,
    selector: &'static str,
    window_height: Pixels,
) -> Bounds<Pixels> {
    let mut rect = bounds(visual, selector);
    for _ in 0..40 {
        if rect.center().y >= px(80.) && rect.center().y <= window_height - px(40.) {
            return rect;
        }
        let card = bounds(visual, CARD);
        let delta_y = if rect.center().y > window_height - px(40.) {
            px(-240.)
        } else {
            px(240.)
        };
        visual.simulate_event(ScrollEvent {
            position: point(card.center().x, window_height / 2.),
            delta: ScrollDelta::Pixels(point(px(0.), delta_y)),
            touch_phase: TouchPhase::Moved,
            ..ScrollEvent::default()
        });
        settle_scheduled(visual);
        rect = bounds(visual, selector);
    }
    rect
}

#[gpui::test]
fn case_1_has_refused_link(cx: &mut TestAppContext) {
    if run_in_child("case_1_has_refused_link", "1") {
        return;
    }

    let trace = TourTrace::default();
    let window_height = px(2000.);
    let refused_url = tracing::subscriber::with_default(trace.clone(), || {
        let (mut visual, ext) = open_markdown_tour_with_ext(cx, size(px(1400.), window_height));
        let opener_ext = ext.clone();
        visual.update(|_, cx| {
            yard_ui::set_link_opener(cx, move |url, cx| {
                opener_ext.open_url(url, cx).map_err(|err| err.to_string())
            });
        });

        let snap = visual.update(|window, cx| yard_ui::debug_production_a11y_snapshot(window, cx));
        let links = document_links_in_order(&snap);
        let urls: Vec<&str> = links.iter().map(|(url, _)| url.as_str()).collect();
        let refused_idx = links
            .iter()
            .position(|(url, _)| !is_allowed_external_url(url))
            .unwrap_or_else(|| {
                panic!(
                    "case 1 must include a refused link (relative, anchor, or disallowed scheme), found only {urls:?}"
                )
            });
        let refused_url = links[refused_idx].0.clone();

        let sel: &'static str = Box::leak(format!("markdown-link-{refused_idx}").into_boxed_str());
        let link_bounds = scroll_selector_into_view(&mut visual, sel, window_height);
        assert!(
            link_bounds.size.width > px(0.) && link_bounds.size.height > px(0.),
            "refused link {refused_url:?} (`{sel}`) must be drawn and clickable: {link_bounds:?}"
        );

        trace.clear();
        click(&mut visual, sel);
        assert_eq!(
            visual.cx.opened_url(),
            None,
            "clicking refused link {refused_url:?} must never open a URL via GPUI"
        );
        refused_url
    });

    trace.with(|captured| {
        let errors: Vec<&CapturedEvent> = captured
            .events
            .iter()
            .filter(|event| event.level == Level::ERROR)
            .collect();
        assert!(
            errors.is_empty(),
            "refusing link {refused_url:?} must not log ERROR: {errors:?}"
        );
        let refusals: Vec<&CapturedEvent> = captured
            .events
            .iter()
            .filter(|event| {
                event.level == Level::INFO
                    && event.fields.get("message").map(String::as_str) == Some("refused")
                    && event.fields.get("reason").map(String::as_str)
                        != Some("no link opener registered")
            })
            .collect();
        assert!(
            !refusals.is_empty(),
            "clicking refused link {refused_url:?} must log an INFO refusal event (not 'no link opener registered'); events={:?}",
            captured.events
        );
    });
}

#[gpui::test]
fn case_large_has_code_blocks_and_tables(cx: &mut TestAppContext) {
    if run_in_child("case_large_has_code_blocks_and_tables", "large") {
        return;
    }

    let mut visual = open_markdown_tour(cx, size(px(1400.), px(1100.)));
    click(&mut visual, LARGE_LOAD);

    assert!(
        visual.debug_bounds(CODE_0).is_some(),
        "large report must draw code blocks (missing markdown-code-0)"
    );
    assert!(
        visual.debug_bounds(TABLE_0).is_some(),
        "large report must draw tables (missing markdown-table-0)"
    );

    let snap = visual.update(|window, cx| yard_ui::debug_production_a11y_snapshot(window, cx));
    let code_count = snap
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::Code)
        .count();
    let table_count = snap
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::Table)
        .count();
    assert!(
        code_count >= 2,
        "large report must contain multiple code blocks, found {code_count}"
    );
    assert!(
        table_count >= 2,
        "large report must contain multiple tables, found {table_count}"
    );
}

#[gpui::test]
fn stream_appends_run_inside_stream_lifecycle_group(cx: &mut TestAppContext) {
    if run_in_child("stream_appends_run_inside_stream_lifecycle_group", "stream") {
        return;
    }

    let trace = TourTrace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        let mut visual = open_markdown_tour(cx, size(px(1400.), px(1100.)));
        trace.clear();

        click(&mut visual, STREAM_START);
        for _ in 0..40 {
            visual.executor().advance_clock(Duration::from_millis(50));
            settle_scheduled(&mut visual);
        }
    });

    trace.with(|captured| {
        let stream_spans: BTreeSet<u64> = captured
            .spans
            .values()
            .filter(|span| {
                span.target.starts_with("markdown_tour") && span.name.contains("stream")
            })
            .map(|span| span.id)
            .collect();
        assert!(
            !stream_spans.is_empty(),
            "streaming must open a stream lifecycle span (e.g. `markdown-tour-stream`); spans={:?}",
            captured.spans
        );

        let append_events: Vec<&CapturedEvent> = captured
            .events
            .iter()
            .filter(|event| {
                event.level == Level::TRACE
                    && event.target.starts_with("yard_ui::")
                    && event.target.contains("::markdown")
                    && event.fields.contains_key("bytes")
            })
            .collect();
        assert!(
            append_events.len() >= 4,
            "expected at least 4 streamed append trace events, saw {}",
            append_events.len()
        );

        let outside_group: Vec<&CapturedEvent> = append_events
            .iter()
            .copied()
            .filter(|event| {
                let ancestors = captured.ancestors_of_parents(&event.entered_parents, None);
                ancestors.is_disjoint(&stream_spans)
            })
            .collect();
        assert!(
            outside_group.is_empty(),
            "{} of {} stream append(s) ran outside the stream lifecycle group {stream_spans:?}: first={:?}",
            outside_group.len(),
            append_events.len(),
            outside_group.first()
        );

        // Also check the incremental markdown-parse spans opened by stream appends.
        let parse_spans: Vec<&CapturedSpan> = captured
            .spans
            .values()
            .filter(|span| span.name == "markdown-parse")
            .collect();
        assert!(
            parse_spans.len() >= 5,
            "expected initial set_text + streamed markdown-parse spans, got {}",
            parse_spans.len()
        );
        let parses_outside: Vec<&CapturedSpan> = parse_spans
            .iter()
            .copied()
            .filter(|span| {
                let ancestors =
                    captured.ancestors_of_parents(&span.entered_parents, span.explicit_parent);
                ancestors.is_disjoint(&stream_spans)
            })
            .collect();
        assert!(
            parses_outside.is_empty(),
            "{} of {} stream markdown-parse span(s) ran outside the stream lifecycle group {stream_spans:?}",
            parses_outside.len(),
            parse_spans.len()
        );
    });
}

#[gpui::test]
fn case_1_block_0_is_h1_title_and_refused_link_comes_later(cx: &mut TestAppContext) {
    if run_in_child(
        "case_1_block_0_is_h1_title_and_refused_link_comes_later",
        "1",
    ) {
        return;
    }

    let mut visual = open_markdown_tour(cx, size(px(1400.), px(2200.)));
    let snap = visual.update(|window, cx| yard_ui::debug_production_a11y_snapshot(window, cx));
    let map: NodeMap<'_> = snap.nodes.iter().map(|(id, node)| (*id, node)).collect();
    let (_, doc) = snap
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Role::Document)
        .expect("case 1 must publish a Role::Document");
    let first_block_id = *doc
        .children()
        .first()
        .expect("case 1 Document must have at least one block");
    let first_block = map[&first_block_id];
    assert_eq!(
        first_block.role(),
        Role::Heading,
        "block 0 of case 1 must be the H1 title Heading, got {:?}",
        first_block.role()
    );
    assert_eq!(
        first_block.level(),
        Some(1),
        "block 0 of case 1 must be level 1 (H1), got {:?}",
        first_block.level()
    );

    // Block 0 must not contain any refused link; the refused link must appear strictly after block 0.
    let mut first_block_links = Vec::new();
    let mut stack = vec![first_block_id];
    while let Some(id) = stack.pop() {
        let node = map[&id];
        if node.role() == Role::Link {
            first_block_links.push(node.url().map(ToOwned::to_owned));
        }
        stack.extend(node.children().iter().copied());
    }
    assert!(
        first_block_links.is_empty(),
        "block 0 (H1 title) must not contain links: {first_block_links:?}"
    );

    let links = document_links_in_order(&snap);
    let refused_idx = links
        .iter()
        .position(|(url, _)| !is_allowed_external_url(url))
        .expect("case 1 must still include a refused link");
    let block0 = bounds(&mut visual, "markdown-block-0");
    let refused_sel: &'static str =
        Box::leak(format!("markdown-link-{refused_idx}").into_boxed_str());
    let refused_bounds = bounds(&mut visual, refused_sel);
    assert!(
        refused_bounds.top() > block0.bottom() - px(1.),
        "refused link (`{refused_sel}`, {refused_bounds:?}) must appear after block 0 H1 ({block0:?})"
    );
}

#[gpui::test]
fn case_large_has_wide_code_block_and_table_that_scroll_horizontally(cx: &mut TestAppContext) {
    if run_in_child(
        "case_large_has_wide_code_block_and_table_that_scroll_horizontally",
        "large",
    ) {
        return;
    }

    let window_height = px(1100.);
    let mut visual = open_markdown_tour(cx, size(px(1100.), window_height));
    click(&mut visual, LARGE_LOAD);

    // 1. Find a code block wider than the card and verify it scrolls horizontally.
    let mut wide_code: Option<(&'static str, &'static str)> = None;
    for idx in 0..64 {
        let code_sel: &'static str = Box::leak(format!("markdown-code-{idx}").into_boxed_str());
        let content_sel: &'static str =
            Box::leak(format!("markdown-code-content-{idx}").into_boxed_str());
        let Some(code) = visual.debug_bounds(code_sel) else {
            break;
        };
        let content = bounds(&mut visual, content_sel);
        if content.size.width > code.size.width + px(20.) {
            wide_code = Some((code_sel, content_sel));
            break;
        }
    }
    let (code_sel, content_sel) = wide_code.expect(
        "large report must contain a code block wider than the card so horizontal scrolling works",
    );
    let code_rect = scroll_selector_into_view(&mut visual, code_sel, window_height);
    let content_before = bounds(&mut visual, content_sel);
    visual.simulate_event(ScrollEvent {
        position: code_rect.center(),
        delta: ScrollDelta::Pixels(point(px(-120.), px(0.))),
        touch_phase: TouchPhase::Moved,
        ..ScrollEvent::default()
    });
    settle_scheduled(&mut visual);
    let content_after = bounds(&mut visual, content_sel);
    assert!(
        content_after.left() < content_before.left() - px(10.),
        "wide code block `{code_sel}` in large report must scroll horizontally: before={content_before:?}, after={content_after:?}"
    );

    // 2. Find a table wider than the card and verify it scrolls horizontally.
    let mut wide_table: Option<(&'static str, &'static str)> = None;
    for idx in 0..64 {
        let table_sel: &'static str = Box::leak(format!("markdown-table-{idx}").into_boxed_str());
        let grid_sel: &'static str =
            Box::leak(format!("markdown-table-grid-{idx}").into_boxed_str());
        let Some(table) = visual.debug_bounds(table_sel) else {
            break;
        };
        let grid = bounds(&mut visual, grid_sel);
        if grid.size.width > table.size.width + px(20.) {
            wide_table = Some((table_sel, grid_sel));
            break;
        }
    }
    let (table_sel, grid_sel) = wide_table.expect(
        "large report must contain a table wider than the card so horizontal scrolling works",
    );
    let table_rect = scroll_selector_into_view(&mut visual, table_sel, window_height);
    let grid_before = bounds(&mut visual, grid_sel);
    visual.simulate_event(ScrollEvent {
        position: table_rect.center(),
        delta: ScrollDelta::Pixels(point(px(-120.), px(0.))),
        touch_phase: TouchPhase::Moved,
        ..ScrollEvent::default()
    });
    settle_scheduled(&mut visual);
    let grid_after = bounds(&mut visual, grid_sel);
    assert!(
        grid_after.left() < grid_before.left() - px(10.),
        "wide table `{table_sel}` in large report must scroll horizontally: before={grid_before:?}, after={grid_after:?}"
    );
}

#[gpui::test]
fn stream_opens_one_markdown_tour_stream_group_not_nested(cx: &mut TestAppContext) {
    if run_in_child(
        "stream_opens_one_markdown_tour_stream_group_not_nested",
        "stream",
    ) {
        return;
    }

    let trace = TourTrace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        let mut visual = open_markdown_tour(cx, size(px(1400.), px(1100.)));
        trace.clear();

        click(&mut visual, STREAM_START);
        for _ in 0..40 {
            visual.executor().advance_clock(Duration::from_millis(50));
            settle_scheduled(&mut visual);
        }
    });

    trace.with(|captured| {
        let stream_spans: Vec<&CapturedSpan> = captured
            .spans
            .values()
            .filter(|span| span.name == "markdown-tour-stream")
            .collect();
        assert_eq!(
            stream_spans.len(),
            1,
            "starting the stream must open exactly one `markdown-tour-stream` group, not two nested ones: {stream_spans:?}"
        );
        let stream_id = stream_spans[0].id;
        let ancestors = captured.ancestors_of_parents(
            &stream_spans[0].entered_parents,
            stream_spans[0].explicit_parent,
        );
        assert!(
            !ancestors.contains(&stream_id),
            "`markdown-tour-stream` must not nest inside itself"
        );

        let append_events: Vec<&CapturedEvent> = captured
            .events
            .iter()
            .filter(|event| {
                event.level == Level::TRACE
                    && event.target.starts_with("yard_ui::")
                    && event.target.contains("::markdown")
                    && event.fields.contains_key("bytes")
            })
            .collect();
        assert!(append_events.len() >= 4);
        assert!(
            append_events.iter().all(|event| {
                captured
                    .ancestors_of_parents(&event.entered_parents, None)
                    .contains(&stream_id)
            }),
            "every streamed append must run inside the single `markdown-tour-stream` group"
        );
    });
}

#[gpui::test]
fn case_1_status_line_stays_ready_on_hover_click_and_select(cx: &mut TestAppContext) {
    if run_in_child(
        "case_1_status_line_stays_ready_on_hover_click_and_select",
        "1",
    ) {
        return;
    }

    let window_height = px(1400.);
    let mut visual = open_markdown_tour(cx, size(px(1400.), window_height));
    assert_eq!(
        status_lines(&mut visual),
        vec!["Ready"],
        "case 1 must start with status line `Ready`"
    );

    // Hover a code block (triggers Markdown's on_hover -> cx.notify()).
    let code_rect = scroll_selector_into_view(&mut visual, CODE_0, window_height);
    visual.simulate_mouse_move(code_rect.center(), None, Modifiers::default());
    settle_scheduled(&mut visual);
    assert!(
        visual.debug_bounds("markdown-code-copy-0").is_some(),
        "setup: hovering CODE_0 must show its copy button (confirming hover notified the view)"
    );
    assert_eq!(
        status_lines(&mut visual),
        vec!["Ready"],
        "hovering in case 1 must leave the status line as `Ready`"
    );

    // Click inside the Markdown view.
    let block0 = scroll_selector_into_view(&mut visual, "markdown-block-0", window_height);
    let click_pt = point(block0.left() + px(16.), block0.center().y);
    visual.simulate_mouse_move(click_pt, None, Modifiers::default());
    visual.simulate_mouse_down(click_pt, MouseButton::Left, Modifiers::default());
    visual.simulate_mouse_up(click_pt, MouseButton::Left, Modifiers::default());
    settle_scheduled(&mut visual);
    assert_eq!(
        status_lines(&mut visual),
        vec!["Ready"],
        "clicking in case 1 must leave the status line as `Ready`"
    );

    // Select text inside the Markdown view.
    press_key(&mut visual, &format!("{PRIMARY}-a"));
    assert_eq!(
        status_lines(&mut visual),
        vec!["Ready"],
        "selecting in case 1 must leave the status line as `Ready`"
    );
}

#[gpui::test]
fn case_large_status_line_stays_loaded_bytes_on_hover_click_and_select(cx: &mut TestAppContext) {
    if run_in_child(
        "case_large_status_line_stays_loaded_bytes_on_hover_click_and_select",
        "large",
    ) {
        return;
    }

    let window_height = px(1100.);
    let mut visual = open_markdown_tour(cx, size(px(1400.), window_height));
    assert_eq!(
        status_lines(&mut visual),
        vec!["Ready"],
        "case large must start with status line `Ready` before loading"
    );

    click(&mut visual, LARGE_LOAD);
    let statuses = status_lines(&mut visual);
    assert_eq!(
        statuses.len(),
        1,
        "expected exactly one status line in case large, got {statuses:?}"
    );
    let loaded_status = statuses[0].clone();
    let byte_count = loaded_status
        .strip_prefix("Loaded ")
        .and_then(|rest| rest.strip_suffix(" bytes"))
        .and_then(|num| num.parse::<usize>().ok());
    assert!(
        byte_count.is_some_and(|bytes| bytes >= 100_000),
        "after clicking Load 100 KB, status line must stay `Loaded <N> bytes` (>= 100000), got {loaded_status:?}"
    );

    // Hover a code block in the loaded document.
    let code_rect = scroll_selector_into_view(&mut visual, CODE_0, window_height);
    visual.simulate_mouse_move(code_rect.center(), None, Modifiers::default());
    settle_scheduled(&mut visual);
    assert_eq!(
        status_lines(&mut visual),
        vec![loaded_status.clone()],
        "hovering in case large must leave the status line unchanged"
    );

    // Click in the loaded document.
    let block0 = scroll_selector_into_view(&mut visual, "markdown-block-0", window_height);
    let click_pt = point(block0.left() + px(16.), block0.center().y);
    visual.simulate_mouse_move(click_pt, None, Modifiers::default());
    visual.simulate_mouse_down(click_pt, MouseButton::Left, Modifiers::default());
    visual.simulate_mouse_up(click_pt, MouseButton::Left, Modifiers::default());
    settle_scheduled(&mut visual);
    assert_eq!(
        status_lines(&mut visual),
        vec![loaded_status.clone()],
        "clicking in case large must leave the status line unchanged"
    );

    // Select all text in the loaded document.
    press_key(&mut visual, &format!("{PRIMARY}-a"));
    assert_eq!(
        status_lines(&mut visual),
        vec![loaded_status],
        "selecting in case large must leave the status line unchanged"
    );
}

#[gpui::test]
fn case_stream_status_line_changes_only_when_parse_lands(cx: &mut TestAppContext) {
    if run_in_child(
        "case_stream_status_line_changes_only_when_parse_lands",
        "stream",
    ) {
        return;
    }

    let window_height = px(1100.);
    let mut visual = open_markdown_tour(cx, size(px(1400.), window_height));
    assert_eq!(
        status_lines(&mut visual),
        vec!["Ready"],
        "case stream must start with status line `Ready`"
    );

    // Before streaming starts, hovering/clicking the view must not alter `Ready`.
    let view_rect = bounds(&mut visual, MARKDOWN_VIEW);
    visual.simulate_mouse_move(view_rect.center(), None, Modifiers::default());
    visual.simulate_mouse_down(view_rect.center(), MouseButton::Left, Modifiers::default());
    visual.simulate_mouse_up(view_rect.center(), MouseButton::Left, Modifiers::default());
    settle_scheduled(&mut visual);
    assert_eq!(
        status_lines(&mut visual),
        vec!["Ready"],
        "before streaming starts, hovering or clicking must not change `Ready`"
    );

    // Start streaming and let the first chunk's parse land.
    click(&mut visual, STREAM_START);
    let mut mid_status = None;
    for _ in 0..20 {
        visual.executor().advance_clock(Duration::from_millis(50));
        settle_scheduled(&mut visual);
        let lines = status_lines(&mut visual);
        if let Some(line) = lines.first()
            && let Some(metrics) = parse_stream_metrics(line)
            && metrics.bytes > 0
            && metrics.parses >= 1
            && metrics.blocks > 0
        {
            mid_status = Some((line.clone(), metrics));
            break;
        }
    }
    let (mid_status, mid_metrics) = mid_status.expect(
        "setup: expected first streamed chunk to land with positive bytes, parses, and blocks laid out",
    );

    // Between timer ticks (no new parse lands), hover/click/select must not change the status line.
    let block0 = scroll_selector_into_view(&mut visual, "markdown-block-0", window_height);
    let block0_pt = point(block0.left() + px(16.), block0.center().y);
    visual.simulate_mouse_move(block0_pt, None, Modifiers::default());
    visual.simulate_mouse_down(block0_pt, MouseButton::Left, Modifiers::default());
    visual.simulate_mouse_up(block0_pt, MouseButton::Left, Modifiers::default());
    settle_scheduled(&mut visual);
    assert_eq!(
        status_lines(&mut visual),
        vec![mid_status.clone()],
        "mid-stream hover/click without a new parse must not change status line (was {mid_metrics:?})"
    );
    press_key(&mut visual, &format!("{PRIMARY}-a"));
    assert_eq!(
        status_lines(&mut visual),
        vec![mid_status],
        "mid-stream selection without a new parse must not change status line"
    );

    // Let the rest of the stream run to completion.
    let mut last_bytes = mid_metrics.bytes;
    let mut stagnant_ticks = 0usize;
    for _ in 0..300 {
        visual.executor().advance_clock(Duration::from_millis(50));
        settle_scheduled(&mut visual);
        if let Some(metrics) = status_lines(&mut visual)
            .iter()
            .find_map(|line| parse_stream_metrics(line))
        {
            if metrics.bytes > last_bytes {
                last_bytes = metrics.bytes;
                stagnant_ticks = 0;
            } else {
                stagnant_ticks += 1;
            }
        } else {
            stagnant_ticks += 1;
        }
        if last_bytes >= 500 && stagnant_ticks >= 20 {
            break;
        }
    }

    let final_lines = status_lines(&mut visual);
    assert_eq!(final_lines.len(), 1);
    let final_status = final_lines[0].clone();
    let final_metrics = parse_stream_metrics(&final_status)
        .unwrap_or_else(|| panic!("expected stream metrics after stream end: {final_status:?}"));
    assert!(
        final_metrics.bytes >= 500 && final_metrics.blocks > 0,
        "stream must finish with >= 500 bytes and non-zero blocks laid out, got {final_metrics:?} ({final_status:?})"
    );

    // After the stream ends, hovering the code block must not reset `blocks laid out` to 0.
    let code_rect = scroll_selector_into_view(&mut visual, CODE_0, window_height);
    visual.simulate_mouse_move(code_rect.center(), None, Modifiers::default());
    settle_scheduled(&mut visual);
    assert!(
        visual.debug_bounds("markdown-code-copy-0").is_some(),
        "setup: hovering CODE_0 after stream end must show its copy button"
    );
    let after_hover = status_lines(&mut visual);
    assert_eq!(
        after_hover,
        vec![final_status.clone()],
        "hovering after stream ends must not change status line or reset blocks laid out to 0"
    );

    // Clicking in the view after stream ends must not reset `blocks laid out` to 0.
    let block0 = scroll_selector_into_view(&mut visual, "markdown-block-0", window_height);
    let click_pt = point(block0.left() + px(16.), block0.center().y);
    visual.simulate_mouse_move(click_pt, None, Modifiers::default());
    visual.simulate_mouse_down(click_pt, MouseButton::Left, Modifiers::default());
    visual.simulate_mouse_up(click_pt, MouseButton::Left, Modifiers::default());
    settle_scheduled(&mut visual);
    let after_click = status_lines(&mut visual);
    assert_eq!(
        after_click,
        vec![final_status.clone()],
        "clicking after stream ends must not change status line or reset blocks laid out to 0"
    );

    // Selecting after stream ends must not reset `blocks laid out` to 0.
    press_key(&mut visual, &format!("{PRIMARY}-a"));
    let after_select = status_lines(&mut visual);
    assert_eq!(
        after_select,
        vec![final_status],
        "selecting after stream ends must not change status line or reset blocks laid out to 0"
    );
}

/// What the status line showed during one stream, from its start to its end.
struct StreamRun {
    /// The status right after "Stream a reply" is pressed, before any chunk.
    at_start: StreamMetrics,
    /// The first status that shows received bytes.
    first_chunk: StreamMetrics,
    /// The status after the last chunk's parse.
    at_end: StreamMetrics,
}

/// Presses "Stream a reply" and runs the stream to its end.
fn run_one_stream(visual: &mut VisualTestContext, stream: &str) -> StreamRun {
    click(visual, STREAM_START);
    let lines = status_lines(visual);
    let at_start = lines
        .iter()
        .find_map(|line| parse_stream_metrics(line))
        .unwrap_or_else(|| panic!("{stream}: no stream status right after its start: {lines:?}"));

    let mut first_chunk = None;
    let mut last = at_start;
    let mut stagnant_ticks = 0usize;
    for _ in 0..400 {
        visual.executor().advance_clock(Duration::from_millis(50));
        settle_scheduled(visual);
        let lines = status_lines(visual);
        let metrics = lines
            .iter()
            .find_map(|line| parse_stream_metrics(line))
            .unwrap_or_else(|| panic!("{stream}: the stream status vanished: {lines:?}"));
        assert!(
            metrics.parses >= last.parses,
            "{stream}: `parses run` must not go backwards: {last:?} -> {metrics:?}"
        );
        if metrics.bytes > 0 && first_chunk.is_none() {
            first_chunk = Some(metrics);
        }
        if metrics.bytes == last.bytes && metrics.parses == last.parses {
            stagnant_ticks += 1;
        } else {
            stagnant_ticks = 0;
        }
        last = metrics;
        if last.bytes >= 500 && stagnant_ticks >= 20 {
            break;
        }
    }
    assert!(
        last.bytes >= 500 && stagnant_ticks >= 20,
        "{stream}: setup: the stream must run to its end, last status {last:?}"
    );
    StreamRun {
        at_start,
        first_chunk: first_chunk
            .unwrap_or_else(|| panic!("{stream}: setup: no status showed received bytes")),
        at_end: last,
    }
}

#[gpui::test]
fn case_stream_status_counts_parses_from_the_start_of_each_stream(cx: &mut TestAppContext) {
    if run_in_child(
        "case_stream_status_counts_parses_from_the_start_of_each_stream",
        "stream",
    ) {
        return;
    }

    let mut visual = open_markdown_tour(cx, size(px(1400.), px(1100.)));
    let first = run_one_stream(&mut visual, "first stream");
    let second = run_one_stream(&mut visual, "second stream");

    let mut failures = Vec::new();
    for (stream, run) in [("first stream", &first), ("second stream", &second)] {
        // The parses of `new` and of the `set_text("")` that starts a stream
        // are not parses of the stream.
        if run.at_start.bytes != 0 || run.at_start.parses != 0 {
            failures.push(format!(
                "{stream}: the first status after start must be `Bytes received: 0; parses run: 0`, got {:?}",
                run.at_start
            ));
        }
        // One chunk has arrived, so exactly one parse of this stream has run.
        if run.first_chunk.parses != 1 {
            failures.push(format!(
                "{stream}: the status of the first chunk must show `parses run: 1`, got {:?}",
                run.first_chunk
            ));
        }
    }
    // The same chunks on the same timer: a second stream that counts from its
    // own start ends at the first one's count, not at the sum of the two.
    if second.at_end.bytes != first.at_end.bytes {
        failures.push(format!(
            "setup: both streams must deliver the same bytes: {:?} and {:?}",
            first.at_end, second.at_end
        ));
    }
    if second.at_end.parses != first.at_end.parses {
        failures.push(format!(
            "the second stream must end at the first stream's own count of parses ({}), got {}",
            first.at_end.parses, second.at_end.parses
        ));
    }
    assert!(
        failures.is_empty(),
        "the `stream` status must count the parses of the current stream only:\n{}",
        failures.join("\n")
    );
}
