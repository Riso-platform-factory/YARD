//! Acceptance tests for the fixes after `#86 markdown`: shaping under row and
//! absolutely placed parents (#205), the widest cell of a table column (#207),
//! a focused link in a growing block and a selection inside a reference that
//! shows several characters (#208), and code spans with line breaks (#156).

use gpui::{
    AnyElement, AppContext, ClipboardItem, Context, Entity, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyBinding, KeyUpEvent, Keystroke, ParentElement, Pixels,
    Render, Styled, TestAppContext, VisualTestContext, Window,
    accesskit::{Node, NodeId, Role, TextPosition, TextSelection, TreeUpdate},
    div, px, size,
};
use std::{
    cell::RefCell,
    collections::HashMap,
    fmt::Write as _,
    path::PathBuf,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};
use yard_ui::{Markdown, bind_rich_text_keys, h_flex, v_flex};

#[cfg(target_os = "macos")]
const PRIMARY: &str = "cmd";
#[cfg(not(target_os = "macos"))]
const PRIMARY: &str = "ctrl";

type NodeMap<'a> = HashMap<NodeId, &'a Node>;
type UrlLog = Rc<RefCell<Vec<String>>>;
/// A text run's node id, its text, and the byte length of each of its characters.
type RunEntry = (NodeId, String, Vec<u8>);
/// A selection as byte offsets in its block's text: the anchor, then the focus.
type ByteSelection = (usize, usize);

gpui::actions!(markdown_fixes_tests, [NextStop, PreviousStop]);

struct AppInitialized;
impl gpui::Global for AppInitialized {}

fn init_app(cx: &mut TestAppContext) {
    cx.update(|cx| {
        if !cx.has_global::<AppInitialized>() {
            cx.set_global(AppInitialized);
            yard_settings::init(cx);
            yard_i18n::init(cx);
            yard_ui::init(cx);
            yard_ui::register_text_menu_provider(cx);
            bind_rich_text_keys(cx);
            cx.bind_keys([
                KeyBinding::new("tab", NextStop, Some("MarkdownFixesHost")),
                KeyBinding::new("shift-tab", PreviousStop, Some("MarkdownFixesHost")),
            ]);
        }
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
    });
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

/// The parent the view is mounted under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Parent {
    /// `div().w(480)`, as every other Markdown test host.
    Column,
    /// `h_flex().child(div().flex_1().min_w_0().child(view))`.
    Row,
    /// A chat row: an avatar of fixed size, then the message.
    ChatRow,
    /// An absolutely placed parent of content width.
    Absolute,
}

const COLUMN_WIDTH: f32 = 480.;

struct FixHost {
    root: FocusHandle,
    before: FocusHandle,
    markdown: Entity<Markdown>,
    parent: Parent,
}

impl Render for FixHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let view = self.markdown.clone();
        let mounted: AnyElement = match self.parent {
            Parent::Column => div().w(px(COLUMN_WIDTH)).child(view).into_any_element(),
            Parent::Row => h_flex()
                .child(div().flex_1().min_w_0().child(view))
                .into_any_element(),
            Parent::ChatRow => h_flex()
                .items_start()
                .gap_2()
                .child(div().flex_none().size(px(32.)))
                .child(div().flex_1().min_w_0().child(view))
                .into_any_element(),
            Parent::Absolute => div()
                .absolute()
                .top(px(48.))
                .left(px(16.))
                .child(view)
                .into_any_element(),
        };
        v_flex()
            .size_full()
            .relative()
            .p_4()
            .key_context("MarkdownFixesHost")
            .track_focus(&self.root)
            .on_action(|_: &NextStop, window, cx| window.focus_next(cx))
            .on_action(|_: &PreviousStop, window, cx| window.focus_prev(cx))
            .child(
                div()
                    .id("md-fixes-before")
                    .track_focus(&self.before)
                    .h(px(16.)),
            )
            .child(mounted)
    }
}

struct FixFixture {
    visual: VisualTestContext,
    host: Entity<FixHost>,
    markdown: Entity<Markdown>,
    before: FocusHandle,
}

impl FixFixture {
    fn open(cx: &mut TestAppContext, parent: Parent, text: &str) -> Self {
        let owned = text.to_owned();
        Self::open_with(cx, parent, move |window, cx| {
            Markdown::new(owned.as_str(), window, cx).label("Doc")
        })
    }

    fn open_with(
        cx: &mut TestAppContext,
        parent: Parent,
        build: impl FnOnce(&mut Window, &mut Context<Markdown>) -> Markdown + 'static,
    ) -> Self {
        init_app(cx);
        let window = cx.open_window(size(px(640.), px(900.)), move |window, cx| {
            let markdown = cx.new(|cx| build(window, cx));
            FixHost {
                root: cx.focus_handle(),
                before: cx.focus_handle().tab_stop(true),
                markdown,
                parent,
            }
        });
        let host = window.root(cx).expect("fix host root");
        let (markdown, before) =
            host.read_with(cx, |host, _| (host.markdown.clone(), host.before.clone()));
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        visual.update(|window, cx| {
            window.activate_window();
            markdown.focus_handle(cx).focus(window, cx);
            yard_ui::debug_enable_production_a11y(window, cx);
        });
        settle_scheduled(&mut visual);
        Self {
            visual,
            host,
            markdown,
            before,
        }
    }

    fn settle(&mut self) {
        settle_scheduled(&mut self.visual);
    }

    fn plain_text(&self) -> String {
        self.markdown
            .read_with(&self.visual, |md, _| md.plain_text().to_owned())
    }

    fn blocks_laid_out(&self) -> usize {
        self.markdown
            .read_with(&self.visual, |md, _| md.blocks_laid_out())
    }

    fn set_text(&mut self, text: &str) {
        self.visual
            .update(|_, cx| self.markdown.update(cx, |md, cx| md.set_text(text, cx)));
        self.settle();
    }

    fn append(&mut self, chunk: &str) {
        self.visual
            .update(|_, cx| self.markdown.update(cx, |md, cx| md.append(chunk, cx)));
        self.settle();
    }

