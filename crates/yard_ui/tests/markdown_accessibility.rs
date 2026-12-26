//! Acceptance tests for `#86 markdown` accessibility (`yard_ui::Markdown`),
//! covering contract section 6: document tree roles and properties, TextRuns,
//! bidirectional TextSelection (`SetTextSelection`), stable NodeIds on append,
//! referential integrity of every recorded TreeUpdate, and localized Copy code
//! button labeling.

use accesskit_consumer::{Tree, common_filter};
// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
use gpui::{
    AppContext, ClipboardItem, Context, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, KeyBinding, KeyUpEvent, Keystroke, Modifiers, MouseButton, ParentElement, Pixels,
    Point, Render, Styled, TestAppContext, VisualTestContext, Window,
    accesskit::{
        Action, Node, NodeId, Role, TextPosition, TextSelection, Toggled, Tree as AccessKitTree,
        TreeId, TreeUpdate,
    },
    div, point, px, size,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use yard_ui::{Markdown, bind_rich_text_keys, v_flex};

#[cfg(target_os = "macos")]
const PRIMARY: &str = "cmd";
#[cfg(not(target_os = "macos"))]
const PRIMARY: &str = "ctrl";

type NodeMap<'a> = HashMap<NodeId, &'a Node>;

gpui::actions!(markdown_a11y_tests, [NextStop, PreviousStop]);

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
                KeyBinding::new("tab", NextStop, Some("MarkdownA11yHost")),
                KeyBinding::new("shift-tab", PreviousStop, Some("MarkdownA11yHost")),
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

struct A11yHost {
    root: FocusHandle,
    markdown: Entity<Markdown>,
    width: Pixels,
}

impl Render for A11yHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .p_4()
            .key_context("MarkdownA11yHost")
            .track_focus(&self.root)
            .on_action(|_: &NextStop, window, cx| window.focus_next(cx))
            .on_action(|_: &PreviousStop, window, cx| window.focus_prev(cx))
            .child(div().w(self.width).child(self.markdown.clone()))
    }
}

struct A11yFixture {
    visual: VisualTestContext,
    markdown: Entity<Markdown>,
}

impl A11yFixture {
    fn open(cx: &mut TestAppContext, width: f32, label: &str, text: &str) -> Self {
        init_app(cx);
        let label_owned = label.to_owned();
        let text_owned = text.to_owned();
        let window = cx.open_window(size(px(width.max(700.)), px(1200.)), move |window, cx| {
            let markdown = cx.new(|cx| {
                Markdown::new(text_owned.as_str(), window, cx).label(label_owned.as_str())
            });
            A11yHost {
                root: cx.focus_handle(),
                markdown,
                width: px(width),
            }
        });
        let markdown = window
            .read_with(cx, |host, _| host.markdown.clone())
            .unwrap();
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        visual.update(|window, cx| {
            window.activate_window();
            markdown.focus_handle(cx).focus(window, cx);
            yard_ui::debug_enable_production_a11y(window, cx);
        });
        settle_scheduled(&mut visual);
        Self { visual, markdown }
    }

    fn settle(&mut self) {
        settle_scheduled(&mut self.visual);
    }

    fn take_updates(&mut self) -> Vec<TreeUpdate> {
        self.visual
            .update(yard_ui::debug_take_production_a11y_updates)
    }

    fn snapshot(&mut self) -> TreeUpdate {
        self.visual
            .update(|window, cx| yard_ui::debug_production_a11y_snapshot(window, cx))
    }

    fn append(&mut self, chunk: &str) {
        self.visual
            .update(|_, cx| self.markdown.update(cx, |md, cx| md.append(chunk, cx)));
        self.settle();
    }

    fn set_text(&mut self, text: &str) {
        self.visual
            .update(|_, cx| self.markdown.update(cx, |md, cx| md.set_text(text, cx)));
        self.settle();
    }

    fn set_a11y_selection(&mut self, selection: TextSelection) -> bool {
        let ok = self.visual.update(|window, cx| {
            self.markdown.update(cx, |md, cx| {
                md.set_a11y_selection_by_id(selection, window, cx)
            })
        });
        self.settle();
        ok
    }

    fn bounds(&mut self, selector: &str) -> gpui::Bounds<Pixels> {
        let key: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.visual
            .debug_bounds(key)
            .unwrap_or_else(|| panic!("expected debug selector `{selector}` to be drawn"))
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

    fn shortcut(&mut self, key: &str) {
        self.key(&format!("{PRIMARY}-{key}"));
    }

    fn drag(&mut self, from: Point<Pixels>, to: Point<Pixels>) {
        self.visual
            .simulate_mouse_move(from, None, Modifiers::default());
        self.visual
            .simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
        self.visual
            .simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::default());
        self.visual
            .simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
        self.settle();
    }

    fn copy_selected(&mut self) -> Option<String> {
        self.visual
            .write_to_clipboard(ClipboardItem::new_string("__A11Y_EMPTY__".into()));
        self.shortcut("c");
        self.visual
            .read_from_clipboard()
            .and_then(|item| item.text())
            .filter(|text| text != "__A11Y_EMPTY__")
    }
}

fn node_map(update: &TreeUpdate) -> NodeMap<'_> {
    let mut map = HashMap::with_capacity(update.nodes.len());
    for (id, node) in &update.nodes {
        let prev = map.insert(*id, node);
        assert!(
            prev.is_none(),
            "duplicate NodeId {id:?} in recorded TreeUpdate (role={:?})",
            node.role()
        );
    }
    map
}

// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
/// Validates that every child, text selection endpoint, line link, and active
/// descendant in `update` points to an existing node in `update`, and extracts
/// the Document subtree as a standalone `TreeUpdate` for `accesskit_consumer`.
fn validate_and_extract_document(update: &TreeUpdate, context: &str) -> (NodeId, TreeUpdate) {
    assert!(
        !update.nodes.is_empty(),
        "{context}: recorded TreeUpdate must not be empty"
    );
    let map = node_map(update);

    for (id, node) in &update.nodes {
        for &child in node.children() {
            assert!(
                map.contains_key(&child),
                "{context}: node {id:?} ({:?}) references missing child {child:?}",
                node.role()
            );
        }
        if let Some(prev) = node.previous_on_line() {
            assert!(
                map.contains_key(&prev),
                "{context}: node {id:?} references missing previous_on_line {prev:?}"
            );
        }
        if let Some(next) = node.next_on_line() {
            assert!(
                map.contains_key(&next),
                "{context}: node {id:?} references missing next_on_line {next:?}"
            );
        }
        if let Some(active) = node.active_descendant() {
            assert!(
                map.contains_key(&active),
                "{context}: node {id:?} references missing active_descendant {active:?}"
            );
        }
        if let Some(selection) = node.text_selection() {
            for (end_name, pos) in [("anchor", selection.anchor), ("focus", selection.focus)] {
                let target = map.get(&pos.node).unwrap_or_else(|| {
                    panic!(
                        "{context}: text_selection.{end_name} references missing node {:?}",
                        pos.node
                    )
                });
                assert_eq!(
                    target.role(),
                    Role::TextRun,
                    "{context}: text_selection.{end_name} must point to a TextRun, got {:?}",
                    target.role()
                );
                let max_index = target.character_lengths().len();
                assert!(
                    pos.character_index <= max_index,
                    "{context}: text_selection.{end_name} index {} exceeds TextRun length {max_index}",
                    pos.character_index
                );
            }
        }
    }

    let docs: Vec<NodeId> = update
        .nodes
        .iter()
        .filter_map(|(id, node)| (node.role() == Role::Document).then_some(*id))
        .collect();
    assert_eq!(
        docs.len(),
        1,
        "{context}: expected exactly one Role::Document node, got {docs:?}"
    );
    let doc_id = docs[0];

    let mut reachable = Vec::new();
    let mut visited = HashSet::new();
    let mut stack = vec![doc_id];
    while let Some(id) = stack.pop() {
        assert!(
            visited.insert(id),
            "{context}: cycle or shared parent detected at node {id:?}"
        );
        let node = *map
            .get(&id)
            .unwrap_or_else(|| panic!("{context}: missing node {id:?}"));
        reachable.push((id, node.clone()));
        for &child in node.children().iter().rev() {
            stack.push(child);
        }
    }

    let doc_update = TreeUpdate {
        nodes: reachable,
        tree: Some(AccessKitTree::new(doc_id)),
        tree_id: TreeId::ROOT,
        focus: doc_id,
    };
    (doc_id, doc_update)
}

fn collect_descendant_runs(map: &NodeMap<'_>, root: NodeId) -> Vec<(NodeId, String)> {
    let mut runs = Vec::new();
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        let node = map[&id];
        if node.role() == Role::TextRun {
            let value = node.value().unwrap_or_default().to_owned();
            let sum: usize = node
                .character_lengths()
                .iter()
                .map(|len| usize::from(*len))
                .sum();
            assert_eq!(
                sum,
                value.len(),
                "TextRun {id:?} character_lengths ({:?}) must sum to byte len of {value:?}",
                node.character_lengths()
            );
            runs.push((id, value));
        } else {
            for &child in node.children().iter().rev() {
                stack.push(child);
            }
        }
    }
    runs
}

fn text_under(map: &NodeMap<'_>, root: NodeId) -> String {
    collect_descendant_runs(map, root)
        .into_iter()
        .map(|(_, text)| text)
        .collect()
}

fn nodes_with_role(update: &TreeUpdate, role: Role) -> Vec<(NodeId, &Node)> {
    update
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == role)
        .map(|(id, node)| (*id, node))
        .collect()
}

const SAMPLE_DOC: &str = "\
# Level One

## Level Two

### Level Three

#### Level Four

##### Level Five

###### Level Six

