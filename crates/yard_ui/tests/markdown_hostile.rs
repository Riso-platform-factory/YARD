//! Round-2 acceptance tests for `#86 markdown` hostile input resilience
//! (finding 4): no panic, no stack overflow, 32-level container nesting cap
//! with no content lost, unique ids on short table rows, 10 000-column table
//! rows, 1 MB lines, NUL bytes, and case-insensitive bare URL schemes.

#[allow(dead_code)]
#[path = "support/a11y.rs"]
mod a11y;

#[path = "support/timing.rs"]
mod timing;

use accesskit_consumer::Tree;
use gpui::{
    AppContext, Bounds, Context, Entity, FocusHandle, Focusable, InteractiveElement, IntoElement,
    Modifiers, MouseButton, ParentElement, Pixels, Render, ScrollHandle,
    StatefulInteractiveElement, Styled, TestAppContext, VisualTestContext, Window,
    accesskit::{Node, NodeId, Role, Toggled, TreeId, TreeInfo, TreeUpdate},
    div, point, px, size,
};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    io::Read,
    process::Stdio,
    rc::Rc,
    time::{Duration, Instant},
};
use yard_ui::{Markdown, bind_rich_text_keys, v_flex};

type NodeMap<'a> = HashMap<NodeId, &'a Node>;
type StringLog = Rc<RefCell<Vec<String>>>;
type LinkSummary<'a> = (Option<&'a str>, Option<&'a str>);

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

const DEFAULT_CHILD_DEADLINE: Duration = Duration::from_secs(30);

/// Runs a stack-overflow-prone or timeout-prone test in a child process of this
/// test binary with a deadline watchdog that kills and reaps a hung child and
/// verifies that the child ran and passed exactly the intended test (`1 passed`).
fn run_isolated(test_name: &str) -> bool {
    run_isolated_with_deadline(test_name, DEFAULT_CHILD_DEADLINE)
}

fn run_isolated_with_deadline(test_name: &str, deadline: Duration) -> bool {
    const GUARD: &str = "YARD_MD_HOSTILE_CHILD";
    if std::env::var(GUARD).as_deref() == Ok(test_name) {
        return false;
    }
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test_name, "--nocapture"])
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

    let end = Instant::now() + deadline;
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
                "isolated hostile test `{test_name}` exceeded deadline of {deadline:?} (killed and reaped: {reaped:?}):\n--- stdout ---\n{}\n--- stderr ---\n{}",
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
        "isolated hostile test `{test_name}` failed or aborted (status={status}):\n--- stdout ---\n{stdout}\n--- stderr ---\n{stderr}",
    );
    assert!(
        stdout.contains("1 passed; 0 failed"),
        "isolated hostile test `{test_name}` must run and pass exactly 1 test (`1 passed; 0 failed`), got:\n--- stdout ---\n{stdout}\n--- stderr ---\n{stderr}",
    );
    true
}

struct HostileHost {
    root: FocusHandle,
    markdown: Entity<Markdown>,
    width: Pixels,
}

impl Render for HostileHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        a11y::record_frame(window, cx);
        v_flex()
            .size_full()
            .p_4()
            .track_focus(&self.root)
            .child(div().w(self.width).child(self.markdown.clone()))
    }
}

struct HostileFixture {
    visual: VisualTestContext,
    markdown: Entity<Markdown>,
}

