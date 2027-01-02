//! The text of a Markdown view as AccessKit's pinned AT-SPI adapter exposes
//! it on Linux (#209), read through `accesskit_consumer` the way
//! `accesskit_atspi_common` 0.19.1 reads it (`src/node.rs`):
//!
//! - a node's name is its value for a `Label`, and its label for any other role
//!   (`NodeWrapper::name`);
//! - a node has the Text interface only while it supports text ranges: a
//!   `Document`, a `Label`, a `Terminal`, or a text input, with at least one
//!   text run below it (`NodeWrapper::supports_text`,
//!   `accesskit_consumer::Node::supports_text_ranges`);
//! - a `value` on any other node reaches nothing.
//!
//! AT-SPI has no signal for a changed set of interfaces: a client keeps the
//! set it got when it first saw the node. So a document that is published
//! without text first (an empty view, then `set_text` or `append`) must have
//! the Text interface from its first tree.

#[allow(dead_code)]
#[path = "support/a11y.rs"]
mod a11y;

use accesskit_consumer::{FilterResult, NodeRef as ConsumerNode, Tree, common_filter};
use gpui::{
    AppContext, ClipboardItem, Context, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, KeyUpEvent, Keystroke, ParentElement, Render, Styled, TestAppContext,
    VisualTestContext, Window,
    accesskit::{Node, NodeId, Role, TextPosition, TextSelection, TreeUpdate},
    div, px, size,
};
use std::collections::{HashMap, HashSet};
use yard_ui::{Markdown, bind_rich_text_keys, v_flex};

#[cfg(target_os = "macos")]
const PRIMARY: &str = "cmd";
#[cfg(not(target_os = "macos"))]
const PRIMARY: &str = "ctrl";

type NodeMap<'a> = HashMap<NodeId, &'a Node>;
/// A link's name and its URL, as the adapter exposes them.
type LinkList = Vec<(String, Option<String>)>;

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

struct LinuxHost {
    root: FocusHandle,
    markdown: Entity<Markdown>,
}

impl Render for LinuxHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        a11y::record_frame(window, cx);
        v_flex()
            .size_full()
            .p_4()
            .track_focus(&self.root)
            .child(div().w(px(560.)).child(self.markdown.clone()))
    }
}

struct LinuxFixture {
    visual: VisualTestContext,
    markdown: Entity<Markdown>,
}

impl LinuxFixture {
    fn open(cx: &mut TestAppContext, text: &str) -> Self {
        init_app(cx);
        let owned = text.to_owned();
        let window = cx.open_window(size(px(700.), px(1200.)), move |window, cx| {
            let markdown =
                cx.new(|cx| Markdown::new(owned.as_str(), window, cx).label("Markdown document"));
            LinuxHost {
                root: cx.focus_handle(),
                markdown,
            }
        });
        let markdown = window
            .read_with(cx, |host, _| host.markdown.clone())
            .unwrap();
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        visual.simulate_accessibility_activation();
        visual.update(|window, cx| {
            window.activate_window();
            markdown.focus_handle(cx).focus(window, cx);
        });
        settle_scheduled(&mut visual);
        Self { visual, markdown }
    }