Read the [Example Guide](https://example.com/a11y) carefully.

- First item
- Second item
- Third item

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

---";

#[gpui::test]
fn sample_document_publishes_full_semantic_tree_and_text_runs(cx: &mut TestAppContext) {
    let mut fixture = A11yFixture::open(cx, 560., "Sample report", SAMPLE_DOC);
    let updates = fixture.take_updates();
    let latest = updates.last().expect("recorded production a11y update");
    let (doc_id, doc_update) = validate_and_extract_document(latest, "sample document");
    let map = node_map(&doc_update);

    // 1. Root Document: read-only, named by label, SetTextSelection, no SetValue.
    let doc = map[&doc_id];
    assert_eq!(doc.role(), Role::Document);
    assert!(doc.is_read_only(), "Document must be read-only");
    assert_eq!(doc.label(), Some("Sample report"));
    assert!(
        doc.supports_action(Action::SetTextSelection),
        "Document must support Action::SetTextSelection"
    );
    assert!(
        !doc.supports_action(Action::SetValue),
        "read-only Markdown Document must not advertise Action::SetValue"
    );

    // 2. Headings 1..=6 with levels and child TextRuns.
    let headings = nodes_with_role(&doc_update, Role::Heading);
    assert_eq!(headings.len(), 6, "expected 6 headings: {headings:#?}");
    for (index, ((id, node), expected_text)) in headings
        .iter()
        .zip([
            "Level One",
            "Level Two",
            "Level Three",
            "Level Four",
            "Level Five",
            "Level Six",
        ])
        .enumerate()
    {
        let expected_level = index + 1;
        assert_eq!(
            node.level(),
            Some(expected_level),
            "heading {expected_text:?} must expose level {expected_level}"
        );
        let run_text = text_under(&map, *id);
        assert!(
            run_text.contains(expected_text),
            "heading {expected_level} must publish TextRun(s) containing {expected_text:?}, got {run_text:?}"
        );
    }

    // 3. Paragraph and Link with URL + Click/Focus actions + TextRuns.
    let paragraphs = nodes_with_role(&doc_update, Role::Paragraph);
    assert!(
        paragraphs
            .iter()
            .any(|(id, _)| text_under(&map, *id).contains("Example Guide")),
        "expected a Paragraph with TextRuns for the guide sentence"
    );
    let links = nodes_with_role(&doc_update, Role::Link);
    assert_eq!(links.len(), 1, "expected 1 Link node: {links:#?}");
    let (_, link) = links[0];
    assert_eq!(link.label(), Some("Example Guide"));
    assert_eq!(link.url(), Some("https://example.com/a11y"));
    assert!(link.supports_action(Action::Click));
    assert!(link.supports_action(Action::Focus));

    // 4. List and ListItems with position_in_set and size_of_set.
    let lists = nodes_with_role(&doc_update, Role::List);
    assert!(
        lists.len() >= 2,
        "expected unordered list and task list (at least 2 Role::List nodes): {lists:#?}"
    );
    let plain_list = lists
        .iter()
        .find(|(_, node)| node.size_of_set() == Some(3))
        .expect("expected Role::List with size_of_set == 3");
    let plain_items: Vec<(NodeId, &Node)> = plain_list
        .1
        .children()
        .iter()
        .map(|id| (*id, map[id]))
        .filter(|(_, node)| node.role() == Role::ListItem)
        .collect();
    assert_eq!(plain_items.len(), 3);
    for (idx, ((id, item), expected_text)) in plain_items
        .iter()
        .zip(["First item", "Second item", "Third item"])
        .enumerate()
    {
        assert_eq!(item.position_in_set(), Some(idx));
        assert_eq!(item.size_of_set(), Some(3));
        assert!(
            text_under(&map, *id).contains(expected_text),
            "ListItem {idx} must have TextRun(s) containing {expected_text:?}"
        );
    }

    // 5. Task checkboxes: checked and unchecked, read-only.
    let checkboxes = nodes_with_role(&doc_update, Role::CheckBox);
    assert_eq!(
        checkboxes.len(),
        2,
        "expected 2 CheckBox nodes: {checkboxes:#?}"
    );
    assert_eq!(checkboxes[0].1.toggled(), Some(Toggled::True));
    assert_eq!(checkboxes[1].1.toggled(), Some(Toggled::False));
    for (_, checkbox) in &checkboxes {
        assert!(
            checkbox.is_read_only(),
            "task CheckBox must be read-only: {checkbox:?}"
        );
        assert!(
            !checkbox.supports_action(Action::Click),
            "read-only task CheckBox must not advertise Action::Click"
        );
    }

    // 6. Blockquote with TextRuns.
    let quotes = nodes_with_role(&doc_update, Role::Blockquote);
    assert_eq!(quotes.len(), 1);
    assert!(
        text_under(&map, quotes[0].0).contains("A quoted sentence."),
        "Blockquote must contain TextRun(s) for its quoted text"
    );

    // 7. Code block with TextRuns and "Copy code" Button.
    let codes = nodes_with_role(&doc_update, Role::Code);
    assert_eq!(codes.len(), 1);
    assert!(
        text_under(&map, codes[0].0).contains("let answer = 42;"),
        "Code block must contain TextRun(s) for its code"
    );
    let buttons = nodes_with_role(&doc_update, Role::Button);
    assert!(
        buttons
            .iter()
            .any(|(_, btn)| btn.label() == Some("Copy code")),
        "code block copy button must be a Role::Button named \"Copy code\": {buttons:#?}"
    );

    // 8. Table with Row, ColumnHeader, Cell, counts and indices, and TextRuns.
    let tables = nodes_with_role(&doc_update, Role::Table);
    assert_eq!(tables.len(), 1);
    let (_, table) = tables[0];
    assert_eq!(table.row_count(), Some(3));
    assert_eq!(table.column_count(), Some(2));
    let rows: Vec<(NodeId, &Node)> = table
        .children()
        .iter()
        .map(|id| (*id, map[id]))
        .filter(|(_, node)| node.role() == Role::Row)
        .collect();
    assert_eq!(rows.len(), 3);

    // Header row (row_index 0) -> ColumnHeader cells.
    assert_eq!(rows[0].1.row_index(), Some(0));
    let headers: Vec<(NodeId, &Node)> = rows[0]
        .1
        .children()
        .iter()
        .map(|id| (*id, map[id]))
        .filter(|(_, node)| node.role() == Role::ColumnHeader)
        .collect();
    assert_eq!(headers.len(), 2);
    for (col, ((id, hdr), expected)) in headers.iter().zip(["Metric", "Value"]).enumerate() {
        assert_eq!(hdr.column_index(), Some(col));
        assert!(text_under(&map, *id).contains(expected));
    }

    // Body rows (row_index 1, 2) -> Cell nodes.
    let expected_body = [["Latency", "12 ms"], ["Errors", "0"]];
    for (body_idx, ((_, row), expected_cells)) in rows[1..].iter().zip(expected_body).enumerate() {
        let expected_row = body_idx + 1;
        assert_eq!(row.row_index(), Some(expected_row));
        let cells: Vec<(NodeId, &Node)> = row
            .children()
            .iter()
            .map(|id| (*id, map[id]))
            .filter(|(_, node)| node.role() == Role::Cell)
            .collect();
        assert_eq!(cells.len(), 2);
        for (col, ((id, cell), expected_text)) in cells.iter().zip(expected_cells).enumerate() {
            assert_eq!(cell.column_index(), Some(col));
            assert!(text_under(&map, *id).contains(expected_text));
        }
    }

    // 9. Thematic break is a Splitter.
    let splitters = nodes_with_role(&doc_update, Role::Splitter);
    assert_eq!(splitters.len(), 1);

    // 10. AccessKit consumer sees full document text AND semantic roles via common_filter.
    let consumer = Tree::new(doc_update, true);
    let root = consumer.state().root();
    assert_eq!(root.role(), Role::Document);
    let full_text = root.document_range().text();
    for snippet in [
        "Level One",
        "Level Six",
        "Example Guide",
        "First item",
        "Finished task",
        "A quoted sentence.",
        "let answer = 42;",
        "Metric",
        "Latency",
        "12 ms",
    ] {
        assert!(
            full_text.contains(snippet),
            "consumer document_range().text() missing {snippet:?}: {full_text:?}"
        );
    }
    let visible_children: Vec<Role> = root
        .filtered_children(&common_filter)
        .map(|child| child.role())
        .collect();
    assert!(
        visible_children.contains(&Role::Heading)
            && visible_children.contains(&Role::List)
            && visible_children.contains(&Role::Table)
            && visible_children.contains(&Role::Splitter),
        "common_filter children must expose semantic blocks: {visible_children:?}"
    );
}

#[gpui::test]
fn document_text_selection_round_trips_between_view_and_set_text_selection(
    cx: &mut TestAppContext,
) {
    let source = "# Alpha Heading\n\nSecond paragraph body.\n\n```rust\nlet z = 9;\n```";
    let mut fixture = A11yFixture::open(cx, 520., "Selection doc", source);
    let _ = fixture.take_updates();

    // 1. Select All in view -> Document text_selection covers the entire document.
    fixture.shortcut("a");
    let snap_all = fixture.snapshot();
    let (_, doc_all) = validate_and_extract_document(&snap_all, "after select-all");
    let consumer_all = Tree::new(doc_all, true);
    let all_text = consumer_all
        .state()
        .root()
        .text_selection()
        .expect("Document exposes text_selection after Select All")
        .text();
    assert!(
        all_text.contains("Alpha Heading")
            && all_text.contains("Second paragraph body.")
            && all_text.contains("let z = 9;"),
        "Select All text_selection must cover all blocks: {all_text:?}"
    );

    // 2. Reversed drag from block 2 up to block 0 -> anchor > focus in consumer UTF-16 coordinates.
    let b0 = fixture.bounds("markdown-block-0");
    let b2 = fixture.bounds("markdown-block-2");
    fixture.drag(
        point(b2.right() - px(4.), b2.center().y),
        point(b0.left() + px(4.), b0.center().y),
    );
    let snap_rev = fixture.snapshot();
    let (_, doc_rev) = validate_and_extract_document(&snap_rev, "after reversed drag");
    let consumer_rev = Tree::new(doc_rev, true);
    let root_rev = consumer_rev.state().root();
    assert!(
        root_rev
            .text_selection_anchor()
            .unwrap()
            .to_global_utf16_index()
            > root_rev
                .text_selection_focus()
                .unwrap()
                .to_global_utf16_index(),
        "reversed drag must publish anchor after focus in Document text_selection"
    );

    // 3. SetTextSelection from assistive technology across two different blocks selects in the view.
    let snap = fixture.snapshot();
    let (_, doc_update) = validate_and_extract_document(&snap, "before SetTextSelection");
    let map = node_map(&doc_update);
    let heading_id = nodes_with_role(&doc_update, Role::Heading)[0].0;
    let para_id = nodes_with_role(&doc_update, Role::Paragraph)[0].0;
    let heading_runs = collect_descendant_runs(&map, heading_id);
    let para_runs = collect_descendant_runs(&map, para_id);
    let (first_run_id, _) = heading_runs[0];
    let (para_run_id, _) = para_runs[0];

    // Select from char 0 of "Alpha Heading" to char 6 ("Second") of "Second paragraph body.".
    let request = TextSelection {
        anchor: TextPosition {
            node: first_run_id,
            character_index: 0,
        },
        focus: TextPosition {
            node: para_run_id,
            character_index: 6,
        },
    };
    assert!(
        fixture.set_a11y_selection(request),
        "SetTextSelection across Heading and Paragraph must succeed"
    );
    let copied = fixture
        .copy_selected()
        .expect("SetTextSelection must update the view's selection for Copy");
    assert_eq!(copied, "Alpha Heading\n\nSecond");

    // Next recorded TreeUpdate reflects the AT-applied selection.
    let after_snap = fixture.snapshot();
    let (_, after_doc) = validate_and_extract_document(&after_snap, "after SetTextSelection");
    let after_consumer = Tree::new(after_doc, true);
    let reported = after_consumer
        .state()
        .root()
        .text_selection()
        .expect("Document reports selection after SetTextSelection")
        .text();
    assert!(
        reported.contains("Alpha Heading") && reported.contains("Second"),
        "Document text_selection must match SetTextSelection: {reported:?}"
    );

    // 4. Invalid NodeId, out-of-range index, and stale NodeIds after set_text are refused cleanly.
    assert!(!fixture.set_a11y_selection(TextSelection {
        anchor: TextPosition {
            node: NodeId(999_999_999),
            character_index: 0,
        },
        focus: request.focus,
    }));
    assert!(!fixture.set_a11y_selection(TextSelection {
        anchor: request.anchor,
        focus: TextPosition {
            node: para_run_id,
            character_index: 9999,
        },
    }));
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some("Alpha Heading\n\nSecond"),
        "refused SetTextSelection must keep existing selection intact"
    );

    fixture.set_text("# Alpha Heading\n\nReplaced body.");
    assert!(
        !fixture.set_a11y_selection(request),
        "stale NodeIds from before set_text must be refused"
    );
    assert_eq!(fixture.copy_selected(), None);
}