impl HostileFixture {
    fn open(
        cx: &mut TestAppContext,
        width: f32,
        build: impl FnOnce(&mut Window, &mut Context<Markdown>) -> Markdown,
    ) -> Self {
        init_app(cx);
        let window = cx.open_window(size(px(width.max(640.)), px(900.)), move |window, cx| {
            let markdown = cx.new(|cx| build(window, cx));
            HostileHost {
                root: cx.focus_handle(),
                markdown,
                width: px(width),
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

    fn open_text(cx: &mut TestAppContext, width: f32, text: &str) -> Self {
        let owned = text.to_owned();
        Self::open(cx, width, move |window, cx| {
            Markdown::new(owned.as_str(), window, cx).label("Hostile doc")
        })
    }

    fn plain_text(&self) -> String {
        self.markdown
            .read_with(&self.visual, |md, _| md.plain_text().to_owned())
    }

    fn set_text(&mut self, text: &str) {
        self.visual
            .update(|_, cx| self.markdown.update(cx, |md, cx| md.set_text(text, cx)));
        settle_scheduled(&mut self.visual);
    }

    fn append(&mut self, chunk: &str) {
        self.visual
            .update(|_, cx| self.markdown.update(cx, |md, cx| md.append(chunk, cx)));
        settle_scheduled(&mut self.visual);
    }

    fn take_updates(&mut self) -> Vec<TreeUpdate> {
        a11y::take_frames(&mut self.visual)
    }

    fn snapshot(&mut self) -> TreeUpdate {
        a11y::draw_active_tree(&mut self.visual)
    }

    fn bounds(&mut self, selector: &str) -> Bounds<Pixels> {
        let key: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.visual
            .debug_bounds(key)
            .unwrap_or_else(|| panic!("expected debug selector `{selector}`"))
    }

    fn click(&mut self, selector: &str) {
        let at = self.bounds(selector).center();
        self.visual
            .simulate_mouse_move(at, None, Modifiers::default());
        self.visual
            .simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
        self.visual
            .simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
        settle_scheduled(&mut self.visual);
    }
}

fn validate_tree_update(update: &TreeUpdate, context: &str) -> (NodeId, TreeUpdate) {
    assert!(
        !update.nodes.is_empty(),
        "{context}: drawn TreeUpdate must not be empty"
    );
    let mut map: NodeMap<'_> = HashMap::with_capacity(update.nodes.len());
    for (id, node) in &update.nodes {
        let prev = map.insert(*id, node);
        assert!(
            prev.is_none(),
            "{context}: duplicate NodeId {id:?} (role={:?})",
            node.role()
        );
    }
    for (id, node) in &update.nodes {
        for &child in node.children() {
            assert!(
                map.contains_key(&child),
                "{context}: node {id:?} ({:?}) references missing child {child:?}",
                node.role()
            );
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
        "{context}: expected 1 Role::Document, got {docs:?}"
    );
    let doc_id = docs[0];

    let mut reachable = Vec::with_capacity(update.nodes.len());
    let mut visited = HashSet::with_capacity(update.nodes.len());
    let mut stack = vec![doc_id];
    while let Some(id) = stack.pop() {
        assert!(
            visited.insert(id),
            "{context}: cycle or shared parent at node {id:?}"
        );
        let node = *map
            .get(&id)
            .unwrap_or_else(|| panic!("{context}: missing node {id:?}"));
        reachable.push((id, node.clone()));
        for &child in node.children().iter().rev() {
            stack.push(child);
        }
    }

    let ancestors = a11y::ancestors(update, doc_id);
    assert_eq!(
        visited.len(),
        update
            .nodes
            .iter()
            .filter(|(id, _)| !ancestors.contains(id))
            .count(),
        "{context}: found {} orphan a11y node(s) unreachable from Document",
        update.nodes.len() - visited.len()
    );

    let doc_update = TreeUpdate {
        nodes: reachable,
        tree: Some(TreeInfo::new(doc_id)),
        tree_id: TreeId::ROOT,
        focus: doc_id,
    };
    let _ = Tree::new(doc_update.clone(), true);
    (doc_id, doc_update)
}

fn max_container_depth(update: &TreeUpdate, root: NodeId) -> usize {
    let map: NodeMap<'_> = update.nodes.iter().map(|(id, node)| (*id, node)).collect();
    let mut best = 0usize;
    let mut stack = vec![(root, 0usize)];
    while let Some((id, depth)) = stack.pop() {
        let node = map[&id];
        let next = depth + usize::from(matches!(node.role(), Role::Blockquote | Role::List));
        best = best.max(next);
        for &child in node.children() {
            stack.push((child, next));
        }
    }
    best
}

fn text_under(update: &TreeUpdate, root: NodeId) -> String {
    let map: NodeMap<'_> = update.nodes.iter().map(|(id, node)| (*id, node)).collect();
    let mut out = String::new();
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        let node = map[&id];
        if node.role() == Role::TextRun {
            if let Some(value) = node.value() {
                out.push_str(value);
            }
        } else {
            for &child in node.children().iter().rev() {
                stack.push(child);
            }
        }
    }
    out
}

#[gpui::test]
fn hostile_overlapping_mailto_does_not_panic(cx: &mut TestAppContext) {
    let source = "mailto:a@b.mailto:c@d.com";
    let mut fixture = HostileFixture::open_text(cx, 480., source);
    let snap = fixture.snapshot();
    validate_tree_update(&snap, "overlapping mailto");
    assert_eq!(fixture.plain_text(), source);
}

#[gpui::test]
fn hostile_1000_nested_blockquotes_capped_at_32_with_no_content_lost(cx: &mut TestAppContext) {
    if run_isolated("hostile_1000_nested_blockquotes_capped_at_32_with_no_content_lost") {
        return;
    }

    let source = format!(
        "> quote_top_word\n{}quote_mid_word\n{}quote_deepest_word\n",
        "> ".repeat(32),
        "> ".repeat(1000),
    );
    let mut fixture = HostileFixture::open_text(cx, 480., &source);
    let snap = fixture.snapshot();
    let (doc_id, doc) = validate_tree_update(&snap, "1000 nested blockquotes");

    let depth = max_container_depth(&doc, doc_id);
    assert_eq!(
        depth, 32,
        "1000 nested blockquotes must cap container nesting at 32 levels, got {depth}"
    );

    let plain = fixture.plain_text();
    for word in ["quote_top_word", "quote_mid_word", "quote_deepest_word"] {
        assert!(
            plain.contains(word),
            "plain_text lost `{word}` under 1000 nested blockquotes"
        );
    }
}

#[gpui::test]
fn hostile_50_nested_lists_capped_at_32_with_no_content_lost(cx: &mut TestAppContext) {
    if run_isolated("hostile_50_nested_lists_capped_at_32_with_no_content_lost") {
        return;
    }

    let mut source = String::new();
    for level in 0..50 {
        source.push_str(&"  ".repeat(level));
        source.push_str(&format!("- list50_word_{level}\n"));
    }

    let mut fixture = HostileFixture::open_text(cx, 480., &source);
    let snap = fixture.snapshot();
    let (doc_id, doc) = validate_tree_update(&snap, "50 nested lists");

    let depth = max_container_depth(&doc, doc_id);
    assert_eq!(
        depth, 32,
        "50 nested lists must cap container nesting at 32 levels, got {depth}"
    );

    let plain = fixture.plain_text();
    for level in 0..50 {
        let word = format!("list50_word_{level}");
        assert!(
            plain.contains(&word),
            "plain_text lost `{word}` under 50 nested lists"
        );
    }
}

#[gpui::test]
fn hostile_1000_nested_lists_capped_at_32_with_no_content_lost(cx: &mut TestAppContext) {
    if run_isolated("hostile_1000_nested_lists_capped_at_32_with_no_content_lost") {
        return;
    }

    let mut source = String::new();
    for level in 0..1000 {
        source.push_str(&"  ".repeat(level));
        source.push_str(&format!("- list1000_word_{level}\n"));
    }

    let mut fixture = HostileFixture::open_text(cx, 480., &source);
    let snap = fixture.snapshot();
    let (doc_id, doc) = validate_tree_update(&snap, "1000 nested lists");

    let depth = max_container_depth(&doc, doc_id);
    assert_eq!(
        depth, 32,
        "1000 nested lists must cap container nesting at 32 levels, got {depth}"
    );

    let plain = fixture.plain_text();
    for level in 0..1000 {
        let word = format!("list1000_word_{level}");
        assert!(
            plain.contains(&word),
            "plain_text lost `{word}` under 1000 nested lists"
        );
    }
}

#[gpui::test]
fn hostile_10000_column_table_row_renders_without_panic(cx: &mut TestAppContext) {
    // 1. A 2-column table followed by a 10 000-column body row.
    {
        let mut app = cx.new_app();
        let mut row = String::with_capacity(30_005);
        for i in 0..10_000 {
            row.push_str("|c");
            if i == 0 {
                row.push('0');
            }
        }
        row.push('|');
        let source = format!("| A | B |\n| - | - |\n{row}\n");
        let mut fixture = HostileFixture::open_text(&mut app, 480., &source);
        let snap = fixture.snapshot();
        validate_tree_update(&snap, "10000-column body row");
        assert!(fixture.plain_text().contains("c0"));
    }

    // 2. A standalone 10 000-column pipe row (not a valid table, single line of 10 000 cells).
    {
        let mut app = cx.new_app();
        let row = format!("{}|", "|x".repeat(10_000));
        let mut fixture = HostileFixture::open_text(&mut app, 480., &row);
        let snap = fixture.snapshot();
        validate_tree_update(&snap, "10000-column pipe row");
        assert_eq!(fixture.plain_text().len(), row.len());
    }
}

#[gpui::test]
fn hostile_table_short_body_row_gets_empty_cells_and_unique_ids(cx: &mut TestAppContext) {
    let source = "| A | B | C | D |\n| --- | --- | --- | --- |\n| only |\n| x | y |\n";
    let mut fixture = HostileFixture::open_text(cx, 480., source);

    let updates = fixture.take_updates();
    assert!(
        !updates.is_empty(),
        "short-row table must record at least one TreeUpdate"
    );
    for (idx, update) in updates.iter().enumerate() {
        validate_tree_update(update, &format!("short-row table update[{idx}]"));
    }

    let snap = fixture.snapshot();
    let (_, doc) = validate_tree_update(&snap, "short-row table snapshot");
    let map: NodeMap<'_> = doc.nodes.iter().map(|(id, node)| (*id, node)).collect();

    let table = doc
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Role::Table)
        .expect("expected Role::Table");
    assert_eq!(table.1.row_count(), Some(3));
    assert_eq!(table.1.column_count(), Some(4));

    let rows: Vec<(NodeId, &Node)> = table
        .1
        .children()
        .iter()
        .map(|id| (*id, map[id]))
        .filter(|(_, node)| node.role() == Role::Row)
        .collect();
    assert_eq!(rows.len(), 3);

    // Body row 1 (`| only |`) must have 4 unique Cell children (col 0 = "only", cols 1..=3 empty).
    let row1_cells: Vec<(NodeId, &Node)> = rows[1]
        .1
        .children()
        .iter()
        .map(|id| (*id, map[id]))
        .filter(|(_, node)| node.role() == Role::Cell)
        .collect();
    assert_eq!(row1_cells.len(), 4, "short body row 1 must get empty cells");
    let row1_ids: HashSet<NodeId> = row1_cells.iter().map(|(id, _)| *id).collect();
    assert_eq!(row1_ids.len(), 4, "all cells in row 1 must have unique ids");
    assert_eq!(text_under(&doc, row1_cells[0].0), "only");
    for (col, (cell_id, cell_node)) in row1_cells.iter().enumerate().skip(1) {
        assert_eq!(cell_node.column_index(), Some(col));
        assert!(
            text_under(&doc, *cell_id).is_empty(),
            "synthesized empty cell ({col}) must have empty text"
        );
    }

    // Body row 2 (`| x | y |`) must also have 4 unique Cell children (cols 2..=3 empty).
    let row2_cells: Vec<(NodeId, &Node)> = rows[2]
        .1
        .children()
        .iter()
        .map(|id| (*id, map[id]))
        .filter(|(_, node)| node.role() == Role::Cell)
        .collect();
    assert_eq!(row2_cells.len(), 4, "short body row 2 must get empty cells");
    let row2_ids: HashSet<NodeId> = row2_cells.iter().map(|(id, _)| *id).collect();
    assert_eq!(row2_ids.len(), 4, "all cells in row 2 must have unique ids");
    assert_eq!(text_under(&doc, row2_cells[0].0), "x");
    assert_eq!(text_under(&doc, row2_cells[1].0), "y");
    for (col, (cell_id, cell_node)) in row2_cells.iter().enumerate().skip(2) {
        assert_eq!(cell_node.column_index(), Some(col));
        assert!(text_under(&doc, *cell_id).is_empty());
    }
}

#[gpui::test]
fn hostile_one_megabyte_line_and_nul_bytes_render_without_panic(cx: &mut TestAppContext) {
    // 1. 1 MB single line.
    {
        let mut app = cx.new_app();
        let line = "a".repeat(1024 * 1024);
        let mut fixture = HostileFixture::open_text(&mut app, 480., &line);
        let snap = fixture.snapshot();
        validate_tree_update(&snap, "1 MB line");
        assert_eq!(fixture.plain_text().len(), 1024 * 1024);
    }

    // 2. NUL bytes in prose, code, and link text.
    {
        let mut app = cx.new_app();
        let source = "before\0after\n\n```\ncode\0nul\n```\n\n[link\0name](https://example.com)";
        let mut fixture = HostileFixture::open_text(&mut app, 480., source);
        let snap = fixture.snapshot();
        validate_tree_update(&snap, "NUL bytes");
        let plain = fixture.plain_text();
        assert!(plain.contains("before") && plain.contains("after"));
        assert!(plain.contains("code") && plain.contains("nul"));
    }
}

#[gpui::test]
fn hostile_uppercase_https_http_and_mailto_are_links(cx: &mut TestAppContext) {
    let source =
        "Visit HTTPS://EXAMPLE.COM/UPPER and HTTP://EXAMPLE.ORG/PLAIN and MAILTO:USER@EXAMPLE.COM.";
    let opened: StringLog = Rc::default();
    let opened_cb = opened.clone();
    let mut fixture = HostileFixture::open(cx, 600., move |window, cx| {
        let opened = opened_cb.clone();
        Markdown::new(source, window, cx)
            .label("Uppercase schemes")
            .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
    });

    let snap = fixture.snapshot();
    let (_, doc) = validate_tree_update(&snap, "uppercase URL schemes");
    let link_urls: Vec<String> = doc
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::Link)
        .filter_map(|(_, node)| node.url().map(ToOwned::to_owned))
        .collect();
    assert_eq!(
        link_urls.len(),
        3,
        "HTTPS://, HTTP://, and MAILTO: in upper case must all become Link nodes: {link_urls:?}"
    );
    assert!(link_urls[0].eq_ignore_ascii_case("https://example.com/upper"));
    assert!(link_urls[1].eq_ignore_ascii_case("http://example.org/plain"));
    assert!(link_urls[2].eq_ignore_ascii_case("mailto:user@example.com"));

    fixture.click("markdown-link-0");
    fixture.click("markdown-link-1");
    fixture.click("markdown-link-2");
    assert_eq!(
        opened.borrow().len(),
        3,
        "clicking all 3 uppercase-scheme bare links must invoke on_link: {:?}",
        opened.borrow()
    );
}

// =========================================================================
// Round 3: 32nd-container wholeness, real 10 000-column table, long link wraps
// =========================================================================

fn containers_at_depth(update: &TreeUpdate, root: NodeId, target_depth: usize) -> Vec<NodeId> {
    let map: NodeMap<'_> = update.nodes.iter().map(|(id, node)| (*id, node)).collect();
    let mut found = Vec::new();
    let mut stack = vec![(root, 0usize)];
    while let Some((id, depth)) = stack.pop() {
        let node = map[&id];
        let is_container = matches!(node.role(), Role::Blockquote | Role::List);
        let next = depth + usize::from(is_container);
        if is_container && next == target_depth {
            found.push(id);
        }
        for &child in node.children().iter().rev() {
            stack.push((child, next));
        }
    }
    found
}

#[gpui::test]
fn hostile_nesting_cap_32_preserves_list_items_markers_tasks_and_deeper_content(
    cx: &mut TestAppContext,
) {
    if run_isolated("hostile_nesting_cap_32_preserves_list_items_markers_tasks_and_deeper_content")
    {
        return;
    }

    // 1. 32+ nested lists: the 32nd List keeps its ListItems, markers, and task CheckBoxes,
    //    deeper items draw inside it, and plain_text has every word.
    {
        let mut app = cx.new_app();
        let mut source = String::new();
        let mut expected_words = Vec::new();
        for level in 0..31 {
            let word = format!("list_outer_{level}");
            source.push_str(&"  ".repeat(level));
            source.push_str(&format!("- {word}\n"));
            expected_words.push(word);
        }
        let p31 = "  ".repeat(31);
        source.push_str(&format!("{p31}- [x] list32_checked\n"));
        source.push_str(&format!("{p31}- [ ] list32_unchecked\n"));
        source.push_str(&format!("{p31}- list32_plain\n"));
        source.push_str(&format!("{}- list33_deeper\n", "  ".repeat(32)));
        source.push_str(&format!("{}- list34_deepest\n", "  ".repeat(33)));
        expected_words.extend(
            [
                "list32_checked",
                "list32_unchecked",
                "list32_plain",
                "list33_deeper",
                "list34_deepest",
            ]
            .into_iter()
            .map(ToOwned::to_owned),
        );

        let mut fixture = HostileFixture::open_text(&mut app, 960., &source);
        let snap = fixture.snapshot();
        let (doc_id, doc) = validate_tree_update(&snap, "32nd list with tasks and deeper items");
        let map: NodeMap<'_> = doc.nodes.iter().map(|(id, node)| (*id, node)).collect();

        assert_eq!(max_container_depth(&doc, doc_id), 32);
        let at_32 = containers_at_depth(&doc, doc_id, 32);
        assert_eq!(
            at_32.len(),
            1,
            "expected exactly 1 container at depth 32, got {at_32:?}"
        );
        let list32_id = at_32[0];
        assert_eq!(map[&list32_id].role(), Role::List);

        let list32_items: Vec<NodeId> = map[&list32_id]
            .children()
            .iter()
            .copied()
            .filter(|id| map[id].role() == Role::ListItem)
            .collect();
        assert_eq!(
            list32_items.len(),
            3,
            "32nd List must keep its 3 ListItem children instead of flattening them, got {list32_items:?}"
        );

        // First two items at level 32 keep their task CheckBoxes (checked and unchecked).
        let checkboxes: Vec<(Toggled, bool)> = list32_items[..2]
            .iter()
            .flat_map(|item_id| {
                map[item_id]
                    .children()
                    .iter()
                    .filter(|cid| map[cid].role() == Role::CheckBox)
                    .map(|cid| (map[cid].toggled().unwrap(), map[cid].is_read_only()))
            })
            .collect();
        assert_eq!(
            checkboxes,
            vec![(Toggled::True, true), (Toggled::False, true)],
            "32nd List task items must publish checked and unchecked read-only CheckBox nodes"
        );
        // Task boxes and non-task marker are drawn at level 32.
        let _ = fixture.bounds("markdown-task-0");
        let _ = fixture.bounds("markdown-task-1");
        let _ = fixture.bounds("markdown-list-marker-33");

        // Deeper content (levels 33 and 34) is drawn inside the 32nd List's 3rd ListItem.
        let item3_text = text_under(&doc, list32_items[2]);
        for word in ["list32_plain", "list33_deeper", "list34_deepest"] {
            assert!(
                item3_text.contains(word),
                "32nd List's 3rd ListItem must contain deeper word `{word}`, got {item3_text:?}"
            );
        }

        let plain = fixture.plain_text();
        for word in &expected_words {
            assert!(
                plain.contains(word.as_str()),
                "plain_text lost `{word}` under 32+ nested lists"
            );
        }
    }

    // 2. 32+ nested blockquotes: deeper quote and list content draw inside the 32nd Blockquote.
    {
        let mut app = cx.new_app();
        let mut source = String::new();
        let mut expected_words = Vec::new();
        for depth in 1..=32 {
            let word = format!("quote_d_{depth}");
            source.push_str(&format!("{}{word}\n", "> ".repeat(depth)));
            expected_words.push(word);
        }
        source.push_str(&format!("{}quote33_deeper\n", "> ".repeat(33)));
        source.push_str(&format!("{}quote34_deepest\n", "> ".repeat(34)));
        source.push_str(&format!("{}- quote33_nested_list\n", "> ".repeat(32)));
        expected_words.extend(
            ["quote33_deeper", "quote34_deepest", "quote33_nested_list"]
                .into_iter()
                .map(ToOwned::to_owned),
        );

        let mut fixture = HostileFixture::open_text(&mut app, 960., &source);
        let snap = fixture.snapshot();
        let (doc_id, doc) = validate_tree_update(&snap, "32nd blockquote with deeper content");
        let map: NodeMap<'_> = doc.nodes.iter().map(|(id, node)| (*id, node)).collect();

        assert_eq!(max_container_depth(&doc, doc_id), 32);
        let at_32 = containers_at_depth(&doc, doc_id, 32);
        assert_eq!(at_32.len(), 1);
        assert_eq!(map[&at_32[0]].role(), Role::Blockquote);
        let _ = fixture.bounds("markdown-quote-31");

        let quote32_text = text_under(&doc, at_32[0]);
        for word in [
            "quote_d_32",
            "quote33_deeper",
            "quote34_deepest",
            "quote33_nested_list",
        ] {
            assert!(
                quote32_text.contains(word),
                "32nd Blockquote must draw deeper word `{word}` inside it, got {quote32_text:?}"
            );
        }

        let plain = fixture.plain_text();
        for word in &expected_words {
            assert!(
                plain.contains(word.as_str()),
                "plain_text lost `{word}` under 32+ nested blockquotes"
            );
        }
    }

    // 3. Mixed quotes and lists alternating to a 32nd List (with tasks + marker + deeper quote/list).
    {
        let mut app = cx.new_app();
        let mut pfx = String::new();
        let mut source = String::new();
        let mut expected_words = Vec::new();
        for depth in 1..=31 {
            if depth % 2 == 1 {
                let word = format!("mix_q_{depth}");
                source.push_str(&format!("{pfx}> {word}\n"));
                pfx.push_str("> ");
                expected_words.push(word);
            } else {
                let word = format!("mix_l_{depth}");
                source.push_str(&format!("{pfx}- {word}\n"));
                pfx.push_str("  ");
                expected_words.push(word);
            }
        }
        // Depth 32: List with 2 tasks + 1 plain item holding deeper quote (33) and list (34).
        source.push_str(&format!("{pfx}- [x] mix32_checked\n"));
        source.push_str(&format!("{pfx}- [ ] mix32_unchecked\n"));
        source.push_str(&format!("{pfx}- mix32_plain\n"));
        pfx.push_str("  ");
        source.push_str(&format!("{pfx}> mix33_deep_quote\n"));
        pfx.push_str("> ");
        source.push_str(&format!("{pfx}- mix34_deep_list\n"));
        expected_words.extend(
            [
                "mix32_checked",
                "mix32_unchecked",
                "mix32_plain",
                "mix33_deep_quote",
                "mix34_deep_list",
            ]
            .into_iter()
            .map(ToOwned::to_owned),
        );

        let mut fixture = HostileFixture::open_text(&mut app, 1100., &source);
        let snap = fixture.snapshot();
        let (doc_id, doc) = validate_tree_update(&snap, "mixed nesting ending in 32nd list");
        let map: NodeMap<'_> = doc.nodes.iter().map(|(id, node)| (*id, node)).collect();

        assert_eq!(max_container_depth(&doc, doc_id), 32);
        let at_32 = containers_at_depth(&doc, doc_id, 32);
        assert_eq!(at_32.len(), 1);
        let list32_id = at_32[0];
        assert_eq!(map[&list32_id].role(), Role::List);

        let list32_items: Vec<NodeId> = map[&list32_id]
            .children()
            .iter()
            .copied()
            .filter(|id| map[id].role() == Role::ListItem)
            .collect();
        assert_eq!(
            list32_items.len(),
            3,
            "mixed nesting: 32nd List must keep its 3 ListItem children, got {list32_items:?}"
        );
        let checkboxes: Vec<Toggled> = list32_items[..2]
            .iter()
            .flat_map(|item_id| {
                map[item_id]
                    .children()
                    .iter()
                    .filter(|cid| map[cid].role() == Role::CheckBox)
                    .filter_map(|cid| map[cid].toggled())
            })
            .collect();
        assert_eq!(
            checkboxes,
            vec![Toggled::True, Toggled::False],
            "mixed nesting: 32nd List must keep its task CheckBoxes"
        );
        let _ = fixture.bounds("markdown-task-0");
        let _ = fixture.bounds("markdown-task-1");

        let item3_text = text_under(&doc, list32_items[2]);
        for word in ["mix32_plain", "mix33_deep_quote", "mix34_deep_list"] {
            assert!(
                item3_text.contains(word),
                "mixed nesting: 32nd List must draw deeper `{word}` inside it, got {item3_text:?}"
            );
        }

        let plain = fixture.plain_text();
        for word in &expected_words {
            assert!(
                plain.contains(word.as_str()),
                "mixed nesting: plain_text lost `{word}`"
            );
        }
    }

    // 4. Mixed lists and quotes alternating to a 32nd Blockquote (with deeper list + quote inside).
    {
        let mut app = cx.new_app();
        let mut pfx = String::new();
        let mut source = String::new();
        let mut expected_words = Vec::new();
        for depth in 1..=31 {
            if depth % 2 == 1 {
                let word = format!("mixb_l_{depth}");
                source.push_str(&format!("{pfx}- {word}\n"));
                pfx.push_str("  ");
                expected_words.push(word);
            } else {
                let word = format!("mixb_q_{depth}");
                source.push_str(&format!("{pfx}> {word}\n"));
                pfx.push_str("> ");
                expected_words.push(word);
            }
        }
        // Depth 32: Blockquote holding deeper list (33) and quote (34).
        source.push_str(&format!("{pfx}> mixb32_quote\n"));
        pfx.push_str("> ");
        source.push_str(&format!("{pfx}- mixb33_deep_list\n"));
        pfx.push_str("  ");
        source.push_str(&format!("{pfx}> mixb34_deep_quote\n"));
        expected_words.extend(
            ["mixb32_quote", "mixb33_deep_list", "mixb34_deep_quote"]
                .into_iter()
                .map(ToOwned::to_owned),
        );

        let mut fixture = HostileFixture::open_text(&mut app, 1100., &source);
        let snap = fixture.snapshot();
        let (doc_id, doc) = validate_tree_update(&snap, "mixed nesting ending in 32nd quote");
        let map: NodeMap<'_> = doc.nodes.iter().map(|(id, node)| (*id, node)).collect();

        assert_eq!(max_container_depth(&doc, doc_id), 32);
        let at_32 = containers_at_depth(&doc, doc_id, 32);
        assert_eq!(at_32.len(), 1);
        assert_eq!(map[&at_32[0]].role(), Role::Blockquote);

        let quote32_text = text_under(&doc, at_32[0]);
        for word in ["mixb32_quote", "mixb33_deep_list", "mixb34_deep_quote"] {
            assert!(
                quote32_text.contains(word),
                "mixed nesting: 32nd Blockquote must draw deeper `{word}` inside it, got {quote32_text:?}"
            );
        }

        let plain = fixture.plain_text();
        for word in &expected_words {
            assert!(
                plain.contains(word.as_str()),
                "mixed nesting (quote32): plain_text lost `{word}`"
            );
        }
    }
}

#[gpui::test]
fn hostile_real_10000_column_table_renders_within_deadline_and_publishes_unique_ids(
    cx: &mut TestAppContext,
) {
    if run_isolated(
        "hostile_real_10000_column_table_renders_within_deadline_and_publishes_unique_ids",
    ) {
        return;
    }

    const COLS: usize = 10_000;
    let mut header = String::with_capacity(COLS * 7);
    let mut delim = String::with_capacity(COLS * 2 + 2);
    let mut body = String::with_capacity(COLS * 7);
    for col in 0..COLS {
        use std::fmt::Write;
        let _ = write!(&mut header, "|h{col}");
        delim.push_str("|-");
        let _ = write!(&mut body, "|c{col}");
    }
    header.push('|');
    delim.push('|');
    body.push('|');
    let source = format!("{header}\n{delim}\n{body}\n");

    let mut fixture = HostileFixture::open_text(cx, 480., &source);
    let snap = fixture.snapshot();
    let (_, doc) = validate_tree_update(&snap, "real 10000-column table");

    let table = doc
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Role::Table)
        .expect("real 10000-column table must publish a Role::Table node");
    assert_eq!(table.1.row_count(), Some(2));
    assert_eq!(table.1.column_count(), Some(COLS));

    let headers: Vec<(NodeId, &Node)> = doc
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::ColumnHeader)
        .map(|(id, node)| (*id, node))
        .collect();
    let cells: Vec<(NodeId, &Node)> = doc
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::Cell)
        .map(|(id, node)| (*id, node))
        .collect();
    assert_eq!(
        headers.len(),
        COLS,
        "expected {COLS} Role::ColumnHeader nodes, got {}",
        headers.len()
    );
    assert_eq!(
        cells.len(),
        COLS,
        "expected {COLS} Role::Cell nodes, got {}",
        cells.len()
    );

    let header_ids: HashSet<NodeId> = headers.iter().map(|(id, _)| *id).collect();
    let cell_ids: HashSet<NodeId> = cells.iter().map(|(id, _)| *id).collect();
    assert_eq!(header_ids.len(), COLS, "ColumnHeader ids must be unique");
    assert_eq!(cell_ids.len(), COLS, "Cell ids must be unique");
    assert!(
        header_ids.is_disjoint(&cell_ids),
        "ColumnHeader and Cell ids must not collide"
    );

    let plain = fixture.plain_text();
    for marker in ["h0", "h9999", "c0", "c9999"] {
        assert!(
            plain.contains(marker),
            "10000-column table plain_text missing `{marker}`"
        );
    }
}