    /// A redraw asked for by the host, with nothing changed.
    fn notify_host(&mut self) {
        self.host.update(&mut self.visual, |_, cx| cx.notify());
        self.settle();
    }

    /// A redraw asked for by the view, with nothing changed.
    fn notify_view(&mut self) {
        self.markdown.update(&mut self.visual, |_, cx| cx.notify());
        self.settle();
    }

    /// A whole-window refresh, with nothing changed.
    fn refresh(&mut self) {
        self.visual.update(|window, _| window.refresh());
        self.settle();
    }

    fn snapshot(&mut self) -> TreeUpdate {
        self.visual
            .update(|window, cx| yard_ui::debug_production_a11y_snapshot(window, cx))
    }

    fn bounds(&mut self, selector: &str) -> gpui::Bounds<Pixels> {
        let key: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.visual
            .debug_bounds(key)
            .unwrap_or_else(|| panic!("expected debug selector `{selector}`"))
    }

    fn key(&mut self, key: &str) {
        let os = self.visual.read(|cx| cx.platform_info().os);
        let keystroke = Keystroke::parse_with_os(key, os)
            .unwrap_or_else(|err| panic!("invalid keystroke {key:?}: {err}"))
            .with_simulated_ime();
        self.visual
            .update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
        self.visual.simulate_event(KeyUpEvent { keystroke });
        self.settle();
    }

    fn copy_selected(&mut self) -> Option<String> {
        const SENTINEL: &str = "__MD_FIXES_SENTINEL__";
        self.visual
            .write_to_clipboard(ClipboardItem::new_string(SENTINEL.into()));
        self.key(&format!("{PRIMARY}-c"));
        self.visual
            .read_from_clipboard()
            .and_then(|item| item.text())
            .filter(|text| text != SENTINEL)
    }

    fn md_focus(&self) -> FocusHandle {
        self.visual.read(|cx| self.markdown.focus_handle(cx))
    }

    fn focus_before(&mut self) {
        let before = self.before.clone();
        self.visual.update(|window, cx| before.focus(window, cx));
        self.settle();
    }

    fn focused(&mut self) -> Option<FocusHandle> {
        self.visual.update(|window, cx| window.focused(cx))
    }

    /// Whether the keyboard focus is on the view or on something inside it.
    fn view_holds_focus(&mut self) -> bool {
        let focus = self.md_focus();
        self.visual
            .update(|window, cx| focus.contains_focused(window, cx))
    }

    /// Selects `anchor..focus` (byte offsets in the text of top-level block
    /// `block`) through the accessibility selection, and checks the block's text.
    fn select_in_block(&mut self, block: usize, block_text: &str, selection: ByteSelection) {
        let snapshot = self.snapshot();
        let runs = block_runs(&snapshot, block);
        let text: String = runs.iter().map(|(_, text, _)| text.as_str()).collect();
        assert_eq!(
            text, block_text,
            "setup: block {block} must show {block_text:?}"
        );
        let selection = TextSelection {
            anchor: position_at_byte(&runs, selection.0),
            focus: position_at_byte(&runs, selection.1),
        };
        let accepted = self.visual.update(|window, cx| {
            self.markdown.update(cx, |md, cx| {
                md.set_a11y_selection_by_id(selection, window, cx)
            })
        });
        assert!(accepted, "setup: the view must accept the selection");
        self.settle();
    }

    /// The selection the view publishes, as byte offsets in block `block`.
    fn selection_in_block(&mut self, block: usize) -> Option<ByteSelection> {
        let snapshot = self.snapshot();
        let runs = block_runs(&snapshot, block);
        let selection = snapshot
            .nodes
            .iter()
            .find_map(|(_, node)| (node.role() == Role::Document).then(|| node.text_selection()))
            .flatten()
            .copied()?;
        Some((
            byte_of_position(&runs, selection.anchor)?,
            byte_of_position(&runs, selection.focus)?,
        ))
    }
}

/// The text runs of the document's `block`-th top-level block, in reading order.
fn block_runs(update: &TreeUpdate, block: usize) -> Vec<RunEntry> {
    let map: NodeMap<'_> = update.nodes.iter().map(|(id, node)| (*id, node)).collect();
    let document = update
        .nodes
        .iter()
        .find_map(|(_, node)| (node.role() == Role::Document).then_some(node))
        .expect("a published Document node");
    let root = *document
        .children()
        .get(block)
        .unwrap_or_else(|| panic!("the document has no block {block}"));
    let mut runs = Vec::new();
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        let node = map[&id];
        if node.role() == Role::TextRun {
            runs.push((
                id,
                node.value().unwrap_or_default().to_owned(),
                node.character_lengths().to_vec(),
            ));
        }
        for &child in node.children().iter().rev() {
            stack.push(child);
        }
    }
    runs
}

fn position_at_byte(runs: &[RunEntry], byte: usize) -> TextPosition {
    let mut start = 0;
    for (index, (id, _, lengths)) in runs.iter().enumerate() {
        let len: usize = lengths.iter().map(|len| usize::from(*len)).sum();
        let last = index + 1 == runs.len();
        if byte < start + len || (last && byte == start + len) {
            let mut at = start;
            for (slot, len) in lengths.iter().enumerate() {
                if at == byte {
                    return TextPosition {
                        node: *id,
                        character_index: slot,
                    };
                }
                at += usize::from(*len);
            }
            assert_eq!(at, byte, "byte {byte} is not on a character boundary");
            return TextPosition {
                node: *id,
                character_index: lengths.len(),
            };
        }
        start += len;
    }
    panic!("byte {byte} is past the block's text runs");
}

fn byte_of_position(runs: &[RunEntry], position: TextPosition) -> Option<usize> {
    let mut start = 0;
    for (id, _, lengths) in runs {
        if *id == position.node {
            return Some(
                start
                    + lengths[..position.character_index]
                        .iter()
                        .map(|len| usize::from(*len))
                        .sum::<usize>(),
            );
        }
        start += lengths.iter().map(|len| usize::from(*len)).sum::<usize>();
    }
    None
}