#[gpui::test]
fn earlier_block_node_ids_stay_unchanged_and_every_append_update_has_no_missing_nodes(
    cx: &mut TestAppContext,
) {
    let initial = "\
# Frozen Heading

Frozen paragraph with [ref][target].

- Frozen one
- Frozen two

```rust
let frozen = 1;
```

Tail start";

    let mut fixture = A11yFixture::open(cx, 520., "Streaming doc", initial);
    let initial_updates = fixture.take_updates();
    for (idx, update) in initial_updates.iter().enumerate() {
        let (_, doc) = validate_and_extract_document(update, &format!("initial[{idx}]"));
        let _ = Tree::new(doc, true);
    }

    let before_snap = fixture.snapshot();
    let (doc_id_before, before_doc) = validate_and_extract_document(&before_snap, "before appends");
    let before_map = node_map(&before_doc);

    // Record NodeIds for Document and all earlier frozen blocks (Heading, Paragraph, List, ListItems, Code) + their TextRuns.
    let heading_before = nodes_with_role(&before_doc, Role::Heading)[0].0;
    let frozen_para_before = nodes_with_role(&before_doc, Role::Paragraph)
        .into_iter()
        .find(|(id, _)| text_under(&before_map, *id).contains("Frozen paragraph"))
        .expect("frozen paragraph")
        .0;
    let list_before = nodes_with_role(&before_doc, Role::List)[0].0;
    let list_items_before: Vec<NodeId> = nodes_with_role(&before_doc, Role::ListItem)
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    let code_before = nodes_with_role(&before_doc, Role::Code)[0].0;
    let frozen_runs_before: BTreeMap<NodeId, Vec<NodeId>> =
        [heading_before, frozen_para_before, list_before, code_before]
            .into_iter()
            .map(|id| {
                let run_ids = collect_descendant_runs(&before_map, id)
                    .into_iter()
                    .map(|(run_id, _)| run_id)
                    .collect();
                (id, run_ids)
            })
            .collect();

    // Stream incremental chunks that do not invalidate earlier blocks:
    // tail text, new paragraph, open code fence growing, half table -> full table, unclosed `**` closing.
    let incremental_chunks = [
        " growing tail.",
        "\n\nNew **open",
        " bold** paragraph.",
        "\n\n```text\nstream line 1",
        "\nstream line 2\n```",
        "\n\n| ColA | ColB |\n",
        "| ---",
        " | --- |\n",
        "| r1a | r1b |\n",
        "| r2a | r2b |\n",
    ];

    for (step, chunk) in incremental_chunks.iter().enumerate() {
        fixture.append(chunk);
        let updates = fixture.take_updates();
        assert!(
            !updates.is_empty(),
            "append step {step} ({chunk:?}) must record at least one TreeUpdate"
        );
        for (u_idx, update) in updates.iter().enumerate() {
            let (doc_id, doc) = validate_and_extract_document(
                update,
                &format!("append step {step} update {u_idx}"),
            );
            assert_eq!(
                doc_id, doc_id_before,
                "Document root NodeId must stay stable across appends"
            );
            let _ = Tree::new(doc, true);
        }

        // Verify earlier frozen blocks keep identical NodeIds and TextRun NodeIds.
        let snap = fixture.snapshot();
        let (_, doc) = validate_and_extract_document(&snap, &format!("after step {step}"));
        let map = node_map(&doc);
        assert!(
            map.contains_key(&heading_before)
                && map[&heading_before].role() == Role::Heading
                && map.contains_key(&frozen_para_before)
                && map[&frozen_para_before].role() == Role::Paragraph
                && map.contains_key(&list_before)
                && map[&list_before].role() == Role::List
                && map.contains_key(&code_before)
                && map[&code_before].role() == Role::Code,
            "step {step} ({chunk:?}): earlier block NodeIds must remain unchanged after append"
        );
        for &item_id in &list_items_before {
            assert!(
                map.contains_key(&item_id) && map[&item_id].role() == Role::ListItem,
                "step {step}: earlier ListItem NodeId {item_id:?} changed after append"
            );
        }
        for (block_id, expected_runs) in &frozen_runs_before {
            let actual_runs: Vec<NodeId> = collect_descendant_runs(&map, *block_id)
                .into_iter()
                .map(|(id, _)| id)
                .collect();
            assert_eq!(
                &actual_runs, expected_runs,
                "step {step}: TextRun NodeIds under earlier block {block_id:?} changed after append"
            );
        }
    }

    // Appending a reference definition triggers a full re-parse; every update must still have no missing nodes.
    fixture.append("\n\n[target]: https://example.com/resolved");
    let ref_updates = fixture.take_updates();
    assert!(!ref_updates.is_empty());
    for (u_idx, update) in ref_updates.iter().enumerate() {
        let (_, doc) = validate_and_extract_document(update, &format!("ref-def update {u_idx}"));
        let _ = Tree::new(doc, true);
    }
    let final_snap = fixture.snapshot();
    let (_, final_doc) = validate_and_extract_document(&final_snap, "after ref-def");
    let final_links = nodes_with_role(&final_doc, Role::Link);
    assert!(
        final_links
            .iter()
            .any(|(_, link)| link.url() == Some("https://example.com/resolved")),
        "resolved reference link must appear as a Link node after appending reference definition"
    );
}