struct NarrowWrapHost {
    root: FocusHandle,
    scroll: ScrollHandle,
    markdown: Entity<Markdown>,
}

impl Render for NarrowWrapHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        a11y::record_frame(window, cx);
        v_flex().size_full().track_focus(&self.root).child(
            div()
                .id("narrow-wrap-scroll")
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .w(px(80.))
                .h(px(400.))
                .child(div().w(px(10.)).child(self.markdown.clone())),
        )
    }
}

#[gpui::test]
fn hostile_long_wrapped_link_past_10000_rows_does_not_collide_with_next_link_ids(
    cx: &mut TestAppContext,
) {
    if run_isolated_with_deadline(
        "hostile_long_wrapped_link_past_10000_rows_does_not_collide_with_next_link_ids",
        Duration::from_secs(20),
    ) {
        return;
    }

    init_app(cx);
    // In NoopTextSystem at 14px body text (8.4px/char), a 10px wide view wraps 1 char per row,
    // so a 10 040-char URL wraps past 10 000 visual rows in the same leaf before link 1.
    let long_url = format!("https://example.com/{}", "a".repeat(10_020));
    let next_url = "https://example.com/next";
    let source = format!("{long_url} [next]({next_url})");
    let opened: StringLog = Rc::default();
    let opened_cb = opened.clone();
    let scroll = ScrollHandle::new();
    let scroll_for_host = scroll.clone();

    let window = cx.open_window(size(px(320.), px(460.)), move |window, cx| {
        let opened = opened_cb.clone();
        let markdown = cx.new(|cx| {
            Markdown::new(source.as_str(), window, cx)
                .label("Wrapped link")
                .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
        });
        NarrowWrapHost {
            root: cx.focus_handle(),
            scroll: scroll_for_host,
            markdown,
        }
    });
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.simulate_accessibility_activation();
    visual.update(|window, _| {
        window.activate_window();
    });
    settle_scheduled(&mut visual);

    // Verify link 0 wrapped past 10 000 visual rows (line height ~20px => > 180 000px tall).
    let view_bounds = visual
        .debug_bounds("markdown-view")
        .expect("markdown-view bounds");
    assert!(
        view_bounds.size.height > px(180_000.),
        "setup: link 0 must wrap past 10 000 visual rows, got height={:?}",
        view_bounds.size.height
    );

    // Scroll so row 10 000 of link 0 and row 0 of link 1 are both inside the visible viewport.
    let scroll_y = -(view_bounds.size.height - px(200.)).max(px(0.));
    scroll.set_offset(point(px(0.), scroll_y));
    visual.update(|window, _| window.refresh());
    settle_scheduled(&mut visual);

    // Verify accessibility tree publishes both links with unique NodeIds and exact URLs.
    let snap = a11y::draw_active_tree(&mut visual);
    let (_, doc) = validate_tree_update(&snap, "long wrapped link + next link");
    let link_urls: Vec<&str> = doc
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::Link)
        .filter_map(|(_, node)| node.url())
        .collect();
    assert_eq!(
        link_urls,
        vec![long_url.as_str(), next_url],
        "both links must publish with unique NodeIds and exact URLs"
    );

    // Hovering link 1 (`markdown-link-1`) must show its tooltip without being clobbered by a
    // colliding element id from fragment 10 000 of link 0.
    let link1 = visual
        .debug_bounds("markdown-link-1")
        .expect("markdown-link-1 must be drawn");
    assert!(
        link1.size.width > px(0.) && link1.size.height > px(0.),
        "markdown-link-1 must be visible inside scrolled viewport: {link1:?}"
    );
    visual.simulate_mouse_move(link1.center(), None, Modifiers::default());
    visual.executor().advance_clock(Duration::from_millis(700));
    settle_scheduled(&mut visual);
    assert!(
        visual.debug_bounds("yard-rich-text-link-tooltip").is_some(),
        "hovering link 1 after a >10 000-row wrapped link 0 must display link 1's tooltip (element id collision clobbers tooltip state)"
    );

    // Clicking link 1 must open link 1's URL.
    visual.simulate_mouse_down(link1.center(), MouseButton::Left, Modifiers::default());
    visual.simulate_mouse_up(link1.center(), MouseButton::Left, Modifiers::default());
    settle_scheduled(&mut visual);
    assert_eq!(&*opened.borrow(), &[next_url]);
}