// =========================================================================
// #205: shaping under a row parent and an absolutely placed parent
// =========================================================================

/// Paragraphs that wrap at the parent's width.
const PARAGRAPH_LONG: &str =
    " has enough words to wrap when its parent is narrow, and stays as it is.";
/// Paragraphs of one short line: the content is narrower than the window.
const PARAGRAPH_SHORT: &str = " is short.";

/// The document of the issue: 20 paragraphs, a list, a table, a code block,
/// and a last paragraph to append to.
fn issue_205_document(paragraph: &str) -> String {
    let mut doc = String::new();
    for index in 0..20 {
        let _ = writeln!(doc, "Paragraph {index:02}{paragraph}\n");
    }
    doc.push_str("- First item\n- Second item\n- Third item\n\n");
    doc.push_str("| Name | Value |\n| --- | --- |\n| Alpha | 1 |\n| Beta | 2 |\n\n");
    doc.push_str("```rust\nlet answer = 42;\n```\n\n");
    doc.push_str("The last paragraph");
    doc
}

#[derive(Debug)]
struct Shaping {
    first_draw: usize,
    notify_host: usize,
    notify_view: usize,
    refresh: usize,
    tail_append: usize,
    redraw_after_append: usize,
    new_block_append: usize,
}

/// Mounts the issue's document under `parent` and counts the blocks shaped by
/// the first draw, by three redraws with no change, and by two appends.
fn measure_shaping(cx: &mut TestAppContext, parent: Parent, paragraph: &str) -> Shaping {
    let mut app = cx.new_app();
    let mut fixture = FixFixture::open(&mut app, parent, &issue_205_document(paragraph));
    let first_draw = fixture.blocks_laid_out();
    let mut last = first_draw;
    let mut delta = |fixture: &FixFixture| {
        let now = fixture.blocks_laid_out();
        let delta = now - last;
        last = now;
        delta
    };

    fixture.notify_host();
    let notify_host = delta(&fixture);
    fixture.notify_view();
    let notify_view = delta(&fixture);
    fixture.refresh();
    let refresh = delta(&fixture);

    fixture.append(" grows by a few words");
    let tail_append = delta(&fixture);
    assert!(
        fixture
            .plain_text()
            .ends_with("The last paragraph grows by a few words"),
        "setup: the append must reach the last paragraph"
    );
    fixture.notify_host();
    let redraw_after_append = delta(&fixture);

    fixture.append("\n\nA new last paragraph.");
    let new_block_append = delta(&fixture);
    assert!(fixture.plain_text().ends_with("A new last paragraph."));

    Shaping {
        first_draw,
        notify_host,
        notify_view,
        refresh,
        tail_append,
        redraw_after_append,
        new_block_append,
    }
}

/// Both documents: paragraphs that wrap, and paragraphs of one short line
/// (the content is then narrower than what the parent offers).
const PARAGRAPHS: [(&str, &str); 2] = [
    ("paragraphs that wrap", PARAGRAPH_LONG),
    ("short paragraphs", PARAGRAPH_SHORT),
];