#[gpui::test]
fn copy_code_button_is_named_and_localized(cx: &mut TestAppContext) {
    let source = "```rust\nlet x = 1;\n```";
    let mut fixture = A11yFixture::open(cx, 480., "Code doc", source);

    let snap_en = fixture.snapshot();
    let (_, doc_en) = validate_and_extract_document(&snap_en, "en copy button");
    let buttons_en = nodes_with_role(&doc_en, Role::Button);
    assert!(
        buttons_en
            .iter()
            .any(|(_, btn)| btn.label() == Some("Copy code")),
        "in English, code block copy button must be named \"Copy code\": {buttons_en:#?}"
    );

    // Switch locale to Vietnamese and verify the button's accessible label localizes.
    fixture.visual.update(|_, cx| {
        yard_i18n::set_system_locale_for_tests(cx, Some("vi"));
        fixture.markdown.update(cx, |_, cx| cx.notify());
    });
    fixture.settle();
    let snap_vi = fixture.snapshot();
    let (_, doc_vi) = validate_and_extract_document(&snap_vi, "vi copy button");
    let buttons_vi = nodes_with_role(&doc_vi, Role::Button);
    assert!(
        buttons_vi.iter().any(|(_, btn)| {
            btn.label()
                .is_some_and(|label| !label.is_empty() && label != "Copy code")
        }),
        "in Vietnamese, code block copy button must use a localized label distinct from \"Copy code\": {buttons_vi:#?}"
    );
}