    fn settle(&mut self) {
        settle_scheduled(&mut self.visual);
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

    fn plain_text(&self) -> String {
        self.markdown
            .read_with(&self.visual, |md, _| md.plain_text().to_owned())
    }

    /// Every tree the view has handed to GPUI since the last call.
    fn take_updates(&mut self) -> Vec<TreeUpdate> {
        a11y::take_frames(&mut self.visual)
    }

    fn snapshot(&mut self) -> TreeUpdate {
        a11y::draw_active_tree(&mut self.visual)
    }

    fn key(&mut self, key: &str) {
        let os = self.visual.read(|cx| cx.platform_info().os);
        let keystroke = Keystroke::parse_with_os(key, os)
            .unwrap()
            .with_simulated_ime();
        self.visual
            .update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
        self.visual.simulate_event(KeyUpEvent { keystroke });
        self.settle();
    }

    fn copy_selected(&mut self) -> Option<String> {
        const SENTINEL: &str = "__LINUX_TEXT_SENTINEL__";
        self.visual
            .write_to_clipboard(ClipboardItem::new_string(SENTINEL.into()));
        self.key(&format!("{PRIMARY}-c"));
        self.visual
            .read_from_clipboard()
            .and_then(|item| item.text())
            .filter(|text| text != SENTINEL)
    }

    fn set_a11y_selection(&mut self, selection: TextSelection) -> bool {
        let accepted = self.visual.update(|window, cx| {
            self.markdown.update(cx, |md, cx| {
                md.set_a11y_selection_by_id(selection, window, cx)
            })
        });
        self.settle();
        accepted
    }
}

/// Checks document references before reading GPUI's drawn window tree.
fn window_tree(update: &TreeUpdate, context: &str) -> Tree {
    let map: NodeMap<'_> = update.nodes.iter().map(|(id, node)| (*id, node)).collect();
    assert_eq!(
        map.len(),
        update.nodes.len(),
        "{context}: every node id is published once"
    );
    let documents: Vec<NodeId> = update
        .nodes
        .iter()
        .filter_map(|(id, node)| (node.role() == Role::Document).then_some(*id))
        .collect();
    assert_eq!(
        documents.len(),
        1,
        "{context}: the view publishes one Document node"
    );
    let mut nodes = Vec::new();
    let mut visited = HashSet::new();
    let mut stack = vec![documents[0]];
    while let Some(id) = stack.pop() {
        assert!(visited.insert(id), "{context}: node {id:?} has two parents");
        let node = *map
            .get(&id)
            .unwrap_or_else(|| panic!("{context}: node {id:?} is referred to but not published"));
        nodes.push((id, node.clone()));
        stack.extend(node.children().iter().rev().copied());
    }
    Tree::new(update.clone(), true)
}

/// `accesskit_atspi_common::NodeWrapper::name`.
fn atspi_name(node: &ConsumerNode<'_>) -> String {
    if node.label_comes_from_value() {
        node.value()
    } else {
        node.label()
    }
    .unwrap_or_default()
}

/// The node's whole text through the AT-SPI Text interface, when it has one
/// (`NodeWrapper::supports_text`, `PlatformNode::text`).
fn atspi_text(node: &ConsumerNode<'_>) -> Option<String> {
    node.supports_text_ranges()
        .then(|| node.document_range().text())
}

/// A heading, paragraph, cell or code block as the adapter exposes it.
#[derive(Debug)]
struct BlockView {
    role: Role,
    /// The words the block draws: the text runs it holds.
    words: String,
    name: String,
    text: Option<String>,
}

/// What the adapter exposes for the view's document.
#[derive(Debug)]
struct LinuxView {
    name: String,
    /// The document's whole text, when it has the Text interface.
    text: Option<String>,
    /// The text selection, when the document has the Text interface.
    selection: Option<String>,
    blocks: Vec<BlockView>,
    links: LinkList,
}

fn linux_view(update: &TreeUpdate, context: &str) -> LinuxView {
    let tree = window_tree(update, context);
    let state = tree.state();
    let window = state.root();
    assert_eq!(window.role(), Role::Window);
    let document = window
        .filtered_children(&common_filter)
        .find(|node| node.role() == Role::Document)
        .unwrap_or_else(|| panic!("{context}: the adapter exposes the Document"));

    let mut blocks = Vec::new();
    let mut links = Vec::new();
    let mut stack: Vec<ConsumerNode<'_>> = document.filtered_children(&common_filter).collect();
    stack.reverse();
    while let Some(node) = stack.pop() {
        assert_eq!(common_filter(&node), FilterResult::Include);
        match node.role() {
            Role::Heading | Role::Paragraph | Role::Cell | Role::ColumnHeader | Role::Code => {
                let words: String = node
                    .children()
                    .filter(|child| child.role() == Role::TextRun)
                    .filter_map(|run| run.data().value())
                    .collect();
                blocks.push(BlockView {
                    role: node.role(),
                    words,
                    name: atspi_name(&node),
                    text: atspi_text(&node),
                });
            }
            Role::Link => links.push((
                atspi_name(&node),
                node.supports_url()
                    .then(|| node.url().map(ToOwned::to_owned))
                    .flatten(),
            )),
            _ => {}
        }
        let mut children: Vec<ConsumerNode<'_>> = node.filtered_children(&common_filter).collect();
        children.reverse();
        stack.extend(children);
    }
    LinuxView {
        name: atspi_name(&document),
        text: atspi_text(&document),
        selection: document
            .supports_text_ranges()
            .then(|| document.text_selection().map(|range| range.text()))
            .flatten(),
        blocks,
        links,
    }
}

/// Every block's words must reach AT-SPI: as the block's own name, as its own
/// text, or in the document's text. Returns what does not.
fn unreadable_blocks(view: &LinuxView) -> Vec<String> {
    let document_text = view.text.as_deref().unwrap_or_default();
    view.blocks
        .iter()
        .filter(|block| !block.words.trim().is_empty())
        .filter(|block| {
            let words = block.words.as_str();
            !(block.name.contains(words)
                || block
                    .text
                    .as_deref()
                    .is_some_and(|text| text.contains(words))
                || document_text.contains(words))
        })
        .map(|block| {
            format!(
                "{:?} {:?} (name {:?}, own text {:?})",
                block.role, block.words, block.name, block.text
            )
        })
        .collect()
}

/// Nodes that would make a screen reader on macOS or Windows read a block
/// twice: the block's words are in the document's text runs, so no other node
/// (but a link, which names itself) may also carry them as its label or value.
fn nodes_repeating_block_text(update: &TreeUpdate) -> Vec<String> {
    let map: NodeMap<'_> = update.nodes.iter().map(|(id, node)| (*id, node)).collect();
    let mut block_texts = Vec::new();
    for (_, node) in &update.nodes {
        let words: String = node
            .children()
            .iter()
            .filter_map(|child| map.get(child))
            .filter(|child| child.role() == Role::TextRun)
            .filter_map(|run| run.value())
            .collect();
        if !words.trim().is_empty() {
            block_texts.push(words);
        }
    }
    let mut repeated = Vec::new();
    for (id, node) in &update.nodes {
        if matches!(node.role(), Role::TextRun | Role::Link) {
            continue;
        }
        for (kind, carried) in [("label", node.label()), ("value", node.value())] {
            let Some(carried) = carried else { continue };
            if let Some(words) = block_texts
                .iter()
                .find(|words| carried.contains(words.trim()))
            {
                repeated.push(format!(
                    "{:?} {id:?} has the {kind} {carried:?}, which repeats the text runs {words:?}",
                    node.role()
                ));
            }
        }
    }
    repeated
}

const SAMPLE_DOC: &str = "\
# Level One

## Level Two

Read the [Example Guide](https://example.com/a11y) carefully, then the [second link](https://example.com/two).

- First item
- Second item

+ [x] Finished task
+ [ ] Pending task

> A quoted sentence.

```rust
let answer = 42;
```

| Metric | Value |
| --- | --- |
| Latency | 12 ms |
| Errors | 0 |

A closing paragraph.";

/// The words of every block of `SAMPLE_DOC`, in order.
const SAMPLE_BLOCK_WORDS: &[(Role, &str)] = &[
    (Role::Heading, "Level One"),
    (Role::Heading, "Level Two"),
    (
        Role::Paragraph,
        "Read the Example Guide carefully, then the second link.",
    ),
    (Role::Paragraph, "First item"),
    (Role::Paragraph, "Second item"),
    (Role::Paragraph, "Finished task"),
    (Role::Paragraph, "Pending task"),
    (Role::Paragraph, "A quoted sentence."),
    (Role::Code, "let answer = 42;"),
    (Role::ColumnHeader, "Metric"),
    (Role::ColumnHeader, "Value"),
    (Role::Cell, "Latency"),
    (Role::Cell, "12 ms"),
    (Role::Cell, "Errors"),
    (Role::Cell, "0"),
    (Role::Paragraph, "A closing paragraph."),
];

fn assert_sample_reaches_the_adapter(view: &LinuxView, context: &str) {
    assert_eq!(view.name, "Markdown document", "{context}");
    let blocks: Vec<(Role, &str)> = view
        .blocks
        .iter()
        .map(|block| (block.role, block.words.as_str()))
        .collect();
    assert_eq!(
        blocks, SAMPLE_BLOCK_WORDS,
        "{context}: the adapter exposes every block with its role"
    );
    let text = view
        .text
        .as_deref()
        .unwrap_or_else(|| panic!("{context}: the Document must have the AT-SPI Text interface"));
    for (role, words) in SAMPLE_BLOCK_WORDS {
        assert!(
            text.contains(words),
            "{context}: the document's AT-SPI text must hold the {role:?} {words:?}: {text:?}"
        );
    }
    let unreadable = unreadable_blocks(view);
    assert!(
        unreadable.is_empty(),
        "{context}: blocks whose words do not reach AT-SPI:\n{}",
        unreadable.join("\n")
    );
    assert_eq!(
        view.links,
        vec![
            (
                "Example Guide".to_owned(),
                Some("https://example.com/a11y".to_owned())
            ),
            (
                "second link".to_owned(),
                Some("https://example.com/two".to_owned())
            ),
        ],
        "{context}: links keep their Link nodes, names and URLs"
    );
}

#[gpui::test]
fn sample_document_shown_from_the_start_exposes_every_block_to_the_linux_adapter(
    cx: &mut TestAppContext,
) {
    // Markdown::new parses in the background, so a tree drawn before the first
    // parse ends holds an empty document with the Text interface.
    let mut fixture = LinuxFixture::open(cx, SAMPLE_DOC);
    let updates = fixture.take_updates();
    assert!(!updates.is_empty());
    let mut without_text = Vec::new();
    let mut saw_whole = false;
    for (index, update) in updates.iter().enumerate() {
        let context = format!("sample, tree {index}");
        let view = linux_view(update, &context);
        if view.text.is_none() {
            without_text.push(index);
            continue;
        }
        if view.text.as_deref() == Some("") && view.blocks.is_empty() && view.links.is_empty() {
            assert_eq!(view.name, "Markdown document", "{context}");
            assert!(
                !saw_whole,
                "{context}: empty document must not appear after the whole document was published"
            );
        } else {
            assert_sample_reaches_the_adapter(&view, &context);
            saw_whole = true;
        }
    }
    assert!(
        without_text.is_empty(),
        "the Document must have the AT-SPI Text interface in every tree it is published in \
         (a client keeps the interfaces of the first one): {} trees, without it: {without_text:?}",
        updates.len()
    );
    assert!(
        saw_whole,
        "the change from the empty document to the whole document must reach the adapter in updates"
    );
    let last_update = linux_view(updates.last().unwrap(), "sample, last update");
    assert_sample_reaches_the_adapter(&last_update, "sample, last update");
    let last = linux_view(&fixture.snapshot(), "sample, last tree");
    assert_sample_reaches_the_adapter(&last, "sample, last tree");
}

#[gpui::test]
fn empty_document_has_the_text_interface_in_its_first_tree(cx: &mut TestAppContext) {
    // The runner's failing cases (`stream`, `large`): the view is created
    // empty, so the client first sees a Document with no text run below it,
    // and so without the Text interface. It never learns of one added later.
    let mut fixture = LinuxFixture::open(cx, "");
    let updates = fixture.take_updates();
    assert!(!updates.is_empty());
    for (index, update) in updates.iter().enumerate() {
        let view = linux_view(update, &format!("empty, tree {index}"));
        assert_eq!(
            view.text.as_deref(),
            Some(""),
            "an empty document must already have the AT-SPI Text interface, with no text (tree {index})"
        );
        assert!(view.blocks.is_empty());
    }
}

#[gpui::test]
fn document_set_after_an_empty_start_exposes_every_block_in_every_tree(cx: &mut TestAppContext) {
    // As the tour's `large` case: created empty, then `set_text`.
    let mut fixture = LinuxFixture::open(cx, "");
    fixture.set_text(SAMPLE_DOC);
    let updates = fixture.take_updates();
    let mut without_text = Vec::new();
    for (index, update) in updates.iter().enumerate() {
        if linux_view(update, &format!("set later, tree {index}"))
            .text
            .is_none()
        {
            without_text.push(index);
        }
    }
    assert!(
        without_text.is_empty(),
        "the Document must have the AT-SPI Text interface in every tree it is published in \
         (a client keeps the interfaces of the first one): {} trees, without it: {without_text:?}",
        updates.len()
    );
    let last = linux_view(&fixture.snapshot(), "set later, last tree");
    assert_sample_reaches_the_adapter(&last, "set later, last tree");
}

/// The sample document in the chunks of a streamed reply: an open code fence
/// and a table arrive in pieces.
const STREAM_CHUNKS: &[&str] = &[
    "# Level One\n\n## Level",
    " Two\n\nRead the [Example Guide](https://example.com/a11y) carefully, ",
    "then the [second link](https://example.com/two).\n\n- First item\n",
    "- Second item\n\n+ [x] Finished task\n+ [ ] Pending task\n\n> A quoted",
    " sentence.\n\n```rust\nlet answer",
    " = 42;\n```\n\n| Metric | Value |\n",
    "| --- | --- |\n| Latency | 12 ms |\n",
    "| Errors | 0 |\n\nA closing",
    " paragraph.",
];

#[gpui::test]
fn streamed_document_exposes_every_block_to_the_linux_adapter_in_every_tree(
    cx: &mut TestAppContext,
) {
    assert_eq!(STREAM_CHUNKS.concat(), SAMPLE_DOC);
    // As the tour's `stream` case: created empty, `set_text("")`, then appends.
    let mut fixture = LinuxFixture::open(cx, "");
    fixture.set_text("");
    let mut trees = 0;
    let mut without_text = Vec::new();
    let mut unreadable = Vec::new();
    for (chunk, text) in STREAM_CHUNKS.iter().enumerate() {
        fixture.append(text);
        for update in fixture.take_updates() {
            let context = format!("stream, chunk {chunk}, tree {trees}");
            let view = linux_view(&update, &context);
            if view.text.is_none() {
                without_text.push(trees);
            }
            for block in unreadable_blocks(&view) {
                unreadable.push(format!("{context}: {block}"));
            }
            trees += 1;
        }
    }
    assert!(trees >= STREAM_CHUNKS.len(), "every chunk publishes a tree");
    assert!(
        without_text.is_empty() && unreadable.is_empty(),
        "a streamed document must expose its text over AT-SPI in every tree \
         (a client keeps the interfaces of the first one). \
         Trees without the Text interface on the Document: {without_text:?} of {trees}. \
         Blocks whose words do not reach AT-SPI:\n{}",
        unreadable.join("\n")
    );
    assert_eq!(fixture.plain_text().lines().next(), Some("Level One"));
    let last = linux_view(&fixture.snapshot(), "stream, last tree");
    assert_sample_reaches_the_adapter(&last, "stream, last tree");
}

#[gpui::test]
fn no_block_text_is_read_twice_on_macos_or_windows(cx: &mut TestAppContext) {
    let mut fixture = LinuxFixture::open(cx, SAMPLE_DOC);
    let shown_from_start = nodes_repeating_block_text(&fixture.snapshot());
    assert!(
        shown_from_start.is_empty(),
        "sample document: a block's words are in its text runs, so no other node may carry them too:\n{}",
        shown_from_start.join("\n")
    );

    let mut streamed = LinuxFixture::open(&mut cx.new_app(), "");
    streamed.set_text("");
    for chunk in STREAM_CHUNKS {
        streamed.append(chunk);
        let repeated = nodes_repeating_block_text(&streamed.snapshot());
        assert!(
            repeated.is_empty(),
            "streamed document after {chunk:?}: a block's words are in its text runs, so no other node may carry them too:\n{}",
            repeated.join("\n")
        );
    }
}

/// Which run owns a byte that lies between two runs.
#[derive(Clone, Copy, PartialEq)]
enum Edge {
    /// The start of a selection: the first character of the run that follows.
    Start,
    /// The end of a selection: after the last character of the run before.
    End,
}

/// The position of byte `byte` of the whole document's text, in its text runs.
fn document_position(update: &TreeUpdate, byte: usize, edge: Edge) -> TextPosition {
    let map: NodeMap<'_> = update.nodes.iter().map(|(id, node)| (*id, node)).collect();
    let document = update
        .nodes
        .iter()
        .find_map(|(id, node)| (node.role() == Role::Document).then_some(*id))
        .expect("a Document node");
    let mut runs = Vec::new();
    let mut stack = vec![document];
    while let Some(id) = stack.pop() {
        let node = map[&id];
        if node.role() == Role::TextRun {
            runs.push((id, node.character_lengths().to_vec()));
        }
        stack.extend(node.children().iter().rev().copied());
    }
    let mut at = 0;
    for (index, (id, lengths)) in runs.iter().enumerate() {
        for (slot, len) in lengths.iter().enumerate() {
            if at == byte && (slot > 0 || edge == Edge::Start || index == 0) {
                return TextPosition {
                    node: *id,
                    character_index: slot,
                };
            }
            at += usize::from(*len);
        }
        if at == byte && (edge == Edge::End || index + 1 == runs.len()) {
            return TextPosition {
                node: *id,
                character_index: lengths.len(),
            };
        }
    }
    panic!("byte {byte} is not a character boundary of the document's text runs");
}

#[gpui::test]
fn text_selection_goes_both_ways_through_the_linux_text_interface_after_a_stream(
    cx: &mut TestAppContext,
) {
    let mut fixture = LinuxFixture::open(cx, "");
    fixture.set_text("");
    for chunk in STREAM_CHUNKS {
        fixture.append(chunk);
    }
    let snapshot = fixture.snapshot();
    let view = linux_view(&snapshot, "after the stream");
    let text = view
        .text
        .expect("the streamed Document must have the AT-SPI Text interface");

    // From the adapter to the view: a selection set over the document's text.
    for word in ["Level Two", "answer", "closing paragraph"] {
        let start = text.find(word).expect("the word is in the document text");
        let forward = TextSelection {
            anchor: document_position(&snapshot, start, Edge::Start),
            focus: document_position(&snapshot, start + word.len(), Edge::End),
        };
        assert!(fixture.set_a11y_selection(forward));
        assert_eq!(fixture.copy_selected().as_deref(), Some(word));
        // From the view to the adapter: the document's text selection.
        assert_eq!(
            linux_view(&fixture.snapshot(), "forward selection")
                .selection
                .as_deref(),
            Some(word)
        );
        let backward = TextSelection {
            anchor: forward.focus,
            focus: forward.anchor,
        };
        assert!(fixture.set_a11y_selection(backward));
        assert_eq!(fixture.copy_selected().as_deref(), Some(word));
        assert_eq!(
            linux_view(&fixture.snapshot(), "backward selection")
                .selection
                .as_deref(),
            Some(word)
        );
    }

    // A selection made in the view (select all) is the whole AT-SPI text.
    fixture.key(&format!("{PRIMARY}-a"));
    assert_eq!(
        linux_view(&fixture.snapshot(), "select all")
            .selection
            .as_deref(),
        Some(text.as_str())
    );
}