// =========================================================================
// Round 4: Malformed entity/character references parse in linear time
// =========================================================================

#[gpui::test]
fn hostile_malformed_amp_a_references_set_text_within_deadline(cx: &mut TestAppContext) {
    if run_isolated_with_deadline(
        "hostile_malformed_amp_a_references_set_text_within_deadline",
        Duration::from_secs(5),
    ) {
        return;
    }

    let source = format!("{};", "&a".repeat(20_000));
    let mut fixture = HostileFixture::open_text(cx, 480., "");
    fixture.set_text(&source);
    let snap = fixture.snapshot();
    validate_tree_update(&snap, "malformed &a references");
    assert_eq!(fixture.plain_text(), source);
}

#[gpui::test]
fn hostile_malformed_repeated_ampersands_set_text_within_deadline(cx: &mut TestAppContext) {
    if run_isolated_with_deadline(
        "hostile_malformed_repeated_ampersands_set_text_within_deadline",
        Duration::from_secs(5),
    ) {
        return;
    }

    let source = format!("{};", "&".repeat(40_000));
    let mut fixture = HostileFixture::open_text(cx, 480., "");
    fixture.set_text(&source);
    let snap = fixture.snapshot();
    validate_tree_update(&snap, "malformed repeated ampersands");
    assert_eq!(fixture.plain_text(), source);
}