fn validate_document_no_orphans(update: &TreeUpdate, context: &str) -> (NodeId, TreeUpdate) {
    let (doc_id, doc_update) = validate_and_extract_document(update, context);
    if doc_update.nodes.len() != update.nodes.len() {
        let reachable: HashSet<NodeId> = doc_update.nodes.iter().map(|(id, _)| *id).collect();
        let orphans: Vec<(NodeId, Role, Option<&str>)> = update
            .nodes
            .iter()
            .filter(|(id, _)| !reachable.contains(id))
            .map(|(id, node)| (*id, node.role(), node.label()))
            .collect();
        panic!(
            "{context}: found {} orphan a11y node(s) unreachable from Document: {orphans:?}",
            orphans.len()
        );
    }
    (doc_id, doc_update)
}

#[gpui::test]
fn task_checkboxes_publish_one_readonly_node_in_list_item_with_no_orphans_or_focus(
    cx: &mut TestAppContext,
) {
    let source = "- [x] Done task\n- [ ] Open task";
    let mut fixture = A11yFixture::open(cx, 480., "Tasks doc", source);

    let snap = fixture.snapshot();
    let (_, doc) = validate_document_no_orphans(&snap, "task list initial");
    let map = node_map(&doc);

    // Exactly one CheckBox node per task in the entire update, read-only, inside its ListItem.
    let all_checkboxes = nodes_with_role(&snap, Role::CheckBox);
    assert_eq!(
        all_checkboxes.len(),
        2,
        "expected exactly 2 CheckBox nodes in full TreeUpdate: {all_checkboxes:#?}"
    );

    let items = nodes_with_role(&doc, Role::ListItem);
    assert_eq!(items.len(), 2, "expected 2 ListItem nodes");
    for ((item_id, item), (expected_toggled, expected_text)) in items
        .iter()
        .zip([(Toggled::True, "Done task"), (Toggled::False, "Open task")])
    {
        let item_boxes: Vec<(NodeId, &Node)> = item
            .children()
            .iter()
            .map(|id| (*id, map[id]))
            .filter(|(_, node)| node.role() == Role::CheckBox)
            .collect();
        assert_eq!(
            item_boxes.len(),
            1,
            "ListItem {item_id:?} must contain exactly one direct CheckBox child: {item_boxes:?}"
        );
        let (_, checkbox) = item_boxes[0];
        assert!(checkbox.is_read_only(), "task CheckBox must be read-only");
        assert_eq!(checkbox.toggled(), Some(expected_toggled));
        assert!(
            !checkbox.supports_action(Action::Click),
            "read-only task CheckBox must not support Action::Click"
        );
        assert!(
            !checkbox.supports_action(Action::Focus),
            "read-only task CheckBox must not support Action::Focus"
        );
        assert!(text_under(&map, *item_id).contains(expected_text));
    }

    // Clicking a task checkbox must not move focus onto a live checkbox control,
    // and Tab from Markdown must not visit task checkboxes.
    let md_focus = fixture.visual.read(|cx| fixture.markdown.focus_handle(cx));
    let task0 = fixture.bounds("markdown-task-0").center();
    fixture
        .visual
        .simulate_mouse_move(task0, None, Modifiers::default());
    fixture
        .visual
        .simulate_mouse_down(task0, MouseButton::Left, Modifiers::default());
    fixture
        .visual
        .simulate_mouse_up(task0, MouseButton::Left, Modifiers::default());
    fixture.settle();
    assert_eq!(
        fixture.visual.update(|window, cx| window.focused(cx)),
        Some(md_focus.clone()),
        "clicking a task checkbox must not focus a separate checkbox control"
    );
    fixture.key("tab");
    assert_eq!(
        fixture.visual.update(|window, cx| window.focused(cx)),
        Some(md_focus),
        "Tab from Document with only task items must not focus a task checkbox"
    );

    let after_snap = fixture.snapshot();
    validate_document_no_orphans(&after_snap, "task list after click and tab");
}