fn assert_redraws_shape_nothing(cx: &mut TestAppContext, parent: Parent) {
    let mut failures = Vec::new();
    for (name, paragraph) in PARAGRAPHS {
        let shaping = measure_shaping(cx, parent, paragraph);
        let redraws = (
            shaping.notify_host,
            shaping.notify_view,
            shaping.refresh,
            shaping.redraw_after_append,
        );
        if redraws != (0, 0, 0, 0) {
            failures.push(format!(
                "{parent:?} parent, {name}: blocks shaped by a host notify, a view notify, a window refresh, \
                 and a host notify after an append: {redraws:?} ({shaping:?})"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "a frame where nothing changed must shape no block:\n{}",
        failures.join("\n")
    );
}

#[gpui::test]
fn column_parent_redraw_shapes_no_block_and_append_shapes_only_the_changed_block(
    cx: &mut TestAppContext,
) {
    assert_redraws_shape_nothing(cx, Parent::Column);
    for (name, paragraph) in PARAGRAPHS {
        let shaping = measure_shaping(cx, Parent::Column, paragraph);
        assert_eq!(
            (shaping.tail_append, shaping.new_block_append),
            (1, 1),
            "column parent, {name}: each append changes one block and shapes it once: {shaping:?}"
        );
    }
}

#[gpui::test]
fn row_parent_redraw_without_change_shapes_no_block(cx: &mut TestAppContext) {
    assert_redraws_shape_nothing(cx, Parent::Row);
}

#[gpui::test]
fn chat_row_parent_redraw_without_change_shapes_no_block(cx: &mut TestAppContext) {
    assert_redraws_shape_nothing(cx, Parent::ChatRow);
}

#[gpui::test]
fn absolute_parent_of_content_width_redraw_without_change_shapes_no_block(cx: &mut TestAppContext) {
    assert_redraws_shape_nothing(cx, Parent::Absolute);
}

#[gpui::test]
fn append_under_row_and_absolute_parents_shapes_only_the_changed_block(cx: &mut TestAppContext) {
    // A parent may measure the changed block at more than one width in a frame
    // (its natural width, then its final width), so one changed block is shaped
    // a small constant number of times, as under `div().w(480)` (once), and
    // never the other 24 blocks.
    let mut failures = Vec::new();
    for (name, paragraph) in PARAGRAPHS {
        for parent in [Parent::Row, Parent::ChatRow, Parent::Absolute] {
            let shaping = measure_shaping(cx, parent, paragraph);
            if !(1..=4).contains(&shaping.tail_append)
                || !(1..=4).contains(&shaping.new_block_append)
            {
                failures.push(format!(
                    "{parent:?} parent, {name}: an append to the tail shaped {} blocks and a new last block shaped {} \
                     (each must be 1..=4; a column parent shapes 1 and 1): {shaping:?}",
                    shaping.tail_append, shaping.new_block_append,
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[gpui::test]
fn first_draw_under_row_and_absolute_parents_shapes_each_block_a_bounded_number_of_times(
    cx: &mut TestAppContext,
) {
    // The first draw may shape a block once for each width its parent asks for
    // (natural, final), never once for each frame.
    let mut failures = Vec::new();
    for (name, paragraph) in PARAGRAPHS {
        let column = measure_shaping(cx, Parent::Column, paragraph);
        let limit = column.first_draw * 4;
        for parent in [Parent::Row, Parent::ChatRow, Parent::Absolute] {
            let shaping = measure_shaping(cx, parent, paragraph);
            if shaping.first_draw > limit {
                failures.push(format!(
                    "{parent:?} parent, {name}: the first draw shaped {} blocks, over {limit} \
                     (4 times the column parent's {})",
                    shaping.first_draw, column.first_draw
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

struct TempSettingsFile(PathBuf);

impl TempSettingsFile {
    fn write(value: &serde_json::Value) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "yard-md-fixes-{}-{}.json",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        ));
        std::fs::write(&path, value.to_string()).expect("write temp settings");
        Self(path)
    }
}

impl Drop for TempSettingsFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[gpui::test]
fn theme_change_under_a_row_parent_shapes_every_block_again_then_nothing(cx: &mut TestAppContext) {
    // The layouts kept for a row parent's widths must not outlive a change of
    // what styles the text. (The code font cannot be changed from a test: see
    // the handoff.)
    let settings = TempSettingsFile::write(&serde_json::json!({ "theme": { "mode": "dark" } }));
    let doc = issue_205_document(PARAGRAPH_LONG);
    let mut fixture = FixFixture::open(cx, Parent::Row, &doc);
    fixture.visual.update(|_, cx| {
        yard_settings::load(cx, settings.0.clone());
        yard_ui::register_window_bar_colors(cx);
        yard_ui::register_theme_setting(cx);
        yard_ui::register_accessibility_setting(cx);
        yard_ui::finish_theme_startup(cx);
    });
    fixture.settle();
    fixture.notify_host();

    let before = fixture.blocks_laid_out();
    let task = fixture.visual.update(|_, cx| {
        yard_settings::write_value(cx, "theme", "mode", serde_json::json!("light"))
    });
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    fixture.visual.update(|_, cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    fixture.visual.run_until_parked();
    assert_eq!(
        slot.borrow_mut().take().expect("task did not complete"),
        yard_settings::WriteOutcome::Written
    );
    fixture.settle();
    let after_theme = fixture.blocks_laid_out();
    // 20 paragraphs, 3 items, 6 cells, 1 code block and the last paragraph.
    assert!(
        after_theme - before >= 31,
        "a theme change under a row parent must shape every block again, shaped {}",
        after_theme - before
    );

    fixture.notify_host();
    fixture.notify_view();
    fixture.refresh();
    assert_eq!(
        fixture.blocks_laid_out(),
        after_theme,
        "after the theme change, a frame where nothing changed must shape no block under a row parent"
    );
}

// =========================================================================
// #207: the widest cell of a table column stays on one line
// =========================================================================

/// The issue's four kinds of text, `len` characters long: one word of letters,
/// `Wide` words, digits, and hyphenated letters.
fn cell_texts(len: usize) -> [String; 4] {
    let cycle = |pattern: &str| -> String {
        let mut text: String = pattern.chars().cycle().take(len).collect();
        if text.ends_with(' ') {
            text.pop();
            text.push('e');
        }
        text
    };
    [
        cycle("abcdefghijklmnopqrstuvwxyz"),
        cycle("Wide "),
        cycle("1234567890"),
        cycle("ab-"),
    ]
}

#[gpui::test]
fn widest_cell_of_a_one_column_table_stays_on_one_line_from_2_to_30_characters(
    cx: &mut TestAppContext,
) {
    assert_eq!(cell_texts(3)[0], "abc");
    assert_eq!(cell_texts(14)[1], "Wide Wide Wide");

    let mut fixture = FixFixture::open(cx, Parent::Column, "");
    let mut wrapped = Vec::new();
    for len in 2..=30 {
        for text in cell_texts(len) {
            assert_eq!(text.chars().count(), len);
            fixture.set_text(&format!("| H |\n| --- |\n| {text} |"));
            assert_eq!(fixture.plain_text(), format!("H\n{text}"));
            // The header cell `H` is one line. A body cell of one line is as
            // tall, but for the table's 1 px bottom line; a second line adds a
            // whole line height.
            let header = fixture.bounds("markdown-cell-0-0");
            let body = fixture.bounds("markdown-cell-1-0");
            if body.size.height > header.size.height + px(2.) {
                wrapped.push(format!(
                    "{text:?} ({len} characters): cell height {:?}, one line is {:?}",
                    body.size.height, header.size.height
                ));
            }
        }
    }
    assert!(
        wrapped.is_empty(),
        "the widest cell of a column must stay on one line, but {} of 116 cells wrapped:\n{}",
        wrapped.len(),
        wrapped.join("\n")
    );
}

// =========================================================================
// #208: a focused link keeps its focus while its block grows
// =========================================================================

fn open_with_link_log(cx: &mut TestAppContext, text: &'static str) -> (FixFixture, UrlLog) {
    let opened: UrlLog = Rc::default();
    let log = opened.clone();
    let fixture = FixFixture::open_with(cx, Parent::Column, move |window, cx| {
        Markdown::new(text, window, cx)
            .label("Doc")
            .on_link(move |url, _, _| log.borrow_mut().push(url.to_owned()))
    });
    (fixture, opened)
}

/// Moves the keyboard focus from before the view to its `stop`-th link.
fn tab_to_link(fixture: &mut FixFixture, stop: usize) {
    fixture.focus_before();
    let view = fixture.md_focus();
    fixture.key("tab");
    if fixture.focused() == Some(view) {
        fixture.key("tab");
    }
    for _ in 0..stop {
        fixture.key("tab");
    }
}

#[gpui::test]
fn focused_link_in_last_paragraph_keeps_focus_and_opens_after_its_block_grows(
    cx: &mut TestAppContext,
) {
    let (mut fixture, opened) = open_with_link_log(
        cx,
        "An earlier paragraph.\n\nSee [the link](https://x.example/a) and",
    );
    tab_to_link(&mut fixture, 0);
    fixture.key("enter");
    assert_eq!(
        *opened.borrow(),
        vec!["https://x.example/a".to_owned()],
        "setup: `enter` on the focused link opens it"
    );
    opened.borrow_mut().clear();
    let link_focus = fixture.focused().expect("setup: the link holds the focus");
    assert!(fixture.view_holds_focus());

    fixture.append(" more text");
    assert_eq!(
        fixture.plain_text(),
        "An earlier paragraph.\n\nSee the link and more text"
    );

    assert!(
        fixture.view_holds_focus(),
        "the view must still hold the focus after the link's block grew"
    );
    assert_eq!(
        fixture.focused(),
        Some(link_focus),
        "the focus must stay on the same link after its block grew"
    );
    fixture.key("enter");
    assert_eq!(
        *opened.borrow(),
        vec!["https://x.example/a".to_owned()],
        "`enter` must open the focused link through `.on_link` after its block grew"
    );
    assert!(fixture.view_holds_focus());
}

#[gpui::test]
fn focused_second_link_keeps_focus_by_its_place_while_its_block_changes_around_it(
    cx: &mut TestAppContext,
) {
    let (mut fixture, opened) = open_with_link_log(
        cx,
        "See [first](https://x.example/1) and [second](https://x.example/2) then",
    );
    tab_to_link(&mut fixture, 1);
    fixture.key("enter");
    assert_eq!(
        *opened.borrow(),
        vec!["https://x.example/2".to_owned()],
        "setup: the second link holds the focus"
    );
    opened.borrow_mut().clear();

    // The block grows, then a third link arrives after the focused one.
    fixture.append(" more");
    fixture.append(" and [third](https://x.example/3).");
    assert_eq!(
        fixture.plain_text(),
        "See first and second then more and third."
    );

    assert!(
        fixture.view_holds_focus(),
        "the view must still hold the focus after the block changed around the focused link"
    );
    fixture.key("enter");
    assert_eq!(
        *opened.borrow(),
        vec!["https://x.example/2".to_owned()],
        "`enter` must still open the second link, matched by its place among the block's links"
    );
}

// =========================================================================
// #208: a selection end inside `&fjlig;` in a block that did not change
// =========================================================================

#[gpui::test]
fn selection_of_j_inside_fjlig_stays_exactly_j_after_an_append_to_another_block(
    cx: &mut TestAppContext,
) {
    // `&fjlig;` shows `fj`: two characters from one source range.
    for (direction, selection) in [("forward", (3, 4)), ("backward", (4, 3))] {
        let mut app = cx.new_app();
        let mut fixture = FixFixture::open(&mut app, Parent::Column, "x &fjlig; y\n\nTail");
        assert_eq!(fixture.plain_text(), "x fj y\n\nTail");
        fixture.select_in_block(0, "x fj y", selection);
        assert_eq!(fixture.copy_selected().as_deref(), Some("j"));
        assert_eq!(fixture.selection_in_block(0), Some(selection));

        for (step, chunk) in [" grows", "\n\nA new block."].into_iter().enumerate() {
            fixture.append(chunk);
            assert_eq!(
                fixture.copy_selected().as_deref(),
                Some("j"),
                "{direction}: the selection `j` inside `&fjlig;` must stay exactly `j` after append #{step} to another block"
            );
            assert_eq!(
                fixture.selection_in_block(0),
                Some(selection),
                "{direction}: both selection ends must keep their offsets and direction after append #{step}"
            );
        }
    }
}

// =========================================================================
// #156 item 2: code spans with line breaks
// =========================================================================

struct SpanCase {
    name: &'static str,
    source: &'static str,
    /// The text of block 0 as shown: each line break is a space.
    shown: &'static str,
    /// What is appended as a new block, leaving block 0 as it was.
    new_block: &'static str,
    selections: &'static [&'static str],
}

const SPAN_CASES: &[SpanCase] = &[
    SpanCase {
        name: "LF, three lines",
        source: "`one\ntwo\nthree four` rest",
        shown: "one two three four rest",
        new_block: "\n\nNext block.",
        selections: &["three", "four res"],
    },
    SpanCase {
        name: "LF, two lines",
        source: "`a\nb c` multi line code",
        shown: "a b c multi line code",
        new_block: "\n\nNext block.",
        selections: &[" c"],
    },
    SpanCase {
        name: "CRLF, three lines",
        source: "`one\r\ntwo\r\nthree four` rest",
        shown: "one two three four rest",
        new_block: "\r\n\r\nNext block.",
        selections: &["three", "four res"],
    },
    SpanCase {
        name: "CRLF, two lines",
        source: "`a\r\nb c` multi line code",
        shown: "a b c multi line code",
        new_block: "\r\n\r\nNext block.",
        selections: &[" c"],
    },
    SpanCase {
        name: "inside a quote",
        source: "> `one\n> two\n> three four` rest",
        shown: "one two three four rest",
        new_block: "\n\nNext block.",
        selections: &["three", "four res"],
    },
    SpanCase {
        name: "inside a quote, two lines",
        source: "> `a\n> b c` multi line code",
        shown: "a b c multi line code",
        new_block: "\n\nNext block.",
        selections: &[" c"],
    },
    SpanCase {
        name: "edge spaces the parser drops",
        source: "` x\ny ` tail words",
        shown: "x y tail words",
        new_block: "\n\nNext block.",
        selections: &["y", "y tail"],
    },
];

/// A line break in a code span shows as one space (a CRLF too). Says so when
/// the case's source shows something else, so its selections cannot be placed.
fn shown_text_failure(cx: &mut TestAppContext, case: &SpanCase) -> Option<String> {
    let mut app = cx.new_app();
    let fixture = FixFixture::open(&mut app, Parent::Column, case.source);
    let shown = fixture.plain_text();
    (shown != case.shown).then(|| {
        format!(
            "{}: {:?} shows {shown:?}, not {:?} (each line break is one space)",
            case.name, case.source, case.shown
        )
    })
}

#[gpui::test]
fn selection_in_code_span_with_line_breaks_is_unchanged_by_an_append_that_leaves_its_block(
    cx: &mut TestAppContext,
) {
    let mut failures = Vec::new();
    for case in SPAN_CASES {
        if let Some(failure) = shown_text_failure(cx, case) {
            failures.push(failure);
            continue;
        }
        for selected in case.selections {
            let start = case.shown.find(selected).expect("selection is in the text");
            let end = start + selected.len();
            for (direction, selection) in [("forward", (start, end)), ("backward", (end, start))] {
                let mut app = cx.new_app();
                let mut fixture = FixFixture::open(&mut app, Parent::Column, case.source);
                fixture.select_in_block(0, case.shown, selection);
                assert_eq!(
                    fixture.copy_selected().as_deref(),
                    Some(*selected),
                    "setup: {}: {selected:?} is selected",
                    case.name
                );

                fixture.append(case.new_block);
                assert_eq!(
                    fixture.plain_text(),
                    format!("{}\n\nNext block.", case.shown),
                    "{}: the append must add a block and leave block 0 as it was",
                    case.name
                );
                let copied = fixture.copy_selected();
                let now = fixture.selection_in_block(0);
                if copied.as_deref() != Some(*selected) || now != Some(selection) {
                    failures.push(format!(
                        "{}, {direction}: the selection {selected:?} ({selection:?}) became {copied:?} ({now:?})",
                        case.name
                    ));
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "a selection in a code span with line breaks must be unchanged by an append that leaves its block as it was:\n{}",
        failures.join("\n")
    );
}

#[gpui::test]
fn every_character_of_a_code_span_with_line_breaks_maps_to_its_own_source(cx: &mut TestAppContext) {
    // The source map is not public. It is read here through what it decides:
    // when a block changes, each selection end goes to its source position and
    // back. With an exact map every one-character selection of the block comes
    // back as it was, also the space shown for a line break (which maps to the
    // whole break: both characters of a CRLF, and the next line's `> `).
    let mut failures = Vec::new();
    for case in SPAN_CASES {
        if let Some(failure) = shown_text_failure(cx, case) {
            failures.push(failure);
            continue;
        }
        let mut app = cx.new_app();
        let mut fixture = FixFixture::open(&mut app, Parent::Column, case.source);
        let mut shown = case.shown.to_owned();
        for (start, character) in case.shown.char_indices() {
            let end = start + character.len_utf8();
            for selection in [(start, end), (end, start)] {
                fixture.select_in_block(0, &shown, selection);
                assert_eq!(
                    fixture.copy_selected(),
                    Some(character.to_string()),
                    "setup: {}: character {start} is selected",
                    case.name
                );
                // Grow block 0 itself, so its selection ends are mapped.
                fixture.append(" z");
                shown.push_str(" z");
                let copied = fixture.copy_selected();
                let now = fixture.selection_in_block(0);
                if copied != Some(character.to_string()) || now != Some(selection) {
                    failures.push(format!(
                        "{}: character {start} {character:?} selected as {selection:?} became {copied:?} ({now:?})",
                        case.name
                    ));
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "each shown character of a code span with line breaks must map to its own source \
         (a one-character selection must survive a change of its block):\n{}",
        failures.join("\n")
    );
}

// =========================================================================
// #156 item 2, review finding 1: code spans in lists and quotes, when an
// append changes how the span parses
// =========================================================================
//
// The contract's section 3: `append` keeps the selection, held in source
// positions, and places it again when its parse is swapped in. Its ends stay
// on the same source text, each end keeps its side, and a selection lying
// wholly in markup that disappears becomes a caret where that markup was.
//
// Appending one backtick to a source that ends with a code span leaves the
// span unclosed (its closing run is now two backticks), so the block shows as
// plain text: the backticks show, the line break is the space of a soft break,
// and the paragraph drops the spaces at the edges of its lines. Every
// selection end of the old parse goes through the source map of the code
// span, which must therefore name the right source for every shown character:
// the container's indentation and quote markers of a continuation line belong
// to the line break, never to the characters after it.

/// A source that ends with a code span (or with an unclosed one), what its
/// block shows, and what it shows once one backtick is appended.
struct ReparseCase {
    name: &'static str,
    source: &'static str,
    shown: &'static str,
    after: &'static str,
    /// For each shown character, in order: where its forward selection is in
    /// `after`. An empty range is a caret: the character is gone.
    chars: &'static [ByteSelection],
    /// For a caret before each shown character, and one at the end: its offset
    /// in `after`.
    carets: &'static [usize],
}

// `a`, the line break, one space of content, `b`.
const A_BREAK_SPACE_B: (&[ByteSelection], &[usize]) =
    (&[(1, 2), (2, 3), (3, 3), (3, 4)], &[0, 2, 3, 3, 4]);
// `a`, the line break, `b`.
const A_BREAK_B: (&[ByteSelection], &[usize]) = (&[(1, 2), (2, 3), (3, 4)], &[0, 2, 3, 4]);
// `a`, one space of content, the line break, one space of content, `b`.
const A_SPACE_BREAK_SPACE_B: (&[ByteSelection], &[usize]) = (
    &[(1, 2), (2, 2), (2, 3), (3, 3), (3, 4)],
    &[0, 2, 2, 3, 3, 4],
);
// The line break, one space of content, `b`.
const BREAK_SPACE_B: (&[ByteSelection], &[usize]) = (&[(1, 2), (2, 2), (2, 3)], &[0, 2, 2, 3]);
// One space of content, `x`, one space of content: the span drops the spaces
// of its first and last line breaks, as CommonMark strips one space each side.
const SPACE_X_SPACE: (&[ByteSelection], &[usize]) = (&[(2, 2), (2, 3), (3, 3)], &[0, 2, 3, 3]);
// Two backticks, `a`, the soft break, `b`, one backtick: the block becomes a
// code span that shows `a`, the line break, one space of content, `b`.
const BECOMES_A_SPAN: (&[ByteSelection], &[usize]) = (
    &[(0, 0), (0, 0), (0, 1), (1, 2), (3, 4), (4, 4)],
    &[0, 0, 0, 1, 2, 4, 4],
);

/// The same spans with no container around them: the reference.
const REPARSE_CASES_OUTSIDE: &[ReparseCase] = &[
    ReparseCase {
        name: "paragraph, a space of content after the line break",
        source: "`a\n b`",
        shown: "a  b",
        after: "`a b``",
        chars: A_BREAK_SPACE_B.0,
        carets: A_BREAK_SPACE_B.1,
    },
    ReparseCase {
        name: "paragraph, no space of content",
        source: "`a\nb`",
        shown: "a b",
        after: "`a b``",
        chars: A_BREAK_B.0,
        carets: A_BREAK_B.1,
    },
    ReparseCase {
        name: "paragraph, spaces of content on both sides of the line break",
        source: "`a \n b`",
        shown: "a   b",
        after: "`a b``",
        chars: A_SPACE_BREAK_SPACE_B.0,
        carets: A_SPACE_BREAK_SPACE_B.1,
    },
    ReparseCase {
        name: "paragraph, three spaces of content after the line break",
        source: "`a \n   b`",
        shown: "a     b",
        after: "`a b``",
        chars: &[(1, 2), (2, 2), (2, 3), (3, 3), (3, 3), (3, 3), (3, 4)],
        carets: &[0, 2, 2, 3, 3, 3, 3, 4],
    },
    ReparseCase {
        name: "paragraph, the span starts with a line break",
        source: "`\n b`",
        shown: "  b",
        after: "` b``",
        chars: BREAK_SPACE_B.0,
        carets: BREAK_SPACE_B.1,
    },
    ReparseCase {
        name: "paragraph, the span starts and ends with a line break",
        source: "`\n x \n`",
        shown: " x ",
        after: "` x ``",
        chars: SPACE_X_SPACE.0,
        carets: SPACE_X_SPACE.1,
    },
    ReparseCase {
        name: "paragraph, the append closes the span",
        source: "``a\n b`",
        shown: "``a b`",
        after: "a  b",
        chars: BECOMES_A_SPAN.0,
        carets: BECOMES_A_SPAN.1,
    },
];

/// The spans inside a list, a quote, or both. A continuation line starts with
/// the list's indentation and the quote's markers, which are not content.
const REPARSE_CASES_IN_CONTAINERS: &[ReparseCase] = &[
    ReparseCase {
        name: "list item",
        source: "- `a\n   b`",
        shown: "a  b",
        after: "`a b``",
        chars: A_BREAK_SPACE_B.0,
        carets: A_BREAK_SPACE_B.1,
    },
    ReparseCase {
        name: "list item, CRLF",
        source: "- `a\r\n   b`",
        shown: "a  b",
        after: "`a b``",
        chars: A_BREAK_SPACE_B.0,
        carets: A_BREAK_SPACE_B.1,
    },
    ReparseCase {
        name: "list item in a list item",
        source: "- - `a\n     b`",
        shown: "a  b",
        after: "`a b``",
        chars: A_BREAK_SPACE_B.0,
        carets: A_BREAK_SPACE_B.1,
    },
    ReparseCase {
        name: "list item in a quote",
        source: "> - `a\n>    b`",
        shown: "a  b",
        after: "`a b``",
        chars: A_BREAK_SPACE_B.0,
        carets: A_BREAK_SPACE_B.1,
    },
    ReparseCase {
        name: "quote",
        source: "> `a\n>  b`",
        shown: "a  b",
        after: "`a b``",
        chars: A_BREAK_SPACE_B.0,
        carets: A_BREAK_SPACE_B.1,
    },
    ReparseCase {
        name: "quote in a list item, two spaces of list indentation before the marker",
        source: "- > `a\n  > b`",
        shown: "a b",
        after: "`a b``",
        chars: A_BREAK_B.0,
        carets: A_BREAK_B.1,
    },
    ReparseCase {
        name: "quote in a list item, a space of content",
        source: "- > `a\n  >  b`",
        shown: "a  b",
        after: "`a b``",
        chars: A_BREAK_SPACE_B.0,
        carets: A_BREAK_SPACE_B.1,
    },
    ReparseCase {
        name: "quote in a list item, four spaces of list indentation before the marker",
        source: "10. > `a\n    > b`",
        shown: "a b",
        after: "`a b``",
        chars: A_BREAK_B.0,
        carets: A_BREAK_B.1,
    },
    ReparseCase {
        name: "quote in a list item, four spaces of list indentation and a space of content",
        source: "10. > `a\n    >  b`",
        shown: "a  b",
        after: "`a b``",
        chars: A_BREAK_SPACE_B.0,
        carets: A_BREAK_SPACE_B.1,
    },
    ReparseCase {
        name: "quote in a list item in a list item, a space of content",
        source: "- - > `a\n    >  b`",
        shown: "a  b",
        after: "`a b``",
        chars: A_BREAK_SPACE_B.0,
        carets: A_BREAK_SPACE_B.1,
    },
    ReparseCase {
        name: "list item, spaces of content on both sides of the line break",
        source: "- `a \n   b`",
        shown: "a   b",
        after: "`a b``",
        chars: A_SPACE_BREAK_SPACE_B.0,
        carets: A_SPACE_BREAK_SPACE_B.1,
    },
    ReparseCase {
        name: "list item, the span starts with a line break",
        source: "- `\n   b`",
        shown: "  b",
        after: "` b``",
        chars: BREAK_SPACE_B.0,
        carets: BREAK_SPACE_B.1,
    },
    ReparseCase {
        name: "list item, the span starts and ends with a line break",
        source: "- `\n   x \n  `",
        shown: " x ",
        after: "` x ``",
        chars: SPACE_X_SPACE.0,
        carets: SPACE_X_SPACE.1,
    },
    ReparseCase {
        name: "list item, the append closes the span",
        source: "- ``a\n   b`",
        shown: "``a b`",
        after: "a  b",
        chars: BECOMES_A_SPAN.0,
        carets: BECOMES_A_SPAN.1,
    },
    ReparseCase {
        name: "quote in a list item, the append closes the span",
        source: "- > ``a\n  >  b`",
        shown: "``a b`",
        after: "a  b",
        chars: BECOMES_A_SPAN.0,
        carets: BECOMES_A_SPAN.1,
    },
];

/// Selects `selection` in the block of `case`, appends one backtick, and says
/// what is wrong with the selection the new parse holds, if anything.
fn reparse_failure(
    cx: &mut TestAppContext,
    case: &ReparseCase,
    what: &str,
    selection: ByteSelection,
    expected: ByteSelection,
) -> Option<String> {
    let mut app = cx.new_app();
    let mut fixture = FixFixture::open(&mut app, Parent::Column, case.source);
    let shown = fixture.plain_text();
    if shown != case.shown {
        return Some(format!(
            "{}: {:?} shows {shown:?}, not {:?}",
            case.name, case.source, case.shown
        ));
    }
    fixture.select_in_block(0, case.shown, selection);

    fixture.append("`");
    let after = fixture.plain_text();
    if after != case.after {
        return Some(format!(
            "{}: with one more backtick {:?} shows {after:?}, not {:?}",
            case.name, case.source, case.after
        ));
    }
    let (low, high) = (expected.0.min(expected.1), expected.0.max(expected.1));
    let expected_copy = (low != high).then(|| case.after[low..high].to_owned());
    let now = fixture.selection_in_block(0);
    let copied = fixture.copy_selected();
    (now != Some(expected) || copied != expected_copy).then(|| {
        format!(
            "{} ({:?}): {what} {selection:?} must become {expected:?} in {:?} (copy {expected_copy:?}), \
             got {now:?} (copy {copied:?})",
            case.name, case.source, case.after
        )
    })
}

/// Every shown character, forward and backward, and every caret of each case.
fn reparse_failures(cx: &mut TestAppContext, cases: &[ReparseCase]) -> Vec<String> {
    let mut failures = Vec::new();
    for case in cases {
        assert_eq!(case.chars.len(), case.shown.len(), "{}", case.name);
        assert_eq!(case.carets.len(), case.shown.len() + 1, "{}", case.name);
        for (start, expected) in case.chars.iter().enumerate() {
            let character = &case.shown[start..start + 1];
            failures.extend(reparse_failure(
                cx,
                case,
                &format!("the forward selection of character {start} {character:?}"),
                (start, start + 1),
                *expected,
            ));
            failures.extend(reparse_failure(
                cx,
                case,
                &format!("the backward selection of character {start} {character:?}"),
                (start + 1, start),
                (expected.1, expected.0),
            ));
        }
        for (at, expected) in case.carets.iter().enumerate() {
            failures.extend(reparse_failure(
                cx,
                case,
                &format!("the caret at {at}"),
                (at, at),
                (*expected, *expected),
            ));
        }
    }
    failures
}

#[gpui::test]
fn selection_of_b_in_a_list_item_code_span_is_kept_when_a_backtick_reopens_the_span(
    cx: &mut TestAppContext,
) {
    // The review's case. `- ` makes the second line's first two spaces the
    // list's indentation; the third is content, so the span shows `a  b`.
    const SOURCE: &str = "- `a\n   b`";
    const SHOWN: &str = "a  b";
    const AFTER: &str = "`a b``";
    let selections: [(&str, ByteSelection, ByteSelection, Option<&str>); 4] = [
        ("`b` selected forward", (3, 4), (3, 4), Some("b")),
        ("`b` selected backward", (4, 3), (4, 3), Some("b")),
        ("a caret before `b`", (3, 3), (3, 3), None),
        ("a caret after `b`", (4, 4), (4, 4), None),
    ];
    let mut failures = Vec::new();
    for (what, selection, expected, expected_copy) in selections {
        let mut app = cx.new_app();
        let mut fixture = FixFixture::open(&mut app, Parent::Column, SOURCE);
        fixture.select_in_block(0, SHOWN, selection);
        assert_eq!(
            fixture.copy_selected().as_deref(),
            expected_copy,
            "setup: {what}"
        );

        fixture.append("`");
        assert_eq!(
            fixture.plain_text(),
            AFTER,
            "one more backtick leaves the span unclosed, so the block shows its source text"
        );
        let now = fixture.selection_in_block(0);
        let copied = fixture.copy_selected();
        if now != Some(expected) || copied.as_deref() != expected_copy {
            failures.push(format!(
                "{what} {selection:?}: must be {expected:?} in {AFTER:?} (copy {expected_copy:?}), \
                 got {now:?} (copy {copied:?})"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "a selection end on `b` stays on the source text `b` when an append changes how its code span parses \
         ({SOURCE:?} plus one backtick):\n{}",
        failures.join("\n")
    );
}

#[gpui::test]
fn code_span_outside_containers_keeps_every_selection_when_an_append_changes_its_parse(
    cx: &mut TestAppContext,
) {
    let failures = reparse_failures(cx, REPARSE_CASES_OUTSIDE);
    assert!(
        failures.is_empty(),
        "every shown character of a code span with line breaks maps to its own source, so each selection and \
         caret is placed again on the same source text when one more backtick changes the parse:\n{}",
        failures.join("\n")
    );
}

#[gpui::test]
fn code_span_in_lists_and_quotes_keeps_every_selection_when_an_append_changes_its_parse(
    cx: &mut TestAppContext,
) {
    let failures = reparse_failures(cx, REPARSE_CASES_IN_CONTAINERS);
    assert!(
        failures.is_empty(),
        "inside a list or a quote, a continuation line's indentation and quote markers belong to the line break; \
         the characters after them map to their own source, as the same span outside a container does:\n{}",
        failures.join("\n")
    );
}