// =========================================================================
// Round 5: Many links parse linearly; 100 KB malformed reference wall-clock
// =========================================================================

#[gpui::test]
fn hostile_many_links_in_one_paragraph_set_text_within_deadline(cx: &mut TestAppContext) {
    if run_isolated_with_deadline(
        "hostile_many_links_in_one_paragraph_set_text_within_deadline",
        Duration::from_secs(60),
    ) {
        return;
    }

    const LINK_COUNT: usize = 128_000;
    let make_many_links = |count: usize| -> (String, String) {
        let source = "[a](u)".repeat(count);
        let expected_plain = "a".repeat(count);
        (source, expected_plain)
    };

    let mut fixture = HostileFixture::open_text(cx, 640., "");

    // Sanity check on 4 adjacent same-URL links first.
    let (small_source, small_expected) = make_many_links(4);
    fixture.set_text(&small_source);
    assert_eq!(
        fixture.plain_text(),
        small_expected,
        "setup: 4 adjacent links must parse into `aaaa`"
    );
    let small_snap = fixture.snapshot();
    let small_links: Vec<LinkSummary<'_>> = small_snap
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::Link)
        .map(|(_, node)| (node.label(), node.url()))
        .collect();
    assert_eq!(
        small_links,
        vec![(Some("a"), Some("u")); 4],
        "setup: 4 adjacent links must stay 4 distinct links"
    );

    let (source, expected_plain) = make_many_links(LINK_COUNT);
    let parses_before = fixture
        .markdown
        .read_with(&fixture.visual, |md, _| md.parses_run());
    let set_start = Instant::now();
    fixture.visual.update(|_, cx| {
        fixture.markdown.update(cx, |md, cx| {
            md.set_text(&source, cx);
        })
    });
    fixture.visual.run_until_parked();
    let set_elapsed = set_start.elapsed();
    assert!(
        fixture
            .markdown
            .read_with(&fixture.visual, |md, _| md.parses_run())
            > parses_before,
        "expected set_text parse to finish before stopping the timer"
    );
    assert!(
        set_elapsed < Duration::from_secs(30),
        "set_text of {LINK_COUNT} links must finish linearly (<30s), took {set_elapsed:?}"
    );
    assert_eq!(
        fixture
            .markdown
            .read_with(&fixture.visual, |md, _| md.text().len()),
        source.len()
    );
    assert_eq!(
        fixture.plain_text(),
        expected_plain,
        "set_text of {LINK_COUNT} links must parse every link in linear time"
    );

    settle_scheduled(&mut fixture.visual);
    let snap = fixture.snapshot();
    let mut link_count = 0usize;
    for (_, node) in &snap.nodes {
        if node.role() == Role::Link {
            assert_eq!(
                node.label(),
                Some("a"),
                "link #{link_count} merged with a neighbour: label={:?}",
                node.label()
            );
            assert_eq!(
                node.url(),
                Some("u"),
                "link #{link_count} has unexpected url={:?}",
                node.url()
            );
            link_count += 1;
        }
    }
    assert_eq!(
        link_count, LINK_COUNT,
        "expected {LINK_COUNT} distinct Role::Link nodes (no neighbouring links merged), got {link_count}"
    );
}