#[gpui::test]
fn code_copy_button_publishes_single_node_with_no_orphans_across_hover_and_focus(
    cx: &mut TestAppContext,
) {
    let source = "```rust\nlet a = 1;\n```\n\n```text\nlet b = 2;\n```";
    let mut fixture = A11yFixture::open(cx, 480., "Code doc", source);
    let _ = fixture.take_updates();

    let assert_exact_two_copy_buttons = |snap: &TreeUpdate, stage: &str| {
        let (_, doc) = validate_document_no_orphans(snap, stage);
        let map = node_map(&doc);
        let all_buttons = nodes_with_role(snap, Role::Button);
        assert_eq!(
            all_buttons.len(),
            2,
            "{stage}: expected exactly 2 Role::Button nodes in full TreeUpdate (1 per code block), got {all_buttons:#?}"
        );
        for (_, btn) in &all_buttons {
            assert_eq!(btn.label(), Some("Copy code"), "{stage}: button label");
        }
        let codes = nodes_with_role(&doc, Role::Code);
        assert_eq!(codes.len(), 2, "{stage}: expected 2 Code blocks");
        for (code_id, code_node) in codes {
            let code_buttons: Vec<NodeId> = code_node
                .children()
                .iter()
                .copied()
                .filter(|id| map[id].role() == Role::Button)
                .collect();
            assert_eq!(
                code_buttons.len(),
                1,
                "{stage}: Code block {code_id:?} must own exactly 1 Copy code button"
            );
        }
    };

    // 1. Neither hovered nor focused.
    fixture
        .visual
        .simulate_mouse_move(point(px(2.), px(2.)), None, Modifiers::default());
    fixture.settle();
    let unhovered = fixture.snapshot();
    assert_exact_two_copy_buttons(&unhovered, "unhovered and unfocused");

    // 2. Hovered over code block 0.
    let code0 = fixture.bounds("markdown-code-0").center();
    fixture
        .visual
        .simulate_mouse_move(code0, None, Modifiers::default());
    fixture.settle();
    for (idx, update) in fixture.take_updates().iter().enumerate() {
        assert_exact_two_copy_buttons(update, &format!("hovered code 0 update[{idx}]"));
    }
    let hovered0 = fixture.snapshot();
    assert_exact_two_copy_buttons(&hovered0, "hovered code 0");

    // 3. Move hover directly to code block 1.
    let code1 = fixture.bounds("markdown-code-1").center();
    fixture
        .visual
        .simulate_mouse_move(code1, None, Modifiers::default());
    fixture.settle();
    let hovered1 = fixture.snapshot();
    assert_exact_two_copy_buttons(&hovered1, "hovered code 1");

    // 4. Move pointer away and focus code block 0's copy button via keyboard Tab.
    fixture
        .visual
        .simulate_mouse_move(point(px(2.), px(2.)), None, Modifiers::default());
    fixture.settle();
    let md_focus = fixture.visual.read(|cx| fixture.markdown.focus_handle(cx));
    fixture
        .visual
        .update(|window, cx| md_focus.focus(window, cx));
    fixture.settle();
    fixture.key("tab");
    assert!(
        fixture
            .visual
            .debug_bounds("markdown-code-copy-0")
            .is_some(),
        "Tab from Document must focus code block 0's copy button"
    );
    let focused_snap = fixture.snapshot();
    assert_exact_two_copy_buttons(&focused_snap, "keyboard-focused copy button");
}

#[gpui::test]
fn multi_span_multiline_and_linked_image_publish_one_link_and_raw_html_publishes_none(
    cx: &mut TestAppContext,
) {
    // 1. Styled multi-span link is one Link node.
    {
        let mut app = cx.new_app();
        let mut fixture = A11yFixture::open(
            &mut app,
            480.,
            "Styled link",
            "[Click **here** now](https://example.com)",
        );
        let snap = fixture.snapshot();
        let (_, doc) = validate_document_no_orphans(&snap, "styled link");
        let links = nodes_with_role(&doc, Role::Link);
        assert_eq!(
            links.len(),
            1,
            "[Click **here** now] must publish exactly 1 Link node, got {links:#?}"
        );
        assert_eq!(links[0].1.url(), Some("https://example.com"));
        assert_eq!(links[0].1.label(), Some("Click here now"));
    }

    // 2. Multi-line link is one Link node.
    {
        let mut app = cx.new_app();
        let mut fixture = A11yFixture::open(
            &mut app,
            480.,
            "Multiline link",
            "[line 1\nline 2](https://example.com/lines)",
        );
        let snap = fixture.snapshot();
        let (_, doc) = validate_document_no_orphans(&snap, "multiline link");
        let links = nodes_with_role(&doc, Role::Link);
        assert_eq!(
            links.len(),
            1,
            "[line 1\\nline 2] must publish exactly 1 Link node, got {links:#?}"
        );
        assert_eq!(links[0].1.url(), Some("https://example.com/lines"));
    }

    // 3. Linked image keeps enclosing link URL for the whole link.
    {
        let mut app = cx.new_app();
        let mut fixture = A11yFixture::open(
            &mut app,
            480.,
            "Linked image",
            "[![alt](img.png) tail](https://example.com/page)",
        );
        let snap = fixture.snapshot();
        let (_, doc) = validate_document_no_orphans(&snap, "linked image");
        let links = nodes_with_role(&doc, Role::Link);
        assert_eq!(
            links.len(),
            1,
            "linked image must publish exactly 1 Link node, got {links:#?}"
        );
        assert_eq!(links[0].1.url(), Some("https://example.com/page"));
    }

    // 4. URLs inside raw HTML attributes and comments publish 0 Link nodes.
    {
        let mut app = cx.new_app();
        let mut fixture = A11yFixture::open(
            &mut app,
            640.,
            "Raw HTML",
            "Before <a href=\"https://example.com/html\">label</a> and <a href=\"https://x.y\">x</a> and <!-- https://example.com/comment --> and <!-- https://x.y --> after.",
        );
        let snap = fixture.snapshot();
        let (_, doc) = validate_document_no_orphans(&snap, "raw html");
        let links = nodes_with_role(&doc, Role::Link);
        assert!(
            links.is_empty(),
            "URLs inside raw HTML must not become Link nodes: {links:#?}"
        );
    }
}