#[gpui::test]
fn hostile_100kb_malformed_reference_line_and_append_within_deadline(cx: &mut TestAppContext) {
    if run_isolated("hostile_100kb_malformed_reference_line_and_append_within_deadline") {
        return;
    }

    let malformed_line = format!("{};", "&a".repeat(50 * 1024));
    let source = format!("{malformed_line}\n\nSeparator paragraph.\n\nTail paragraph start");
    assert!(source.len() >= 100 * 1024);

    let mut fixture = HostileFixture::open_text(cx, 480., &source);
    for chunk in [
        " more words",
        " still growing",
        "\n\nNew trailing paragraph",
    ] {
        fixture.append(chunk);
    }

    let snap = fixture.snapshot();
    validate_tree_update(&snap, "100 KB malformed reference line and append");
    assert_eq!(
        fixture.plain_text(),
        format!(
            "{malformed_line}\n\nSeparator paragraph.\n\nTail paragraph start more words still growing\n\nNew trailing paragraph"
        )
    );
}

// =========================================================================
// Round 13: Twelfth-review finding (item 4)
// Many `[`-prefixed lines inside a single multiline reference-definition
// title must parse in near-linear time on `set_text` (not quadratic over
// candidate lines in the gap) and show no visible text.
// =========================================================================

fn assert_multiline_title_bracket_lines_scale_linearly(
    cx: &mut TestAppContext,
    label: &str,
    build: impl Fn(usize) -> String,
    expected_url: &str,
) {
    const SMALL_N: usize = 1_000;
    const LARGE_N: usize = 8_000;
    const MIN_TRIALS: usize = 3;
    const MAX_TRIALS: usize = 15;
    const RETRY_BUDGET: Duration = Duration::from_secs(20);
    const MAX_RATIO: f64 = 16.0;

    let warmup = build(16);
    let small_doc = build(SMALL_N);
    let large_doc = build(LARGE_N);

    let mut fixture = HostileFixture::open_text(cx, 640., "");
    fixture.set_text(&warmup);

    let time_set_text = |fixture: &mut HostileFixture, doc: &str, verify: bool, tag: &str| {
        let parses_before = fixture
            .markdown
            .read_with(&fixture.visual, |md, _| md.parses_run());
        let start = Instant::now();
        fixture.visual.update(|_, cx| {
            fixture.markdown.update(cx, |md, cx| {
                md.set_text(doc, cx);
            })
        });
        fixture.visual.run_until_parked();
        let elapsed = start.elapsed();
        assert!(
            fixture
                .markdown
                .read_with(&fixture.visual, |md, _| md.parses_run())
                > parses_before,
            "{label} ({tag}): expected set_text parse to finish before stopping the timer"
        );
        if verify {
            assert_eq!(
                fixture.plain_text(),
                "",
                "{label} ({tag}): multiline title definition must show no plain_text"
            );
            settle_scheduled(&mut fixture.visual);
            let snap = fixture.snapshot();
            let (doc_id, validated) = validate_tree_update(&snap, &format!("{label} ({tag})"));
            let doc_node = validated
                .nodes
                .iter()
                .find(|(id, _)| *id == doc_id)
                .map(|(_, node)| node)
                .expect("validated tree must include Document node");
            assert!(
                doc_node.children().is_empty()
                    || (doc_node.children().len() == 1
                        && validated.nodes.iter().any(|(id, node)| {
                            *id == doc_node.children()[0]
                                && node.role() == Role::TextRun
                                && node.value() == Some("")
                                && node.children().is_empty()
                        })),
                "{label} ({tag}): multiline title definition must publish no visible child blocks, got {:?}",
                doc_node.children()
            );
        }
        elapsed
    };

    let measurement = timing::measure_ratio_with_retries(
        label,
        MIN_TRIALS,
        MAX_TRIALS,
        RETRY_BUDGET,
        |trial| {
            let verify = trial == 0;
            if trial % 2 == 0 {
                (
                    time_set_text(&mut fixture, &small_doc, verify, "N=1,000"),
                    time_set_text(&mut fixture, &large_doc, verify, "N=8,000"),
                )
            } else {
                let d_large = time_set_text(&mut fixture, &large_doc, verify, "N=8,000");
                let d_small = time_set_text(&mut fixture, &small_doc, verify, "N=1,000");
                (d_small, d_large)
            }
        },
        |min_small, min_large| {
            let baseline = min_small.max(Duration::from_micros(500));
            min_large.as_secs_f64() / baseline.as_secs_f64() < MAX_RATIO
        },
    );
    let min_small = measurement.min_baseline;
    let min_large = measurement.min_candidate;

    // Confirm the parsed definition actually resolves `[go][r]`.
    fixture.set_text(&small_doc);
    fixture.append("\n\n[go][r]");
    assert_eq!(
        fixture.plain_text(),
        "go",
        "{label}: follow-up `[go][r]` must render only `go`"
    );
    let snap = fixture.snapshot();
    let (_, validated) = validate_tree_update(&snap, &format!("{label} follow-up link"));
    let links: Vec<LinkSummary<'_>> = validated
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::Link)
        .map(|(_, node)| (node.label(), node.url()))
        .collect();
    assert_eq!(
        links,
        vec![(Some("go"), Some(expected_url))],
        "{label}: `[r]` definition with multiline title must resolve `[go][r]`"
    );

    let baseline = min_small.max(Duration::from_micros(500));
    let ratio = min_large.as_secs_f64() / baseline.as_secs_f64();
    assert!(
        ratio < MAX_RATIO,
        "{label}: set_text at N={LARGE_N} took {min_large:?} vs N={SMALL_N} {min_small:?} \
         after {} trials (ratio {ratio:.2}x >= {MAX_RATIO:.1}x for 8x size)",
        measurement.rounds
    );
}

#[gpui::test]
fn hostile_many_ordinary_bracket_lines_in_multiline_title_scales_linearly(cx: &mut TestAppContext) {
    if run_isolated("hostile_many_ordinary_bracket_lines_in_multiline_title_scales_linearly") {
        return;
    }

    assert_multiline_title_bracket_lines_scale_linearly(
        cx,
        "many `[ordinary title line` lines inside one multiline title",
        |n| {
            format!(
                "[r]: u \"title\n{}end\"",
                "[ordinary title line\n".repeat(n)
            )
        },
        "u",
    );
}

#[gpui::test]
fn hostile_many_bare_bracket_lines_in_multiline_title_scales_linearly(cx: &mut TestAppContext) {
    if run_isolated("hostile_many_bare_bracket_lines_in_multiline_title_scales_linearly") {
        return;
    }

    assert_multiline_title_bracket_lines_scale_linearly(
        cx,
        "many `[` lines inside one multiline title",
        |n| format!("[r]: https://x.com \"\n{}\"", "[\n".repeat(n)),
        "https://x.com",
    );
}

// =========================================================================
// #206: quotes and lists nested 40,000 levels deep parse in linear time
// =========================================================================

const DEEP_NESTING_LEVELS: usize = 40_000;
/// The deadline for `set_text` of a document nested 40,000 levels deep.
///
/// `pulldown-cmark` alone parses these documents in a few tens of
/// milliseconds in a debug build (the test measures and prints it), and the
/// view's own work on top of it must stay within a small multiple. Two seconds
/// is over 50 times `pulldown-cmark` alone here and far under the 9.7 s (`>`)
/// and 84.7 s (`- `) of the quadratic loop. On a slow machine the deadline
/// grows with the measured `pulldown-cmark` time, so it stays relative.
const DEEP_NESTING_DEADLINE: Duration = Duration::from_secs(2);
const DEEP_NESTING_PARSER_FACTOR: u32 = 50;
/// The watchdog of the child process: the fixture, `set_text`, retries, and one draw.
const DEEP_NESTING_CHILD_DEADLINE: Duration = Duration::from_secs(30);