#[gpui::test]
fn code_copy_button_is_one_focusable_published_element_handling_focus_and_click(
    cx: &mut TestAppContext,
) {
    let source = "```rust\nlet single_elem = 1;\n```";
    let mut fixture = A11yFixture::open(cx, 480., "Single copy button", source);
    let md_focus = fixture.visual.read(|cx| fixture.markdown.focus_handle(cx));

    let assert_single_button_node = |snap: &TreeUpdate,
                                     stage: &str|
     -> (NodeId, gpui::accesskit::Rect) {
        let (_, doc) = validate_document_no_orphans(snap, stage);
        let map = node_map(&doc);
        let all_buttons = nodes_with_role(snap, Role::Button);
        assert_eq!(
            all_buttons.len(),
            1,
            "{stage}: expected exactly 1 published Role::Button in full TreeUpdate, got {all_buttons:#?}"
        );
        let (btn_id, btn) = all_buttons[0];
        assert_eq!(btn.label(), Some("Copy code"), "{stage}: button label");
        assert!(
            btn.children().is_empty(),
            "{stage}: Copy code Button must not wrap another published child node: {:?}",
            btn.children()
        );
        assert!(
            btn.supports_action(Action::Focus),
            "{stage}: published Copy code Role::Button must support Action::Focus (not split onto a separate role-less focus wrapper)"
        );
        assert!(
            btn.supports_action(Action::Click),
            "{stage}: published Copy code Role::Button must support Action::Click"
        );

        let codes = nodes_with_role(&doc, Role::Code);
        assert_eq!(codes.len(), 1, "{stage}: expected 1 Code block");
        let non_text_children: Vec<(NodeId, Role)> = codes[0]
            .1
            .children()
            .iter()
            .map(|id| (*id, map[id].role()))
            .filter(|(_, role)| *role != Role::TextRun)
            .collect();
        assert_eq!(
            non_text_children,
            vec![(btn_id, Role::Button)],
            "{stage}: Code block must publish no second element next to the single Copy code Button"
        );

        // Verify via AccessKit consumer that the single published Button advertises Focus & Click.
        let consumer = Tree::new(doc, true);
        let mut consumer_buttons = Vec::new();
        let mut stack = vec![consumer.state().root()];
        while let Some(node) = stack.pop() {
            if node.role() == Role::Button {
                consumer_buttons.push(node);
            }
            for child in node.filtered_children(&common_filter) {
                stack.push(child);
            }
        }
        assert_eq!(
            consumer_buttons.len(),
            1,
            "{stage}: consumer must expose exactly 1 Button under common_filter"
        );
        let consumer_btn = consumer_buttons[0];
        assert!(
            consumer_btn.supports_action(Action::Focus, &common_filter),
            "{stage}: consumer Button must support Action::Focus"
        );
        assert!(
            consumer_btn.supports_action(Action::Click, &common_filter),
            "{stage}: consumer Button must support Action::Click"
        );

        let rect = btn
            .bounds()
            .unwrap_or_else(|| panic!("{stage}: published Button must expose bounds"));
        (btn_id, rect)
    };

    // 1. Unhovered & unfocused.
    fixture
        .visual
        .simulate_mouse_move(point(px(2.), px(2.)), None, Modifiers::default());
    fixture.settle();
    let (btn_id, _) = assert_single_button_node(&fixture.snapshot(), "unhovered");

    // 2. Keyboard Tab: Document -> Copy code button -> wraps straight back to Document
    //    (proving there is no second focusable element next to the copy button).
    fixture
        .visual
        .update(|window, cx| md_focus.focus(window, cx));
    fixture.settle();
    fixture.key("tab");
    let copy_focus = fixture
        .visual
        .update(|window, cx| window.focused(cx))
        .expect("Tab from Document must focus Copy code button");
    assert_ne!(
        copy_focus, md_focus,
        "Tab from Document must move focus onto the Copy code button"
    );
    let focused_bounds = fixture.bounds("markdown-code-copy-0");

    fixture.key("tab");
    assert_eq!(
        fixture.visual.update(|window, cx| window.focused(cx)),
        Some(md_focus.clone()),
        "second Tab must wrap back to Document with no second focusable element next to Copy code"
    );

    // Tab back onto the copy button and verify the published Button matches its focused bounds
    // and handles Enter and Space.
    fixture.key("tab");
    assert_eq!(
        fixture.visual.update(|window, cx| window.focused(cx)),
        Some(copy_focus)
    );
    let (focused_btn_id, focused_a11y_rect) =
        assert_single_button_node(&fixture.snapshot(), "keyboard-focused");
    assert_eq!(
        focused_btn_id, btn_id,
        "Copy code Button NodeId must stay stable on focus"
    );
    let scale = fixture.visual.update(|window, _| window.scale_factor()) as f64;
    let a11y_left = focused_a11y_rect.x0 / scale;
    let a11y_top = focused_a11y_rect.y0 / scale;
    let a11y_right = focused_a11y_rect.x1 / scale;
    let a11y_bottom = focused_a11y_rect.y1 / scale;
    assert!(
        (a11y_left - f64::from(f32::from(focused_bounds.left()))).abs() <= 2.0
            && (a11y_top - f64::from(f32::from(focused_bounds.top()))).abs() <= 2.0
            && (a11y_right - f64::from(f32::from(focused_bounds.right()))).abs() <= 2.0
            && (a11y_bottom - f64::from(f32::from(focused_bounds.bottom()))).abs() <= 2.0,
        "published Role::Button bounds ({a11y_left}..{a11y_right}, {a11y_top}..{a11y_bottom}) must match focused markdown-code-copy-0 bounds ({focused_bounds:?})"
    );

    for key in ["enter", "space"] {
        fixture
            .visual
            .write_to_clipboard(ClipboardItem::new_string(format!("before-{key}")));
        fixture.key(key);
        assert_eq!(
            fixture
                .visual
                .read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref(),
            Some("let single_elem = 1;"),
            "{key} on focused Copy code button must copy code"
        );
    }

    // 3. Hovered: same single published Button, clicking it copies code.
    let code0 = fixture.bounds("markdown-code-0").center();
    fixture
        .visual
        .simulate_mouse_move(code0, None, Modifiers::default());
    fixture.settle();
    let (hovered_btn_id, _) = assert_single_button_node(&fixture.snapshot(), "hovered");
    assert_eq!(hovered_btn_id, btn_id);
    let click_pt = fixture.bounds("markdown-code-copy-0").center();
    fixture
        .visual
        .write_to_clipboard(ClipboardItem::new_string("before-click".into()));
    fixture
        .visual
        .simulate_mouse_move(click_pt, None, Modifiers::default());
    fixture
        .visual
        .simulate_mouse_down(click_pt, MouseButton::Left, Modifiers::default());
    fixture
        .visual
        .simulate_mouse_up(click_pt, MouseButton::Left, Modifiers::default());
    fixture.settle();
    assert_eq!(
        fixture
            .visual
            .read_from_clipboard()
            .and_then(|item| item.text())
            .as_deref(),
        Some("let single_elem = 1;"),
        "clicking Copy code button must copy code"
    );
}