/// The time `pulldown-cmark` alone takes for `source`, with the view's options.
fn pulldown_cmark_alone(source: &str) -> Duration {
    use pulldown_cmark::{Options, Parser};
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let start = Instant::now();
    let events = Parser::new_ext(source, options).into_offset_iter().count();
    let elapsed = start.elapsed();
    assert!(
        events >= 2 * DEEP_NESTING_LEVELS,
        "setup: the document must nest {DEEP_NESTING_LEVELS} containers, got {events} events"
    );
    elapsed
}

fn assert_deep_nesting_parses_within_deadline(
    cx: &mut TestAppContext,
    name: &str,
    source: &str,
    expected_plain: &str,
) {
    let mut fixture = HostileFixture::open_text(cx, 480., "");
    let markdown = fixture.markdown.clone();
    let measurement = timing::measure_ratio_with_retries(
        name,
        1,
        5,
        Duration::from_secs(25),
        |_| {
            let parser_alone = pulldown_cmark_alone(source);
            let parses_before = fixture
                .markdown
                .read_with(&fixture.visual, |md, _| md.parses_run());
            let start = Instant::now();
            fixture.visual.update(|_, cx| {
                markdown.update(cx, |md, cx| {
                    md.set_text(source, cx);
                })
            });
            fixture.visual.run_until_parked();
            let elapsed = start.elapsed();
            assert!(
                fixture
                    .markdown
                    .read_with(&fixture.visual, |md, _| md.parses_run())
                    > parses_before,
                "{name}: expected set_text parse to finish before stopping the timer"
            );
            (parser_alone, elapsed)
        },
        |parser_alone, elapsed| {
            let deadline = DEEP_NESTING_DEADLINE.max(parser_alone * DEEP_NESTING_PARSER_FACTOR);
            elapsed <= deadline
        },
    );
    let parser_alone = measurement.min_baseline;
    let elapsed = measurement.min_candidate;
    let deadline = DEEP_NESTING_DEADLINE.max(parser_alone * DEEP_NESTING_PARSER_FACTOR);
    println!(
        "{name}: set_text {elapsed:?}, pulldown-cmark alone {parser_alone:?}, deadline {deadline:?}, rounds {}",
        measurement.rounds
    );
    assert!(
        elapsed <= deadline,
        "{name}: set_text of {DEEP_NESTING_LEVELS} nested levels took {elapsed:?} after {} rounds, \
         over the deadline {deadline:?} (pulldown-cmark alone: {parser_alone:?})",
        measurement.rounds
    );

    settle_scheduled(&mut fixture.visual);
    assert_eq!(
        fixture.plain_text(),
        expected_plain,
        "{name}: nothing is lost"
    );
    let snap = fixture.snapshot();
    let (doc_id, doc) = validate_tree_update(&snap, name);
    assert!(
        max_container_depth(&doc, doc_id) <= 32,
        "{name}: containers nest at most 32 levels deep in what is published"
    );
}

#[gpui::test]
fn hostile_40000_nested_blockquotes_set_text_within_deadline(cx: &mut TestAppContext) {
    if run_isolated_with_deadline(
        "hostile_40000_nested_blockquotes_set_text_within_deadline",
        DEEP_NESTING_CHILD_DEADLINE,
    ) {
        return;
    }
    let source = format!("{}a", ">".repeat(DEEP_NESTING_LEVELS));
    assert_deep_nesting_parses_within_deadline(cx, "40,000 nested quotes", &source, "a");
}

#[gpui::test]
fn hostile_40000_nested_lists_set_text_within_deadline(cx: &mut TestAppContext) {
    if run_isolated_with_deadline(
        "hostile_40000_nested_lists_set_text_within_deadline",
        DEEP_NESTING_CHILD_DEADLINE,
    ) {
        return;
    }
    // The word at the end keeps the line from being a thematic break.
    let source = format!("{}a", "- ".repeat(DEEP_NESTING_LEVELS));
    assert_deep_nesting_parses_within_deadline(cx, "40,000 nested lists", &source, "a");
}

// =========================================================================
// #156 item 2: a code span of 100,000 lines maps in linear time
// =========================================================================

#[gpui::test]
fn hostile_code_span_of_100000_lines_parses_as_fast_as_with_spaces(cx: &mut TestAppContext) {
    if run_isolated_with_deadline(
        "hostile_code_span_of_100000_lines_parses_as_fast_as_with_spaces",
        Duration::from_secs(90),
    ) {
        return;
    }
    const LINES: usize = 100_000;
    const MIN_TRIALS: usize = 3;
    const MAX_TRIALS: usize = 15;
    const RETRY_BUDGET: Duration = Duration::from_secs(30);
    // The same span twice: with a line break after each `a`, and with a space.
    // Both show the same text; only the mapping back to the source differs.
    let with_breaks = format!("`{}b`", "a\n".repeat(LINES));
    let with_spaces = format!("`{}b`", "a ".repeat(LINES));
    let shown = format!("{}b", "a ".repeat(LINES));

    let mut fixture = HostileFixture::open_text(cx, 480., "");
    let markdown = fixture.markdown.clone();
    let mut time_set_text = |source: &str| -> Duration {
        let parses_before = fixture
            .markdown
            .read_with(&fixture.visual, |md, _| md.parses_run());
        let start = Instant::now();
        fixture.visual.update(|_, cx| {
            markdown.update(cx, |md, cx| {
                md.set_text(source, cx);
            })
        });
        fixture.visual.run_until_parked();
        let elapsed = start.elapsed();
        assert!(
            fixture
                .markdown
                .read_with(&fixture.visual, |md, _| md.parses_run())
                > parses_before,
            "expected set_text parse to finish before stopping the timer"
        );
        assert!(fixture.plain_text() == shown, "both spans show `a a … b`");
        elapsed
    };
    let measurement = timing::measure_ratio_with_retries(
        "code span line breaks vs spaces",
        MIN_TRIALS,
        MAX_TRIALS,
        RETRY_BUDGET,
        |trial| {
            if trial % 2 == 0 {
                (time_set_text(&with_spaces), time_set_text(&with_breaks))
            } else {
                let d_breaks = time_set_text(&with_breaks);
                let d_spaces = time_set_text(&with_spaces);
                (d_spaces, d_breaks)
            }
        },
        |spaces, breaks| breaks <= spaces.max(Duration::from_millis(5)) * 4,
    );
    let spaces = measurement.min_baseline;
    let breaks = measurement.min_candidate;
    let limit = spaces.max(Duration::from_millis(5)) * 4;
    println!(
        "code span of {LINES} lines: {breaks:?} with line breaks, {spaces:?} with spaces, {} trials",
        measurement.rounds
    );
    assert!(
        breaks <= limit,
        "a code span of {LINES} lines must parse in linear time: {breaks:?} with line breaks \
         against {spaces:?} with spaces after {} trials (ratio {:.1}x, limit {limit:?})",
        measurement.rounds,
        breaks.as_secs_f64() / spaces.as_secs_f64().max(1e-9),
    );
}
