//! Round-2 acceptance tests for `#86 markdown` incremental append equivalence,
//! selection remapping across completing tail markup, and honest `blocks_laid_out`
//! shaping counts (findings 1–3).

use gpui::{
    AppContext, Bounds, ClipboardItem, Context, DevicePixels, Entity, FocusHandle, Focusable, Font,
    FontId, FontMetrics, FontRun, GlyphId, InteractiveElement, IntoElement, KeyUpEvent, Keystroke,
    LineLayout, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, NoopTextSystem,
    ParentElement, Pixels, PlatformTextSystem, Point, Render, RenderGlyphParams, Result, Size,
    Styled, TestAppContext, TextRenderingMode, VisualTestContext, Window,
    accesskit::{Node, NodeId, Role, TextPosition, TextSelection, Toggled, TreeUpdate},
    div, point, px, size,
};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
};
use yard_ui::{Markdown, bind_rich_text_keys, v_flex};

#[cfg(target_os = "macos")]
const PRIMARY: &str = "cmd";
#[cfg(not(target_os = "macos"))]
const PRIMARY: &str = "ctrl";

type NodeMap<'a> = HashMap<NodeId, &'a Node>;
type LinkList = Vec<(Option<String>, Option<String>)>;
type TextRunEntry = (NodeId, String);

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

struct AppendHost {
    root: FocusHandle,
    markdown: Entity<Markdown>,
    width: Pixels,
}

impl Render for AppendHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .p_4()
            .track_focus(&self.root)
            .child(div().w(self.width).child(self.markdown.clone()))
    }
}

struct AppendFixture {
    visual: VisualTestContext,
    host: Entity<AppendHost>,
    markdown: Entity<Markdown>,
}

impl AppendFixture {
    fn open(cx: &mut TestAppContext, width: f32, text: &str) -> Self {
        let owned = text.to_owned();
        Self::open_with(cx, width, move |window, cx| {
            Markdown::new(owned.as_str(), window, cx).label("Doc")
        })
    }

    fn open_with_noop_link(cx: &mut TestAppContext, width: f32, text: &str) -> Self {
        let owned = text.to_owned();
        Self::open_with(cx, width, move |window, cx| {
            Markdown::new(owned.as_str(), window, cx)
                .label("Doc")
                .on_link(|_, _, _| {})
        })
    }

    fn open_with(
        cx: &mut TestAppContext,
        width: f32,
        build: impl FnOnce(&mut Window, &mut Context<Markdown>) -> Markdown + 'static,
    ) -> Self {
        init_app(cx);
        let window = cx.open_window(size(px(width.max(640.)), px(900.)), move |window, cx| {
            let markdown = cx.new(|cx| build(window, cx));
            AppendHost {
                root: cx.focus_handle(),
                markdown,
                width: px(width),
            }
        });
        let host = window.root(cx).expect("append host root");
        let markdown = host.read_with(cx, |host, _| host.markdown.clone());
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
        }
    }

    fn settle(&mut self) {
        settle_scheduled(&mut self.visual);
    }

    fn set_width(&mut self, width: f32) {
        self.host.update(&mut self.visual, |host, cx| {
            host.width = px(width);
            cx.notify();
        });
        self.settle();
    }

    fn text(&self) -> String {
        self.markdown
            .read_with(&self.visual, |md, _| md.text().to_owned())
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

    fn snapshot(&mut self) -> TreeUpdate {
        self.visual
            .update(|window, cx| yard_ui::debug_production_a11y_snapshot(window, cx))
    }

    fn bounds(&mut self, selector: &str) -> Bounds<Pixels> {
        let key: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.visual
            .debug_bounds(key)
            .unwrap_or_else(|| panic!("expected debug selector `{selector}`"))
    }

    fn maybe_bounds(&mut self, selector: &str) -> Option<Bounds<Pixels>> {
        let key: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.visual.debug_bounds(key)
    }

    fn notify_host(&mut self) {
        self.host.update(&mut self.visual, |_, cx| cx.notify());
        self.settle();
    }

    fn click_at(&mut self, at: Point<Pixels>) {
        self.visual
            .simulate_mouse_move(at, None, Modifiers::default());
        self.visual
            .simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
        self.visual
            .simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
        self.settle();
    }

    fn double_click_at(&mut self, at: Point<Pixels>) {
        self.visual
            .simulate_mouse_move(at, None, Modifiers::default());
        self.visual.simulate_event(MouseDownEvent {
            position: at,
            modifiers: Modifiers::default(),
            button: MouseButton::Left,
            click_count: 2,
            first_mouse: false,
        });
        self.visual.simulate_event(MouseUpEvent {
            position: at,
            modifiers: Modifiers::default(),
            button: MouseButton::Left,
            click_count: 2,
        });
        self.settle();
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
        self.visual
            .write_to_clipboard(ClipboardItem::new_string("__APPEND_SENTINEL__".into()));
        self.key(&format!("{PRIMARY}-c"));
        self.visual
            .read_from_clipboard()
            .and_then(|item| item.text())
            .filter(|text| text != "__APPEND_SENTINEL__")
    }

    fn copy_selected_fast(&mut self, copy_key: &Keystroke) -> Option<String> {
        self.visual
            .write_to_clipboard(ClipboardItem::new_string("__APPEND_SENTINEL__".into()));
        self.visual
            .update(|window, cx| window.dispatch_keystroke(copy_key.clone(), cx));
        self.visual
            .read_from_clipboard()
            .and_then(|item| item.text())
            .filter(|text| text != "__APPEND_SENTINEL__")
    }

    fn set_a11y_selection(&mut self, selection: TextSelection) -> bool {
        let ok = self.set_a11y_selection_immediate(selection);
        self.settle();
        ok
    }

    fn set_a11y_selection_immediate(&mut self, selection: TextSelection) -> bool {
        self.visual.update(|window, cx| {
            self.markdown.update(cx, |md, cx| {
                md.set_a11y_selection_by_id(selection, window, cx)
            })
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct A11yShape {
    role: Role,
    label: Option<String>,
    value: Option<String>,
    url: Option<String>,
    level: Option<usize>,
    toggled: Option<Toggled>,
    read_only: bool,
    position_in_set: Option<usize>,
    size_of_set: Option<usize>,
    row_count: Option<usize>,
    column_count: Option<usize>,
    row_index: Option<usize>,
    column_index: Option<usize>,
    children: Vec<A11yShape>,
}

impl A11yShape {
    fn collect_links(&self, out: &mut LinkList) {
        if self.role == Role::Link {
            out.push((self.label.clone(), self.url.clone()));
        }
        for child in &self.children {
            child.collect_links(out);
        }
    }
}

fn build_shape(
    map: &NodeMap<'_>,
    id: NodeId,
    visited: &mut HashSet<NodeId>,
    context: &str,
) -> A11yShape {
    assert!(
        visited.insert(id),
        "{context}: cycle or duplicate parent at {id:?}"
    );
    let node = *map
        .get(&id)
        .unwrap_or_else(|| panic!("{context}: missing node {id:?}"));
    let children = node
        .children()
        .iter()
        .map(|&child| build_shape(map, child, visited, context))
        .collect();
    A11yShape {
        role: node.role(),
        label: node.label().map(ToOwned::to_owned),
        value: node.value().map(ToOwned::to_owned),
        url: node.url().map(ToOwned::to_owned),
        level: node.level(),
        toggled: node.toggled(),
        read_only: node.is_read_only(),
        position_in_set: node.position_in_set(),
        size_of_set: node.size_of_set(),
        row_count: node.row_count(),
        column_count: node.column_count(),
        row_index: node.row_index(),
        column_index: node.column_index(),
        children,
    }
}

#[derive(Debug, PartialEq, Eq)]
struct ViewSnapshot {
    text: String,
    plain_text: String,
    links: LinkList,
    a11y: A11yShape,
}

fn capture_snapshot(fixture: &mut AppendFixture, context: &str) -> ViewSnapshot {
    let update = fixture.snapshot();
    assert!(
        !update.nodes.is_empty(),
        "{context}: recorded TreeUpdate must not be empty"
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
    let mut visited = HashSet::new();
    let a11y = build_shape(&map, docs[0], &mut visited, context);
    let mut links = Vec::new();
    a11y.collect_links(&mut links);
    ViewSnapshot {
        text: fixture.text(),
        plain_text: fixture.plain_text(),
        links,
        a11y,
    }
}

fn assert_all_char_splits_match_set_text(fixture: &mut AppendFixture, name: &str, source: &str) {
    fixture.set_text(source);
    let expected = capture_snapshot(fixture, &format!("{name}: set_text"));

    for (split, _) in source.char_indices().skip(1) {
        let prefix = &source[..split];
        let suffix = &source[split..];
        fixture.set_text("");
        fixture.append(prefix);
        fixture.append(suffix);
        let ctx = format!("{name}: split at byte {split} ({prefix:?} + {suffix:?})");
        let actual = capture_snapshot(fixture, &ctx);
        assert_eq!(actual.text, expected.text, "{ctx}: text() mismatch");
        assert_eq!(
            actual.plain_text, expected.plain_text,
            "{ctx}: plain_text() mismatch"
        );
        assert_eq!(
            actual.links, expected.links,
            "{ctx}: links (count/URLs) mismatch"
        );
        assert_eq!(
            actual.a11y, expected.a11y,
            "{ctx}: accessibility tree mismatch"
        );
    }
}

fn assert_chunks_match_set_text(fixture: &mut AppendFixture, name: &str, chunks: &[&str]) {
    let source: String = chunks.concat();
    fixture.set_text(&source);
    let expected = capture_snapshot(fixture, &format!("{name}: set_text"));

    fixture.set_text("");
    for chunk in chunks {
        fixture.append(chunk);
    }
    let ctx = format!("{name}: chunks {chunks:?}");
    let actual = capture_snapshot(fixture, &ctx);
    assert_eq!(actual.text, expected.text, "{ctx}: text() mismatch");
    assert_eq!(
        actual.plain_text, expected.plain_text,
        "{ctx}: plain_text() mismatch"
    );
    assert_eq!(
        actual.links, expected.links,
        "{ctx}: links (count/URLs) mismatch"
    );
    assert_eq!(
        actual.a11y, expected.a11y,
        "{ctx}: accessibility tree mismatch"
    );
}

// =========================================================================
// Finding 1: Append equals set_text across every char boundary + CRLF splits
// =========================================================================

#[gpui::test]
fn append_indented_code_and_indented_fences_match_set_text(cx: &mut TestAppContext) {
    let mut fixture = AppendFixture::open(cx, 480., "");
    let corpus = [
        ("indented_code_spaces", "Para\n\n    code1\n    code2\n"),
        ("indented_code_tabs", "Para\n\n\tcode1\n\tcode2\n"),
        ("indented_fence_1", "Para\n\n ```rust\n let a = 1;\n ```\n"),
        (
            "indented_fence_2",
            "Para\n\n  ```rust\n  let b = 2;\n  ```\n",
        ),
        (
            "indented_fence_3",
            "Para\n\n   ```rust\n   let c = 3;\n   ```\n",
        ),
    ];
    for (name, source) in corpus {
        assert_all_char_splits_match_set_text(&mut fixture, name, source);
    }
}

#[gpui::test]
fn append_tables_and_setext_underlines_match_set_text(cx: &mut TestAppContext) {
    let mut fixture = AppendFixture::open(cx, 480., "");
    let corpus = [
        ("table_split_row", "prefix\n\n|a|b|\n|-|-|\n|c|d|\n"),
        (
            "table_delimiter_arrives_later",
            "prefix\n\n|h1|h2|\n|---|---|\n|v1|v2|\n",
        ),
        ("setext_h1_next_chunk", "prefix\n\nHeading text\n===\n"),
        ("setext_h2_next_chunk", "prefix\n\nSubheading\n---\n"),
    ];
    for (name, source) in corpus {
        assert_all_char_splits_match_set_text(&mut fixture, name, source);
    }
}

#[gpui::test]
fn append_lazy_quote_and_loose_list_match_set_text(cx: &mut TestAppContext) {
    let mut fixture = AppendFixture::open(cx, 480., "");
    let corpus = [
        (
            "lazy_quote_continuation",
            "prefix\n\n> quoted line\nlazy continuation\n",
        ),
        (
            "loose_list_after_blank_line",
            "prefix\n\n- item one\n\n- item two\n",
        ),
        (
            "loose_list_second_paragraph",
            "prefix\n\n- item one\n\n  second para\n",
        ),
    ];
    for (name, source) in corpus {
        assert_all_char_splits_match_set_text(&mut fixture, name, source);
    }
}

#[gpui::test]
fn append_reference_definitions_in_containers_multiline_and_case_folded_match_set_text(
    cx: &mut TestAppContext,
) {
    let mut fixture = AppendFixture::open(cx, 480., "");
    let corpus = [
        (
            "ref_def_inside_quote",
            "[id]\n\ntail\n\n> [id]: https://example.com\n",
        ),
        (
            "ref_def_inside_list_item",
            "[id]\n\ntail\n\n- [id]: https://example.com\n",
        ),
        (
            "multiline_label_definition",
            "[foo bar]\n\ntail\n\n[foo\nbar]: https://example.com/multi\n",
        ),
        (
            "case_folded_label_in_tail",
            "[STRASSE]\n\ntail\n\n[straße]: https://example.com/ss\n",
        ),
        (
            "case_folded_label_from_frozen_prefix",
            "[STRASSE]: https://example.com/ss\n\nmiddle\n\n[straße]\n",
        ),
    ];
    for (name, source) in corpus {
        assert_all_char_splits_match_set_text(&mut fixture, name, source);
    }
}

#[gpui::test]
fn append_crlf_and_multibyte_splits_match_set_text(cx: &mut TestAppContext) {
    let mut fixture = AppendFixture::open(cx, 480., "");
    let corpus = [
        (
            "crlf_blocks_and_code",
            "Para one\r\n\r\nPara two\r\n\r\n- a\r\n- b\r\n\r\n```\r\ncode1\r\ncode2\r\n```\r\n",
        ),
        ("crlf_table", "prefix\r\n\r\n|a|b|\r\n|-|-|\r\n|c|d|\r\n"),
        (
            "multibyte_and_graphemes",
            "Intro\n\nCafé e\u{0301} 👩‍💻 — 日本語 [link](https://example.com/é)\n\n    é_code\n",
        ),
    ];
    for (name, source) in corpus {
        assert_all_char_splits_match_set_text(&mut fixture, name, source);
    }

    // Explicit multi-chunk splits right inside CRLF sequences and multi-scalar graphemes.
    assert_chunks_match_set_text(
        &mut fixture,
        "multi_crlf_splits",
        &[
            "Para one\r",
            "\n\r",
            "\nPara two\r",
            "\n\r",
            "\n```\r",
            "\ncode1\r",
            "\ncode2\r",
            "\n```\r",
            "\n",
        ],
    );
    assert_chunks_match_set_text(
        &mut fixture,
        "multi_crlf_table_splits",
        &[
            "prefix\r",
            "\n\r",
            "\n|a|b|\r",
            "\n|-|-|\r",
            "\n|",
            "c|d|\r",
            "\n",
        ],
    );
    assert_chunks_match_set_text(
        &mut fixture,
        "multi_grapheme_splits",
        &["Intro\n\nCafe", "\u{0301} 👩", "\u{200d}", "💻 end"],
    );
}

// =========================================================================
// Finding 2: Selection stays on the same source text when tail markup completes
// =========================================================================

#[gpui::test]
fn selection_survives_completing_emphasis(cx: &mut TestAppContext) {
    let mut fixture = AppendFixture::open(cx, 480., "**word");
    let b0 = fixture.bounds("markdown-block-0");
    // In NoopTextSystem (14px * 0.6 = 8.4px/char), `**` is 16.8px wide; `word` starts at 16.8px.
    fixture.double_click_at(point(b0.left() + px(28.), b0.center().y));
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some("word"),
        "setup: double-click must select `word` in `**word`"
    );

    fixture.append("**");
    assert_eq!(fixture.plain_text(), "word");
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some("word"),
        "closing `**` must keep `word` selected instead of clamping"
    );
}

#[gpui::test]
fn selection_survives_completing_link(cx: &mut TestAppContext) {
    let mut fixture = AppendFixture::open(cx, 480., "[a](");
    let b0 = fixture.bounds("markdown-block-0");
    // `[` is 8.4px wide; `a` spans 8.4..16.8px.
    fixture.double_click_at(point(b0.left() + px(12.), b0.center().y));
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some("a"),
        "setup: double-click must select `a` in `[a](`"
    );

    fixture.append("https://x.y)");
    assert_eq!(fixture.plain_text(), "a");
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some("a"),
        "completing link `[a](https://x.y)` must keep `a` selected"
    );
}

#[gpui::test]
fn selection_survives_completing_table_delimiter(cx: &mut TestAppContext) {
    for (target_word, offset_px) in [("Head", 28.0_f32), ("Role", 88.0_f32)] {
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open(&mut app, 480., "| Head | Role |\n| ---");
        let b0 = fixture.bounds("markdown-block-0");
        // `| Head | Role |`: `| ` = 16.8px, `Head` = 16.8..50.4px, ` | ` = 50.4..75.6px, `Role` = 75.6..109.2px.
        fixture.double_click_at(point(b0.left() + px(offset_px), b0.top() + px(8.)));
        assert_eq!(
            fixture.copy_selected().as_deref(),
            Some(target_word),
            "setup: double-click must select {target_word:?} before delimiter completes"
        );

        fixture.append(" | --- |\n");
        assert_eq!(fixture.plain_text(), "Head\tRole");
        assert_eq!(
            fixture.copy_selected().as_deref(),
            Some(target_word),
            "completing table delimiter must keep {target_word:?} selected"
        );
    }
}

// =========================================================================
// Finding 3: Honest blocks_laid_out counter (real shaping)
// =========================================================================

#[gpui::test]
fn blocks_laid_out_counts_real_shaping_on_append_and_width_change(cx: &mut TestAppContext) {
    let doc = (0..100)
        .map(|i| {
            format!("Paragraph {i:03} with enough text to wrap differently when the width changes.")
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    let mut fixture = AppendFixture::open(cx, 480., &doc);

    let initial = fixture.blocks_laid_out();
    assert!(
        initial >= 100,
        "initial draw of 100-block document must shape at least 100 blocks, got {initial}"
    );

    // 1. Appending to the tail of a 100-block document increases blocks_laid_out by a small constant.
    let before_tail = fixture.blocks_laid_out();
    fixture.append(" trailing words");
    let tail_delta = fixture.blocks_laid_out() - before_tail;
    assert!(
        (1..=4).contains(&tail_delta),
        "appending to a 100-block document must shape only a small constant number of blocks, got delta={tail_delta}"
    );

    let before_new_block = fixture.blocks_laid_out();
    fixture.append("\n\nParagraph 100 appended as a new block.");
    let new_block_delta = fixture.blocks_laid_out() - before_new_block;
    assert!(
        (1..=4).contains(&new_block_delta),
        "appending one new block to a 100-block document must shape only a small constant, got delta={new_block_delta}"
    );

    // 2. Changing the view's width re-shapes every block with text (101 blocks now).
    let before_resize_1 = fixture.blocks_laid_out();
    fixture.set_width(220.);
    let resize_1_delta = fixture.blocks_laid_out() - before_resize_1;
    assert!(
        resize_1_delta >= 101,
        "changing view width on 101 text blocks must increase blocks_laid_out by >= 101, got {resize_1_delta}"
    );

    // A second distinct width also re-shapes every block with text.
    let before_resize_2 = fixture.blocks_laid_out();
    fixture.set_width(310.);
    let resize_2_delta = fixture.blocks_laid_out() - before_resize_2;
    assert!(
        resize_2_delta >= 101,
        "changing view width again on 101 text blocks must increase blocks_laid_out by >= 101, got {resize_2_delta}"
    );
}

// =========================================================================
// Round 3: Substitutions, invalidated ref defs, image references, table shaping
// =========================================================================

#[gpui::test]
fn selection_through_entity_substitution_eacute_becomes_accented_e(cx: &mut TestAppContext) {
    let mut fixture = AppendFixture::open(cx, 480., "&eacute");
    let b0 = fixture.bounds("markdown-block-0");
    // `&` is 8.4px wide; `eacute` starts at 8.4px.
    fixture.double_click_at(point(b0.left() + px(24.), b0.center().y));
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some("eacute"),
        "setup: double-click must select `eacute` in `&eacute`"
    );

    fixture.append(";");
    assert_eq!(fixture.plain_text(), "é");
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some("é"),
        "appending `;` to `&eacute` with `eacute` selected must leave a valid selection copying `é`"
    );
}

#[gpui::test]
fn selection_after_multibyte_char_survives_completing_emphasis(cx: &mut TestAppContext) {
    // 1. Selecting `word` in `é**word` then appending `**` keeps `word` selected without panic.
    {
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open(&mut app, 480., "é**word");
        let b0 = fixture.bounds("markdown-block-0");
        // `é**` is 3 chars (25.2px); `word` starts at 25.2px.
        fixture.double_click_at(point(b0.left() + px(38.), b0.center().y));
        assert_eq!(
            fixture.copy_selected().as_deref(),
            Some("word"),
            "setup: double-click must select `word` in `é**word`"
        );

        fixture.append("**");
        assert_eq!(fixture.plain_text(), "éword");
        assert_eq!(
            fixture.copy_selected().as_deref(),
            Some("word"),
            "completing `**` in `é**word**` must keep `word` selected without panicking"
        );
    }

    // 2. Selecting `**word` (anchor right after multi-byte `é`) then appending `**` must not land
    //    inside `é`'s continuation byte or panic on Copy.
    {
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open(&mut app, 480., "é**word");
        let b0 = fixture.bounds("markdown-block-0");
        // Place caret between `é` and `*` (after 1 char = 8.4px), then select through `**word`.
        fixture.click_at(point(b0.left() + px(8.4), b0.center().y));
        for _ in 0..6 {
            fixture.key("shift-right");
        }
        assert_eq!(
            fixture.copy_selected().as_deref(),
            Some("**word"),
            "setup: must select `**word` starting right after `é`"
        );

        fixture.append("**");
        assert_eq!(fixture.plain_text(), "éword");
        assert_eq!(
            fixture.copy_selected().as_deref(),
            Some("word"),
            "disappearing `**` right after `é` must leave `word` selected on valid UTF-8 boundaries"
        );
    }
}

#[gpui::test]
fn collapsed_caret_after_multibyte_char_survives_completing_link(cx: &mut TestAppContext) {
    let mut fixture = AppendFixture::open(cx, 480., "é[a](");
    let b0 = fixture.bounds("markdown-block-0");
    let between_e_and_bracket = point(b0.left() + px(8.4), b0.center().y);

    // Confirm this click point sits right between `é` and `[`.
    fixture.click_at(between_e_and_bracket);
    fixture.key("shift-right");
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some("["),
        "setup: click at 8.4px must land right between `é` and `[`"
    );

    // Collapse the caret at that exact point before appending.
    fixture.click_at(between_e_and_bracket);
    assert_eq!(
        fixture.copy_selected(),
        None,
        "setup: caret must be collapsed"
    );

    fixture.append("https://x.y)");
    assert_eq!(fixture.plain_text(), "éa");
    assert_eq!(
        fixture.copy_selected(),
        None,
        "collapsed caret after completing link must remain empty and not panic"
    );

    // Extending one character right from the collapsed caret must stay on valid UTF-8 boundaries
    // and select `a` without panicking.
    fixture.key("shift-right");
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some("a"),
        "collapsed caret between `é` and `[` must stay on the char boundary before `a`"
    );
}

#[gpui::test]
fn selection_after_unicode_line_separator_survives_completing_emphasis(cx: &mut TestAppContext) {
    let mut fixture = AppendFixture::open(cx, 480., "a\u{2028}b **word");
    assert_eq!(fixture.plain_text(), "a\nb **word");

    let b0 = fixture.bounds("markdown-block-0");
    // Row 0 is `a`, row 1 is `b **word` (`b **` = 42px, `word` starts at 42px).
    fixture.double_click_at(point(b0.left() + px(54.), b0.bottom() - px(6.)));
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some("word"),
        "setup: double-click must select `word` after U+2028"
    );

    fixture.append("**");
    assert_eq!(fixture.plain_text(), "a\nb word");
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some("word"),
        "selection after U+2028 must stay on `word` when `**` closes"
    );
}

#[gpui::test]
fn selection_after_crlf_before_markup_survives_completing_emphasis(cx: &mut TestAppContext) {
    // 1. Plain CRLF line break before `**word` + `**`.
    {
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open(&mut app, 480., "a\r\nb **word");
        let b0 = fixture.bounds("markdown-block-0");
        // SoftBreak turns `\r\n` into a single space: `a b **word` (`a b **` = 58.8px).
        fixture.double_click_at(point(b0.left() + px(70.), b0.center().y));
        assert_eq!(
            fixture.copy_selected().as_deref(),
            Some("word"),
            "setup: double-click must select `word` in `a\\r\\nb **word`"
        );

        fixture.append("**");
        assert_eq!(fixture.plain_text(), "a b word");
        assert_eq!(
            fixture.copy_selected().as_deref(),
            Some("word"),
            "selection after CRLF soft break must stay on `word` when `**` closes"
        );
    }

    // 2. CRLF inside an inline HTML tag before `**word` + `**` (normalized by RichText::span).
    {
        let mut app = cx.new_app();
        let mut fixture =
            AppendFixture::open(&mut app, 480., "<span a=\"1\"\r\nb=\"2\">x</span> **word");
        assert_eq!(
            fixture.plain_text(),
            "<span a=\"1\"\nb=\"2\">x</span> **word"
        );
        let b0 = fixture.bounds("markdown-block-0");
        // Row 0 is `<span a="1"`, row 1 is `b="2">x</span> **word` (`b="2">x</span> **` = 18 chars = 151.2px).
        fixture.double_click_at(point(b0.left() + px(164.), b0.bottom() - px(6.)));
        assert_eq!(
            fixture.copy_selected().as_deref(),
            Some("word"),
            "setup: double-click must select `word` after inline CRLF"
        );

        fixture.append("**");
        assert_eq!(fixture.plain_text(), "<span a=\"1\"\nb=\"2\">x</span> word");
        assert_eq!(
            fixture.copy_selected().as_deref(),
            Some("word"),
            "selection after CRLF normalized inside inline HTML must stay on `word` when `**` closes"
        );
    }

    // 3. CRLF hard break (`a  \r\nb **word`) before `**word` + `**`.
    {
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open(&mut app, 480., "a  \r\nb **word");
        assert_eq!(fixture.plain_text(), "a\nb **word");
        let b0 = fixture.bounds("markdown-block-0");
        fixture.double_click_at(point(b0.left() + px(54.), b0.bottom() - px(6.)));
        assert_eq!(
            fixture.copy_selected().as_deref(),
            Some("word"),
            "setup: double-click must select `word` after CRLF hard break"
        );

        fixture.append("**");
        assert_eq!(fixture.plain_text(), "a\nb word");
        assert_eq!(
            fixture.copy_selected().as_deref(),
            Some("word"),
            "selection after CRLF hard break must stay on `word` when `**` closes"
        );
    }
}

#[gpui::test]
fn append_invalidated_reference_definition_matches_set_text_with_no_stale_link(
    cx: &mut TestAppContext,
) {
    let mut fixture = AppendFixture::open(cx, 480., "");
    type Case = (
        &'static str,
        &'static [&'static str],
        &'static [(&'static str, &'static str)],
    );
    let cases: [Case; 4] = [
        (
            "invalidated_ref_1_block_prefix",
            &["[a]\n\n[a]: h", "ttps://x.com extra\n"],
            &[("https://x.com", "https://x.com")],
        ),
        (
            "invalidated_ref_3_block_prefix",
            &["[a]\n\nmid1\n\nmid2\n\n[a]: h", "ttps://x.com extra\n"],
            &[("https://x.com", "https://x.com")],
        ),
        (
            "invalidated_ref_3_chunks_1_block_prefix",
            &["[id]\n\n[id]: /a", " invalid extra", "\n"],
            &[],
        ),
        (
            "invalidated_ref_3_chunks_3_block_prefix",
            &["[id]\n\nmid1\n\nmid2\n\n[id]: /a", " invalid extra", "\n"],
            &[],
        ),
    ];

    for (name, chunks, expected_links) in cases {
        assert_chunks_match_set_text(&mut fixture, name, chunks);
        let snap = capture_snapshot(&mut fixture, name);
        assert!(
            snap.links.iter().all(|(text, url)| {
                !matches!(text.as_deref(), Some("a" | "id")) && url.as_deref() != Some("/a")
            }),
            "{name}: invalidated reference definition must leave no stale link, got {:?}",
            snap.links
        );
        let expected: LinkList = expected_links
            .iter()
            .map(|&(text, url)| (Some(text.to_owned()), Some(url.to_owned())))
            .collect();
        assert_eq!(
            snap.links, expected,
            "{name}: expected only linkified bare URLs (if any) after reference invalidation"
        );
    }
}

#[gpui::test]
fn append_image_reference_redefinition_keeps_first_definition(cx: &mut TestAppContext) {
    let mut fixture = AppendFixture::open(cx, 480., "");
    let chunks = ["[img]: u1\n\np1\n\np2\n\n", "[img]: u2\n\n![alt][img]"];
    assert_chunks_match_set_text(&mut fixture, "image_ref_redefinition", &chunks);

    let snap = capture_snapshot(&mut fixture, "image_ref_redefinition_links");
    assert_eq!(
        snap.links,
        vec![(Some("alt".to_owned()), Some("u1".to_owned()))],
        "first image reference definition `u1` must win over later redefinition `u2`"
    );

    let full = chunks.concat();
    assert_all_char_splits_match_set_text(&mut fixture, "image_ref_redefinition_all_splits", &full);
}

#[gpui::test]
fn adjacent_images_and_link_plus_image_with_same_url_publish_two_separate_links(
    cx: &mut TestAppContext,
) {
    let mut fixture = AppendFixture::open(cx, 480., "");
    let cases = [
        ("adjacent_images_same_url", "![a](u)![b](u)"),
        ("link_then_image_same_url", "[a](u)![b](u)"),
    ];
    for (name, source) in cases {
        assert_all_char_splits_match_set_text(&mut fixture, name, source);
        let snap = capture_snapshot(&mut fixture, name);
        assert_eq!(
            snap.links,
            vec![
                (Some("a".to_owned()), Some("u".to_owned())),
                (Some("b".to_owned()), Some("u".to_owned())),
            ],
            "{name}: must publish two separate Role::Link nodes"
        );
        assert!(
            fixture.maybe_bounds("markdown-link-0").is_some()
                && fixture.maybe_bounds("markdown-link-1").is_some()
                && fixture.maybe_bounds("markdown-link-2").is_none(),
            "{name}: must draw exactly two link targets (markdown-link-0 and markdown-link-1)"
        );
    }
}

#[derive(Default)]
struct LineCountRecorder {
    lines: Mutex<Vec<String>>,
}

impl LineCountRecorder {
    fn clear(&self) {
        self.lines.lock().unwrap().clear();
    }

    fn snapshot(&self) -> Vec<String> {
        self.lines.lock().unwrap().clone()
    }
}

impl PlatformTextSystem for LineCountRecorder {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> Result<()> {
        NoopTextSystem.add_fonts(fonts)
    }

    fn all_font_names(&self) -> Vec<String> {
        vec!["IBM Plex Sans".into(), "Lilex".into()]
    }

    fn font_id(&self, font: &Font) -> Result<FontId> {
        NoopTextSystem.font_id(font)
    }

    fn font_metrics(&self, font: FontId) -> FontMetrics {
        NoopTextSystem.font_metrics(font)
    }

    fn typographic_bounds(&self, font: FontId, glyph: GlyphId) -> Result<Bounds<f32>> {
        NoopTextSystem.typographic_bounds(font, glyph)
    }

    fn advance(&self, font: FontId, glyph: GlyphId) -> Result<Size<f32>> {
        NoopTextSystem.advance(font, glyph)
    }

    fn glyph_for_char(&self, font: FontId, ch: char) -> Option<GlyphId> {
        NoopTextSystem.glyph_for_char(font, ch)
    }

    fn glyph_raster_bounds(&self, params: &RenderGlyphParams) -> Result<Bounds<DevicePixels>> {
        NoopTextSystem.glyph_raster_bounds(params)
    }

    fn rasterize_glyph(
        &self,
        params: &RenderGlyphParams,
        bounds: Bounds<DevicePixels>,
    ) -> Result<(Size<DevicePixels>, Vec<u8>)> {
        NoopTextSystem.rasterize_glyph(params, bounds)
    }

    fn layout_line(&self, text: &str, font_size: Pixels, runs: &[FontRun]) -> LineLayout {
        self.lines.lock().unwrap().push(text.to_owned());
        NoopTextSystem.layout_line(text, font_size, runs)
    }

    fn recommended_rendering_mode(&self, font: FontId, size: Pixels) -> TextRenderingMode {
        NoopTextSystem.recommended_rendering_mode(font, size)
    }
}

#[gpui::test]
fn table_cells_shape_at_most_twice_on_first_draw_and_frozen_cells_do_not_reshape(
    cx: &mut TestAppContext,
) {
    let recorder = Arc::new(LineCountRecorder::default());
    let mut app =
        TestAppContext::build_with_text_system(cx.dispatcher.clone(), None, recorder.clone());

    let table_cells = [
        "WideHeaderColZero",
        "H1",
        "WrappingColHeader",
        "s0",
        "MediumBodyValue",
        "A longer wrapping table cell that exceeds its bounded column width and wraps onto multiple lines",
        "t0",
        "v1",
        "short_last",
    ];
    let doc = format!(
        "| {} | {} | {} |\n| --- | --- | --- |\n| {} | {} | {} |\n| {} | {} | {} |\n\nTrailing frozen tail",
        table_cells[0],
        table_cells[1],
        table_cells[2],
        table_cells[3],
        table_cells[4],
        table_cells[5],
        table_cells[6],
        table_cells[7],
        table_cells[8],
    );

    let mut fixture = AppendFixture::open(&mut app, 480., &doc);
    let initial_laid_out = fixture.blocks_laid_out();
    let initial_lines = recorder.snapshot();

    // 9 table cells (at most 2 shapes each: natural width + final width) + 1 trailing paragraph (<= 2).
    for cell_text in table_cells {
        let count = initial_lines
            .iter()
            .filter(|line| line.as_str() == cell_text)
            .count();
        assert!(
            (1..=2).contains(&count),
            "table cell {cell_text:?} must shape at most twice on first draw (natural + final width), shaped {count} times (total blocks_laid_out={initial_laid_out})"
        );
    }
    assert!(
        initial_laid_out <= table_cells.len() * 2 + 2,
        "first draw of 9-cell table + 1 paragraph must shape at most 20 times, got {initial_laid_out}"
    );

    // Later frame with nothing changed: zero frozen table cell reshapes.
    recorder.clear();
    let before_redraw = fixture.blocks_laid_out();
    fixture.notify_host();
    assert_eq!(
        fixture.blocks_laid_out(),
        before_redraw,
        "later frame with nothing changed must not reshape frozen table cells"
    );
    let redraw_lines = recorder.snapshot();
    for cell_text in table_cells {
        assert!(
            !redraw_lines.iter().any(|line| line.as_str() == cell_text),
            "frozen table cell {cell_text:?} reshaped on unchanged redraw"
        );
    }

    // Appending to the trailing paragraph after the frozen table: zero frozen table cell reshapes.
    recorder.clear();
    let before_append = fixture.blocks_laid_out();
    fixture.append(" growing");
    let append_delta = fixture.blocks_laid_out() - before_append;
    assert!(
        append_delta <= 2,
        "appending to trailing paragraph must not reshape the frozen table (delta={append_delta})"
    );
    let append_lines = recorder.snapshot();
    for cell_text in table_cells {
        assert!(
            !append_lines.iter().any(|line| line.as_str() == cell_text),
            "frozen table cell {cell_text:?} reshaped when appending to a later paragraph"
        );
    }
}

// =========================================================================
// Round 4: Multi-code-point entities, bare `&` before entity, reappearing
//          reference brackets, and bare `\r` line endings
// =========================================================================

#[gpui::test]
fn selection_through_multi_codepoint_entity_not_equal_tilde_forwards_and_backwards(
    cx: &mut TestAppContext,
) {
    // 1. Forwards selection of all of `&NotEqualTilde`, then append `;` -> copies `≂̸` (U+2242 U+0338).
    {
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open(&mut app, 480., "&NotEqualTilde");
        let b0 = fixture.bounds("markdown-block-0");
        fixture.click_at(point(b0.left() + px(1.), b0.center().y));
        for _ in 0.."&NotEqualTilde".len() {
            fixture.key("shift-right");
        }
        assert_eq!(
            fixture.copy_selected().as_deref(),
            Some("&NotEqualTilde"),
            "setup: forwards selection must select all of `&NotEqualTilde`"
        );

        fixture.append(";");
        assert_eq!(fixture.plain_text(), "\u{2242}\u{0338}");
        assert_eq!(
            fixture.copy_selected().as_deref(),
            Some("\u{2242}\u{0338}"),
            "forwards selection of `&NotEqualTilde` + `;` must copy full `≂̸` (U+2242 U+0338)"
        );
    }

    // 2. Backwards selection of all of `&NotEqualTilde`, then append `;` -> copies `≂̸` (U+2242 U+0338).
    {
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open(&mut app, 480., "&NotEqualTilde");
        let b0 = fixture.bounds("markdown-block-0");
        fixture.click_at(point(b0.right() - px(1.), b0.center().y));
        for _ in 0.."&NotEqualTilde".len() {
            fixture.key("shift-left");
        }
        assert_eq!(
            fixture.copy_selected().as_deref(),
            Some("&NotEqualTilde"),
            "setup: backwards selection must select all of `&NotEqualTilde`"
        );

        fixture.append(";");
        assert_eq!(fixture.plain_text(), "\u{2242}\u{0338}");
        assert_eq!(
            fixture.copy_selected().as_deref(),
            Some("\u{2242}\u{0338}"),
            "backwards selection of `&NotEqualTilde` + `;` must copy full `≂̸` (U+2242 U+0338)"
        );
    }
}

#[gpui::test]
fn selection_through_multi_codepoint_entity_fjlig_forwards_and_backwards(cx: &mut TestAppContext) {
    // 1. Forwards selection of all of `&fjlig`, then append `;` -> copies `fj`, not `f`.
    {
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open(&mut app, 480., "&fjlig");
        let b0 = fixture.bounds("markdown-block-0");
        fixture.click_at(point(b0.left() + px(1.), b0.center().y));
        for _ in 0.."&fjlig".len() {
            fixture.key("shift-right");
        }
        assert_eq!(
            fixture.copy_selected().as_deref(),
            Some("&fjlig"),
            "setup: forwards selection must select all of `&fjlig`"
        );

        fixture.append(";");
        assert_eq!(fixture.plain_text(), "fj");
        assert_eq!(
            fixture.copy_selected().as_deref(),
            Some("fj"),
            "forwards selection of `&fjlig` + `;` must copy `fj`, not `f`"
        );
    }

    // 2. Backwards selection of all of `&fjlig`, then append `;` -> copies `fj`, not `f`.
    {
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open(&mut app, 480., "&fjlig");
        let b0 = fixture.bounds("markdown-block-0");
        fixture.click_at(point(b0.right() - px(1.), b0.center().y));
        for _ in 0.."&fjlig".len() {
            fixture.key("shift-left");
        }
        assert_eq!(
            fixture.copy_selected().as_deref(),
            Some("&fjlig"),
            "setup: backwards selection must select all of `&fjlig`"
        );

        fixture.append(";");
        assert_eq!(fixture.plain_text(), "fj");
        assert_eq!(
            fixture.copy_selected().as_deref(),
            Some("fj"),
            "backwards selection of `&fjlig` + `;` must copy `fj`, not `f`"
        );
    }
}

#[gpui::test]
fn collapsed_caret_after_multi_codepoint_entity_lands_at_end_on_char_boundary(
    cx: &mut TestAppContext,
) {
    let mut fixture = AppendFixture::open(cx, 480., "&NotEqualTilde");
    let b0 = fixture.bounds("markdown-block-0");
    let after_entity = point(b0.right() - px(1.), b0.center().y);

    // Confirm this click lands right after `&NotEqualTilde`.
    fixture.click_at(after_entity);
    fixture.key("shift-left");
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some("e"),
        "setup: click at right edge must land right after `&NotEqualTilde`"
    );

    // Collapse the caret right after `&NotEqualTilde` before appending `;`.
    fixture.click_at(after_entity);
    assert_eq!(
        fixture.copy_selected(),
        None,
        "setup: caret must be collapsed before appending `;`"
    );

    fixture.append(";");
    assert_eq!(fixture.plain_text(), "\u{2242}\u{0338}");
    assert_eq!(
        fixture.copy_selected(),
        None,
        "collapsed caret must stay collapsed after completing `&NotEqualTilde;`"
    );

    // Published AccessKit text_selection must sit collapsed at the end of the `≂̸` TextRun.
    let snap = fixture.snapshot();
    let map: NodeMap<'_> = snap.nodes.iter().map(|(id, node)| (*id, node)).collect();
    let doc = snap
        .nodes
        .iter()
        .find_map(|(_, node)| (node.role() == Role::Document).then_some(node))
        .expect("Document node");
    let selection = doc
        .text_selection()
        .expect("Document must publish collapsed text_selection after append");
    assert_eq!(
        selection.anchor, selection.focus,
        "caret must remain collapsed in AccessKit text_selection"
    );
    let run = map
        .get(&selection.focus.node)
        .expect("selection target TextRun");
    assert_eq!(run.role(), Role::TextRun);
    assert_eq!(
        selection.focus.character_index,
        run.character_lengths().len(),
        "collapsed caret must land at the end of the `≂̸` expansion ({} chars), got index {}",
        run.character_lengths().len(),
        selection.focus.character_index
    );

    // Keyboard check: nothing to the right; shift-left selects the full `≂̸` expansion cleanly.
    fixture.key("shift-right");
    assert_eq!(
        fixture.copy_selected(),
        None,
        "caret at end of `≂̸` must have nothing to its right"
    );
    fixture.key("shift-left");
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some("\u{2242}\u{0338}"),
        "shift-left from caret at end of `≂̸` must select the full expansion `≂̸` on a char boundary"
    );
}

#[gpui::test]
fn selection_survives_bare_ampersand_before_entity_and_completing_emphasis(
    cx: &mut TestAppContext,
) {
    let mut fixture = AppendFixture::open(cx, 480., "foo & bar &amp; **word");
    assert_eq!(fixture.plain_text(), "foo & bar & **word");

    let b0 = fixture.bounds("markdown-block-0");
    // In NoopTextSystem (14px * 0.6 = 8.4px/char), `foo & ` is 6 chars (50.4px); `bar` is 50.4..75.6px.
    fixture.double_click_at(point(b0.left() + px(60.), b0.center().y));
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some("bar"),
        "setup: double-click must select `bar` between bare `&` and `&amp;`"
    );

    fixture.append("**");
    assert_eq!(fixture.plain_text(), "foo & bar & word");
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some("bar"),
        "selection on `bar` between a bare `&` and `&amp;` must survive closing `**`"
    );
}

#[gpui::test]
fn selection_does_not_widen_when_invalidated_reference_brackets_reappear(cx: &mut TestAppContext) {
    // 1. Forwards selection of `b` (link text) in `a[b]\n\n[b]: https://x`, then append ` invalid`.
    {
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open(&mut app, 480., "a[b]\n\n[b]: https://x");
        assert_eq!(fixture.plain_text(), "ab");
        let before_snap = capture_snapshot(&mut fixture, "before invalidating [b]");
        assert_eq!(
            before_snap.links,
            vec![(Some("b".to_owned()), Some("https://x".to_owned()))],
            "setup: `[b]` must initially resolve as a link to https://x"
        );

        let b0 = fixture.bounds("markdown-block-0");
        // `a` is 0..8.4px, `b` is 8.4..16.8px.
        fixture.click_at(point(b0.left() + px(8.4), b0.center().y));
        fixture.key("shift-right");
        assert_eq!(
            fixture.copy_selected().as_deref(),
            Some("b"),
            "setup: must select link text `b` forwards"
        );

        fixture.append(" invalid");
        assert!(
            fixture.plain_text().starts_with("a[b]\n\n"),
            "invalidating `[b]` reference definition must make brackets reappear: plain={:?}",
            fixture.plain_text()
        );
        let after_snap = capture_snapshot(&mut fixture, "after invalidating [b]");
        assert!(
            after_snap
                .links
                .iter()
                .all(|(label, _)| label.as_deref() != Some("b")),
            "`b` must no longer be a link after appending ` invalid`: {:?}",
            after_snap.links
        );
        assert_eq!(
            fixture.copy_selected().as_deref(),
            Some("b"),
            "reappearing `[` before `b` must not widen selection to `[b`"
        );
    }

    // 2. Backwards selection of `b` in `a[b]\n\n[b]: https://x`, then append ` invalid`.
    {
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open(&mut app, 480., "a[b]\n\n[b]: https://x");
        assert_eq!(fixture.plain_text(), "ab");

        let b0 = fixture.bounds("markdown-block-0");
        fixture.click_at(point(b0.right() - px(1.), b0.center().y));
        fixture.key("shift-left");
        assert_eq!(
            fixture.copy_selected().as_deref(),
            Some("b"),
            "setup: must select link text `b` backwards"
        );

        fixture.append(" invalid");
        assert!(fixture.plain_text().starts_with("a[b]\n\n"));
        assert_eq!(
            fixture.copy_selected().as_deref(),
            Some("b"),
            "reappearing `[` before `b` must not widen backwards selection to `[b`"
        );
    }
}

#[gpui::test]
fn append_bare_cr_line_endings_matches_set_text_and_preserves_selection(cx: &mut TestAppContext) {
    let chunks = ["para one\rpara two\r\r| a |\r", "| - |\r", "| 1 |\r"];
    let full = chunks.concat();

    // 1. Exact chunks and every single char split match set_text.
    {
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open(&mut app, 480., "");
        assert_chunks_match_set_text(&mut fixture, "bare_cr_table_chunks", &chunks);
        assert_all_char_splits_match_set_text(&mut fixture, "bare_cr_table_all_splits", &full);
    }

    // 2. Selection in the block before the tail (`two` in `para one\rpara two`) survives
    //    both table appends (`| - |\r` and `| 1 |\r`).
    {
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open(&mut app, 480., chunks[0]);
        assert_eq!(fixture.plain_text(), "para one para two\n\n| a |");

        let b0 = fixture.bounds("markdown-block-0");
        // `para one para ` = 14 chars = 117.6px; `two` spans 117.6..142.8px.
        fixture.double_click_at(point(b0.left() + px(128.), b0.center().y));
        assert_eq!(
            fixture.copy_selected().as_deref(),
            Some("two"),
            "setup: double-click must select `two` in the bare-CR block before the tail"
        );

        fixture.append(chunks[1]);
        assert_eq!(
            fixture.copy_selected().as_deref(),
            Some("two"),
            "selection in bare-CR block before tail must survive appending `| - |\\r`"
        );

        fixture.append(chunks[2]);
        assert_eq!(fixture.plain_text(), "para one para two\n\na\n1");
        assert_eq!(
            fixture.copy_selected().as_deref(),
            Some("two"),
            "selection in bare-CR block before tail must survive appending `| 1 |\\r`"
        );
    }

    // 3. Bare `\r` blocks preceding `para one\rpara two\r\r| a |\r` keep selection in the block
    //    before the tail and match `set_text` after appends.
    {
        let make_bare_cr_doc = |frozen_blocks: usize| {
            let mut doc = String::new();
            for i in 0..frozen_blocks {
                doc.push_str(&format!("Frozen bare cr paragraph {i:03} content.\r\r"));
            }
            doc.push_str(chunks[0]);
            doc
        };

        let small_doc = make_bare_cr_doc(5);
        let large_doc = make_bare_cr_doc(60);

        let mut app_small = cx.new_app();
        let mut app_large = cx.new_app();
        let mut f_small = AppendFixture::open(&mut app_small, 480., &small_doc);
        let mut f_large = AppendFixture::open(&mut app_large, 480., &large_doc);

        // Select `two` in `para one\rpara two` (block 5, right before the tail `| a |`).
        let b_before_tail = f_small.bounds("markdown-block-5");
        f_small.double_click_at(point(
            b_before_tail.left() + px(128.),
            b_before_tail.center().y,
        ));
        assert_eq!(
            f_small.copy_selected().as_deref(),
            Some("two"),
            "setup: must select `two` in block before tail after bare-CR frozen prefix"
        );

        for chunk in &chunks[1..] {
            f_small.append(chunk);
            f_large.append(chunk);

            assert_eq!(
                f_small.copy_selected().as_deref(),
                Some("two"),
                "selection in bare-CR block before tail must survive {chunk:?}"
            );
        }

        // Confirm the large bare-CR document matches set_text after the appends.
        let expected_large_source = format!("{large_doc}{}{}", chunks[1], chunks[2]);
        let actual_large = capture_snapshot(&mut f_large, "large bare-CR after appends");
        f_large.set_text(&expected_large_source);
        let expected_large = capture_snapshot(&mut f_large, "large bare-CR set_text");
        assert_eq!(actual_large, expected_large);
    }
}

// =========================================================================
// Round 5: Empty-URL refs across prefix/tail, verbatim raw HTML/autolink
//          entities, and block-start selection leak prevention
// =========================================================================

#[gpui::test]
fn append_empty_url_link_reference_across_prefix_and_tail_matches_set_text(
    cx: &mut TestAppContext,
) {
    let mut fixture = AppendFixture::open(cx, 480., "");

    let chunks = ["[a]: <>\n\nP1\n\nP2\n\n", "[a]"];
    assert_chunks_match_set_text(&mut fixture, "empty_url_link_ref_prefix_tail", &chunks);
    let snap = capture_snapshot(&mut fixture, "empty_url_link_ref_prefix_tail_links");
    assert_eq!(snap.plain_text, "P1\n\nP2\n\na");
    assert!(
        snap.links.is_empty(),
        "empty-URL reference `[a]: <>` must not publish any Role::Link node, got {:?}",
        snap.links
    );
    assert!(
        fixture.maybe_bounds("markdown-link-0").is_none(),
        "empty-URL reference `[a]: <>` must not draw a link target"
    );

    // An inherited empty-URL definition also keeps precedence over a later tail redefinition.
    let shadowed = ["[a]: <>\n\nP1\n\nP2\n\n", "[a]: https://example.com\n\n[a]"];
    assert_chunks_match_set_text(&mut fixture, "empty_url_link_ref_shadowed", &shadowed);
    let shadowed_snap = capture_snapshot(&mut fixture, "empty_url_link_ref_shadowed_links");
    assert!(
        shadowed_snap.links.is_empty(),
        "first empty-URL reference `[a]: <>` must win over later tail redefinition, got {:?}",
        shadowed_snap.links
    );
}

#[gpui::test]
fn append_empty_url_image_reference_across_prefix_and_tail_matches_set_text(
    cx: &mut TestAppContext,
) {
    let mut fixture = AppendFixture::open(cx, 480., "");

    let chunks = ["[img]: <>\n\nP1\n\nP2\n\n", "![alt][img]"];
    assert_chunks_match_set_text(&mut fixture, "empty_url_image_ref_prefix_tail", &chunks);
    let snap = capture_snapshot(&mut fixture, "empty_url_image_ref_prefix_tail_links");
    assert_eq!(snap.plain_text, "P1\n\nP2\n\nalt");
    assert!(
        snap.links.is_empty(),
        "empty-URL image reference `[img]: <>` must not publish any Role::Link node, got {:?}",
        snap.links
    );
    assert!(
        fixture.maybe_bounds("markdown-link-0").is_none(),
        "empty-URL image reference `[img]: <>` must not draw a link target"
    );

    // An inherited empty-URL image definition also keeps precedence over a later tail redefinition.
    let shadowed = [
        "[img]: <>\n\nP1\n\nP2\n\n",
        "[img]: https://example.com\n\n![alt][img]",
    ];
    assert_chunks_match_set_text(&mut fixture, "empty_url_image_ref_shadowed", &shadowed);
    let shadowed_snap = capture_snapshot(&mut fixture, "empty_url_image_ref_shadowed_links");
    assert!(
        shadowed_snap.links.is_empty(),
        "first empty-URL image reference `[img]: <>` must win over later tail redefinition, got {:?}",
        shadowed_snap.links
    );
}

#[gpui::test]
fn selection_in_raw_html_comment_survives_append_without_entity_decoding(cx: &mut TestAppContext) {
    let initial = "<!-- &amp; hello --> **word";
    let mut fixture = AppendFixture::open(cx, 640., initial);
    assert_eq!(
        fixture.plain_text(),
        initial,
        "raw HTML comment must show `&amp;` as written"
    );

    let b0 = fixture.bounds("markdown-block-0");
    // In NoopTextSystem (14px * 0.6 = 8.4px/char), `<!-- &amp; hello ` is 17 chars (142.8px).
    fixture.click_at(point(b0.left() + px(17. * 8.4), b0.center().y));
    for _ in 0..3 {
        fixture.key("shift-right");
    }
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some("-->"),
        "setup: must select `-->` in raw HTML comment"
    );

    fixture.append("**");
    assert!(
        fixture.plain_text().contains("&amp;"),
        "raw HTML comment must still show `&amp;` as written after append, got {:?}",
        fixture.plain_text()
    );
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some("-->"),
        "selection on `-->` after `&amp;` in raw HTML comment must survive append without decoding"
    );
}

#[gpui::test]
fn selection_in_inline_html_tag_survives_append_without_entity_decoding(cx: &mut TestAppContext) {
    let initial = "<a href=\"https://x.com?a=1&amp;b=2\">x</a> **word";
    let mut fixture = AppendFixture::open(cx, 640., initial);
    assert_eq!(
        fixture.plain_text(),
        initial,
        "inline HTML tag must show `&amp;` as written"
    );

    let b0 = fixture.bounds("markdown-block-0");
    // `<a href="https://x.com?a=1&amp;` is 31 chars (260.4px).
    fixture.click_at(point(b0.left() + px(31. * 8.4), b0.center().y));
    for _ in 0..3 {
        fixture.key("shift-right");
    }
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some("b=2"),
        "setup: must select `b=2` in inline HTML tag"
    );

    fixture.append("**");
    assert_eq!(
        fixture.plain_text(),
        "<a href=\"https://x.com?a=1&amp;b=2\">x</a> word",
        "inline HTML tag must still show `&amp;` as written after closing `**`"
    );
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some("b=2"),
        "selection on `b=2` after `&amp;` in inline HTML tag must survive append without decoding"
    );
}

#[gpui::test]
fn selection_in_autolink_survives_append_without_entity_decoding(cx: &mut TestAppContext) {
    let initial = "<https://x.com?a=1&amp;b=2> **word";
    let mut fixture = AppendFixture::open_with_noop_link(cx, 640., initial);
    assert_eq!(
        fixture.plain_text(),
        "https://x.com?a=1&amp;b=2 **word",
        "autolink must show `&amp;` as written"
    );

    let b0 = fixture.bounds("markdown-block-0");
    // `https://x.com?a=1&amp;` is 22 chars (184.8px).
    fixture.click_at(point(b0.left() + px(22. * 8.4), b0.center().y));
    for _ in 0..3 {
        fixture.key("shift-right");
    }
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some("b=2"),
        "setup: must select `b=2` in autolink"
    );

    fixture.append("**");
    assert_eq!(
        fixture.plain_text(),
        "https://x.com?a=1&amp;b=2 word",
        "autolink must still show `&amp;` as written after closing `**`"
    );
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some("b=2"),
        "selection on `b=2` in autolink must stay `b=2` and not widen to `;b=2`"
    );
}

#[gpui::test]
fn selection_in_html_block_survives_append_without_entity_decoding(cx: &mut TestAppContext) {
    let initial = "<div>\n&amp; hello world\n</div>";
    let mut fixture = AppendFixture::open(cx, 640., initial);
    assert_eq!(
        fixture.plain_text(),
        initial,
        "HTML block must show `&amp;` as written"
    );

    let b0 = fixture.bounds("markdown-block-0");
    // Row 1 is `&amp; hello world`: `&amp; hello ` is 12 chars (100.8px), `world` is 100.8..142.8px.
    fixture.double_click_at(point(b0.left() + px(120.), b0.center().y));
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some("world"),
        "setup: double-click must select `world` in HTML block"
    );

    fixture.append("\nmore");
    assert_eq!(
        fixture.plain_text(),
        "<div>\n&amp; hello world\n</div>\nmore",
        "HTML block must still show `&amp;` as written after append"
    );
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some("world"),
        "selection on `world` after `&amp;` in HTML block must survive append without decoding"
    );
}

#[gpui::test]
fn selection_start_does_not_leak_into_previous_block_on_completing_emphasis(
    cx: &mut TestAppContext,
) {
    // 1. Forwards selection of `**word` in `aaa\n\n**word`, then append `**` -> copies `word`.
    {
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open(&mut app, 480., "aaa\n\n**word");
        assert_eq!(fixture.plain_text(), "aaa\n\n**word");

        let b1 = fixture.bounds("markdown-block-1");
        fixture.click_at(point(b1.left() + px(1.), b1.center().y));
        for _ in 0.."**word".len() {
            fixture.key("shift-right");
        }
        assert_eq!(
            fixture.copy_selected().as_deref(),
            Some("**word"),
            "setup: forwards selection must select `**word` in block 1"
        );

        fixture.append("**");
        assert_eq!(fixture.plain_text(), "aaa\n\nword");
        assert_eq!(
            fixture.copy_selected().as_deref(),
            Some("word"),
            "disappearing `**` at block start must keep selection on `word`, not leak `\\n\\n` from previous block"
        );
    }

    // 2. Backwards selection of `**word` in `aaa\n\n**word`, then append `**` -> copies `word`.
    {
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open(&mut app, 480., "aaa\n\n**word");
        assert_eq!(fixture.plain_text(), "aaa\n\n**word");

        let b1 = fixture.bounds("markdown-block-1");
        fixture.click_at(point(b1.left() + px(6. * 8.4 + 2.), b1.center().y));
        for _ in 0.."**word".len() {
            fixture.key("shift-left");
        }
        assert_eq!(
            fixture.copy_selected().as_deref(),
            Some("**word"),
            "setup: backwards selection must select `**word` in block 1"
        );

        fixture.append("**");
        assert_eq!(fixture.plain_text(), "aaa\n\nword");
        assert_eq!(
            fixture.copy_selected().as_deref(),
            Some("word"),
            "disappearing `**` at block start must keep backwards selection on `word`, not leak `\\n\\n`"
        );
    }
}

#[gpui::test]
fn selection_start_does_not_leak_into_previous_block_on_completing_link(cx: &mut TestAppContext) {
    // 1. Forwards selection of `[word` in `aaa\n\n[word](`, then append `https://x.com)` -> copies `word`.
    {
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open_with_noop_link(&mut app, 480., "aaa\n\n[word](");
        assert_eq!(fixture.plain_text(), "aaa\n\n[word](");

        let b1 = fixture.bounds("markdown-block-1");
        fixture.click_at(point(b1.left() + px(1.), b1.center().y));
        for _ in 0.."[word".len() {
            fixture.key("shift-right");
        }
        assert_eq!(
            fixture.copy_selected().as_deref(),
            Some("[word"),
            "setup: forwards selection must select `[word` in block 1"
        );

        fixture.append("https://x.com)");
        assert_eq!(fixture.plain_text(), "aaa\n\nword");
        assert_eq!(
            fixture.copy_selected().as_deref(),
            Some("word"),
            "disappearing `[` at block start must keep selection on `word`, not leak `\\n\\n` from previous block"
        );
    }

    // 2. Backwards selection of `[word` in `aaa\n\n[word](`, then append `https://x.com)` -> copies `word`.
    {
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open_with_noop_link(&mut app, 480., "aaa\n\n[word](");
        assert_eq!(fixture.plain_text(), "aaa\n\n[word](");

        let b1 = fixture.bounds("markdown-block-1");
        // `[word` is 5 chars (42.0px).
        fixture.click_at(point(b1.left() + px(5. * 8.4), b1.center().y));
        for _ in 0.."[word".len() {
            fixture.key("shift-left");
        }
        assert_eq!(
            fixture.copy_selected().as_deref(),
            Some("[word"),
            "setup: backwards selection must select `[word` in block 1"
        );

        fixture.append("https://x.com)");
        assert_eq!(fixture.plain_text(), "aaa\n\nword");
        assert_eq!(
            fixture.copy_selected().as_deref(),
            Some("word"),
            "disappearing `[` at block start must keep backwards selection on `word`, not leak `\\n\\n`"
        );
    }
}

// =========================================================================
// Round 6: Collapsed caret & disappearing markup selections, backslash-
//          escaped `&amp;`, and empty-URL link suppression
// =========================================================================

fn document_text_runs(update: &TreeUpdate) -> Vec<TextRunEntry> {
    let map: NodeMap<'_> = update.nodes.iter().map(|(id, node)| (*id, node)).collect();
    let doc_id = update
        .nodes
        .iter()
        .find_map(|(id, node)| (node.role() == Role::Document).then_some(*id))
        .expect("expected Role::Document node");
    let mut runs = Vec::new();
    let mut stack = vec![doc_id];
    while let Some(id) = stack.pop() {
        let node = map[&id];
        if node.role() == Role::TextRun {
            runs.push((id, node.value().unwrap_or_default().to_owned()));
        }
        for &child in node.children().iter().rev() {
            stack.push(child);
        }
    }
    runs
}

fn document_text_selection(update: &TreeUpdate) -> Option<TextSelection> {
    update
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Role::Document)
        .and_then(|(_, node)| node.text_selection().copied())
}

fn describe_text_position(runs: &[TextRunEntry], pos: TextPosition) -> String {
    match runs.iter().enumerate().find(|(_, (id, _))| *id == pos.node) {
        Some((idx, (_, text))) => format!("run[{idx}]={text:?}@{}", pos.character_index),
        None => format!("unknown({:?})@{}", pos.node, pos.character_index),
    }
}

fn select_in_run(
    fixture: &mut AppendFixture,
    run_index: usize,
    needle: &str,
    from_end: bool,
    backwards: bool,
    context: &str,
) {
    let snap = fixture.snapshot();
    let runs = document_text_runs(&snap);
    let (run_id, run_text) = runs
        .get(run_index)
        .unwrap_or_else(|| panic!("{context}: missing run[{run_index}] in {runs:?}"));
    let byte_start = if from_end {
        run_text.rfind(needle)
    } else {
        run_text.find(needle)
    }
    .unwrap_or_else(|| panic!("{context}: `{needle}` not found in run[{run_index}]={run_text:?}"));
    let start_char = run_text[..byte_start].chars().count();
    let end_char = start_char + needle.chars().count();
    let (anchor_idx, focus_idx) = if backwards {
        (end_char, start_char)
    } else {
        (start_char, end_char)
    };
    let ok = fixture.set_a11y_selection(TextSelection {
        anchor: TextPosition {
            node: *run_id,
            character_index: anchor_idx,
        },
        focus: TextPosition {
            node: *run_id,
            character_index: focus_idx,
        },
    });
    assert!(
        ok,
        "{context}: failed to set selection {anchor_idx}..{focus_idx} on run[{run_index}]={run_text:?}"
    );
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some(needle),
        "{context}: setup selection must copy `{needle}`"
    );
}

#[gpui::test]
fn collapsed_caret_at_disappearing_block_start_markup_stays_at_word_start(cx: &mut TestAppContext) {
    let caret_positions = [("before `**`", 0usize), ("between the two `*`", 1usize)];
    let mut failures = Vec::new();

    for (label, char_idx) in caret_positions {
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open(&mut app, 480., "aaa\n\n**word");
        assert_eq!(fixture.plain_text(), "aaa\n\n**word");

        let before_snap = fixture.snapshot();
        let before_runs = document_text_runs(&before_snap);
        assert_eq!(before_runs.len(), 2, "{label}: expected 2 text runs");
        assert_eq!(before_runs[0].1, "aaa");
        assert_eq!(before_runs[1].1, "**word");

        let caret = TextPosition {
            node: before_runs[1].0,
            character_index: char_idx,
        };
        assert!(
            fixture.set_a11y_selection(TextSelection {
                anchor: caret,
                focus: caret,
            }),
            "{label}: failed to place collapsed caret at char {char_idx} of `**word`"
        );
        let setup_snap = fixture.snapshot();
        assert_eq!(
            document_text_selection(&setup_snap),
            Some(TextSelection {
                anchor: caret,
                focus: caret,
            }),
            "{label}: setup caret must sit at char {char_idx} of `**word`"
        );
        assert_eq!(
            fixture.copy_selected(),
            None,
            "{label}: setup caret must be collapsed"
        );

        fixture.append("**");
        assert_eq!(fixture.plain_text(), "aaa\n\nword");

        let after_snap = fixture.snapshot();
        let after_runs = document_text_runs(&after_snap);
        assert_eq!(after_runs.len(), 2, "{label}: expected 2 runs after append");
        assert_eq!(after_runs[0].1, "aaa");
        assert_eq!(after_runs[1].1, "word");

        let expected_caret = TextPosition {
            node: after_runs[1].0,
            character_index: 0,
        };
        match document_text_selection(&after_snap) {
            Some(sel) if sel.anchor == expected_caret && sel.focus == expected_caret => {}
            Some(sel) => failures.push(format!(
                "{label}: caret moved to anchor={} focus={}, expected run[1]=\"word\"@0",
                describe_text_position(&after_runs, sel.anchor),
                describe_text_position(&after_runs, sel.focus),
            )),
            None => failures.push(format!(
                "{label}: missing text_selection after append, expected run[1]=\"word\"@0"
            )),
        }

        let before_shift_copy = fixture.copy_selected();
        if before_shift_copy.is_some() {
            failures.push(format!(
                "{label}: collapsed caret became non-empty selection {before_shift_copy:?} after append"
            ));
        }

        fixture.key("shift-right");
        let after_shift_copy = fixture.copy_selected();
        if after_shift_copy.as_deref() != Some("w") {
            failures.push(format!(
                "{label}: shift-right + Copy gave {after_shift_copy:?}, expected Some(\"w\") (never `\\n` or `\\n\\n`)"
            ));
        }
    }

    assert!(
        failures.is_empty(),
        "collapsed caret at disappearing block-start markup failed:\n{}",
        failures.join("\n")
    );
}

#[derive(Clone, Copy)]
struct ExpectedCaret {
    run_index: usize,
    run_text: &'static str,
    char_index: usize,
    shift_key: &'static str,
    shift_expected: &'static str,
}

#[derive(Clone, Copy)]
struct ExpectedSelection {
    run_index: usize,
    run_text: &'static str,
    start_char: usize,
    end_char: usize,
    expected_copy: &'static str,
}

fn place_caret_in_run(
    fixture: &mut AppendFixture,
    run_index: usize,
    expected_text: &str,
    char_index: usize,
    context: &str,
) {
    let snap = fixture.snapshot();
    let runs = document_text_runs(&snap);
    let (run_id, run_text) = runs
        .get(run_index)
        .unwrap_or_else(|| panic!("{context}: missing run[{run_index}] in {runs:?}"));
    assert_eq!(
        run_text, expected_text,
        "{context}: unexpected setup text at run[{run_index}]"
    );
    let caret = TextPosition {
        node: *run_id,
        character_index: char_index,
    };
    assert!(
        fixture.set_a11y_selection(TextSelection {
            anchor: caret,
            focus: caret,
        }),
        "{context}: failed to place collapsed caret at run[{run_index}]={run_text:?}@{char_index}"
    );
    let setup_snap = fixture.snapshot();
    assert_eq!(
        document_text_selection(&setup_snap),
        Some(TextSelection {
            anchor: caret,
            focus: caret,
        }),
        "{context}: setup caret must sit at run[{run_index}]={run_text:?}@{char_index}"
    );
    assert_eq!(
        fixture.copy_selected(),
        None,
        "{context}: setup caret must be collapsed"
    );
}

fn assert_caret_in_run(
    fixture: &mut AppendFixture,
    expected: &ExpectedCaret,
    context: &str,
    failures: &mut Vec<String>,
) {
    let copied = fixture.copy_selected();
    if copied.is_some() {
        failures.push(format!(
            "{context}: Copy after append gave {copied:?}, expected None (collapsed caret, never a separator)"
        ));
    }

    let after_snap = fixture.snapshot();
    let after_runs = document_text_runs(&after_snap);
    let actual_run = after_runs.get(expected.run_index).unwrap_or_else(|| {
        panic!(
            "{context}: expected run[{}]={:?} in {after_runs:?}",
            expected.run_index, expected.run_text
        )
    });
    assert_eq!(
        actual_run.1, expected.run_text,
        "{context}: unexpected text at run[{}]",
        expected.run_index
    );
    let expected_pos = TextPosition {
        node: actual_run.0,
        character_index: expected.char_index,
    };
    match document_text_selection(&after_snap) {
        Some(sel) => {
            if sel.anchor != sel.focus {
                failures.push(format!(
                    "{context}: selection not collapsed after append: anchor={} focus={}",
                    describe_text_position(&after_runs, sel.anchor),
                    describe_text_position(&after_runs, sel.focus),
                ));
            }
            if sel.anchor != expected_pos || sel.focus != expected_pos {
                failures.push(format!(
                    "{context}: collapsed caret landed at anchor={} focus={}, expected run[{}]={:?}@{}",
                    describe_text_position(&after_runs, sel.anchor),
                    describe_text_position(&after_runs, sel.focus),
                    expected.run_index,
                    expected.run_text,
                    expected.char_index,
                ));
            }
        }
        None => failures.push(format!(
            "{context}: missing text_selection after append, expected run[{}]={:?}@{}",
            expected.run_index, expected.run_text, expected.char_index
        )),
    }

    fixture.key(expected.shift_key);
    let after_shift = fixture.copy_selected();
    if after_shift.as_deref() != Some(expected.shift_expected) {
        failures.push(format!(
            "{context}: {} + Copy gave {after_shift:?}, expected Some({:?})",
            expected.shift_key, expected.shift_expected
        ));
    }
}

fn assert_selection_in_run(
    fixture: &mut AppendFixture,
    expected: &ExpectedSelection,
    backwards: bool,
    context: &str,
    failures: &mut Vec<String>,
) {
    let copied = fixture.copy_selected();
    if copied.as_deref() != Some(expected.expected_copy) {
        failures.push(format!(
            "{context}: Copy after append gave {copied:?}, expected Some({:?})",
            expected.expected_copy
        ));
    }

    let after_snap = fixture.snapshot();
    let after_runs = document_text_runs(&after_snap);
    let actual_run = after_runs.get(expected.run_index).unwrap_or_else(|| {
        panic!(
            "{context}: expected run[{}]={:?} in {after_runs:?}",
            expected.run_index, expected.run_text
        )
    });
    assert_eq!(
        actual_run.1, expected.run_text,
        "{context}: unexpected text at run[{}]",
        expected.run_index
    );
    let (anchor_idx, focus_idx) = if backwards {
        (expected.end_char, expected.start_char)
    } else {
        (expected.start_char, expected.end_char)
    };
    let expected_sel = TextSelection {
        anchor: TextPosition {
            node: actual_run.0,
            character_index: anchor_idx,
        },
        focus: TextPosition {
            node: actual_run.0,
            character_index: focus_idx,
        },
    };
    match document_text_selection(&after_snap) {
        Some(sel) if sel == expected_sel => {}
        Some(sel) => failures.push(format!(
            "{context}: selection landed at anchor={} focus={}, expected anchor=run[{}]={:?}@{anchor_idx} focus=run[{}]={:?}@{focus_idx}",
            describe_text_position(&after_runs, sel.anchor),
            describe_text_position(&after_runs, sel.focus),
            expected.run_index,
            expected.run_text,
            expected.run_index,
            expected.run_text,
        )),
        None => failures.push(format!(
            "{context}: missing text_selection after append, expected run[{}]={:?}@{anchor_idx}..{focus_idx}",
            expected.run_index, expected.run_text
        )),
    }
}

struct DisappearingSelectionCase {
    name: &'static str,
    initial: &'static str,
    append: &'static str,
    run_index: usize,
    select: &'static str,
    from_end: bool,
    expected_caret: ExpectedCaret,
}

fn run_disappearing_selection_cases(
    cx: &mut TestAppContext,
    cases: &[DisappearingSelectionCase],
) -> Vec<String> {
    let mut failures = Vec::new();

    for case in cases {
        for backwards in [false, true] {
            let dir = if backwards { "backwards" } else { "forwards" };
            let ctx = format!("{} ({dir})", case.name);
            let mut app = cx.new_app();
            let mut fixture = AppendFixture::open_with_noop_link(&mut app, 640., case.initial);

            select_in_run(
                &mut fixture,
                case.run_index,
                case.select,
                case.from_end,
                backwards,
                &ctx,
            );
            fixture.append(case.append);

            assert_caret_in_run(&mut fixture, &case.expected_caret, &ctx, &mut failures);
        }
    }

    failures
}

#[gpui::test]
fn disappearing_block_start_markup_selection_collapses_at_block_start(cx: &mut TestAppContext) {
    let cases = [
        DisappearingSelectionCase {
            name: "paragraph_strong_star",
            initial: "aaa\n\n**word",
            append: "**",
            run_index: 1,
            select: "*",
            from_end: false,
            expected_caret: ExpectedCaret {
                run_index: 1,
                run_text: "word",
                char_index: 0,
                shift_key: "shift-right",
                shift_expected: "w",
            },
        },
        DisappearingSelectionCase {
            name: "paragraph_strong_italic_stars",
            initial: "aaa\n\n***word",
            append: "***",
            run_index: 1,
            select: "**",
            from_end: false,
            expected_caret: ExpectedCaret {
                run_index: 1,
                run_text: "word",
                char_index: 0,
                shift_key: "shift-right",
                shift_expected: "w",
            },
        },
        DisappearingSelectionCase {
            name: "paragraph_image_bang",
            initial: "aaa\n\n![alt](",
            append: "https://x.com)",
            run_index: 1,
            select: "!",
            from_end: false,
            expected_caret: ExpectedCaret {
                run_index: 1,
                run_text: "alt",
                char_index: 0,
                shift_key: "shift-right",
                shift_expected: "a",
            },
        },
        DisappearingSelectionCase {
            name: "list_item_strong_star",
            initial: "- a\n- **word",
            append: "**",
            run_index: 1,
            select: "*",
            from_end: false,
            expected_caret: ExpectedCaret {
                run_index: 1,
                run_text: "word",
                char_index: 0,
                shift_key: "shift-right",
                shift_expected: "w",
            },
        },
        DisappearingSelectionCase {
            name: "table_cell_strong_star",
            initial: "| a |\n| - |\n| **word",
            append: "** |",
            run_index: 1,
            select: "*",
            from_end: false,
            expected_caret: ExpectedCaret {
                run_index: 1,
                run_text: "word",
                char_index: 0,
                shift_key: "shift-right",
                shift_expected: "w",
            },
        },
        DisappearingSelectionCase {
            name: "table_second_cell_strong_star_tab",
            initial: "| a | b |\n| - | - |\n| x | **word",
            append: "** |",
            run_index: 3,
            select: "*",
            from_end: false,
            expected_caret: ExpectedCaret {
                run_index: 3,
                run_text: "word",
                char_index: 0,
                shift_key: "shift-right",
                shift_expected: "w",
            },
        },
        DisappearingSelectionCase {
            name: "heading_strong_star",
            initial: "aaa\n\n# **word",
            append: "**",
            run_index: 1,
            select: "*",
            from_end: false,
            expected_caret: ExpectedCaret {
                run_index: 1,
                run_text: "word",
                char_index: 0,
                shift_key: "shift-right",
                shift_expected: "w",
            },
        },
    ];

    let failures = run_disappearing_selection_cases(cx, &cases);
    assert!(
        failures.is_empty(),
        "disappearing block-start markup selection failed:\n{}",
        failures.join("\n")
    );
}

#[gpui::test]
fn disappearing_reference_and_table_markup_selection_never_selects_separator(
    cx: &mut TestAppContext,
) {
    let cases = [
        DisappearingSelectionCase {
            name: "ref_def_line_at_eof",
            initial: "aaa\n\n[word][id]\n\nbbb\n\n[id]: ",
            append: "https://x.com",
            run_index: 3,
            select: "[id]",
            from_end: false,
            expected_caret: ExpectedCaret {
                run_index: 2,
                run_text: "bbb",
                char_index: 3,
                shift_key: "shift-left",
                shift_expected: "b",
            },
        },
        DisappearingSelectionCase {
            name: "ref_use_label_id",
            initial: "aaa\n\n[word][id]\n\nbbb\n\n[id]: ",
            append: "https://x.com",
            run_index: 1,
            select: "[id]",
            from_end: false,
            expected_caret: ExpectedCaret {
                run_index: 1,
                run_text: "word",
                char_index: 4,
                shift_key: "shift-left",
                shift_expected: "d",
            },
        },
        DisappearingSelectionCase {
            name: "ref_def_line_between_blocks",
            initial: "aaa\n\n[a]: ",
            append: "https://x.com\n\nbbb",
            run_index: 1,
            select: "[a]:",
            from_end: false,
            expected_caret: ExpectedCaret {
                run_index: 1,
                run_text: "bbb",
                char_index: 0,
                shift_key: "shift-right",
                shift_expected: "b",
            },
        },
        DisappearingSelectionCase {
            name: "table_header_trailing_pipe",
            initial: "aaa\n\n| h1 | h2 |\n",
            append: "| - | - |\n| 1 | 2 |",
            run_index: 1,
            select: " |",
            from_end: true,
            expected_caret: ExpectedCaret {
                run_index: 2,
                run_text: "h2",
                char_index: 2,
                shift_key: "shift-left",
                shift_expected: "2",
            },
        },
        DisappearingSelectionCase {
            name: "table_header_middle_pipe_tab",
            initial: "aaa\n\n| h1 | h2 |\n",
            append: "| - | - |\n| 1 | 2 |",
            run_index: 1,
            select: " |",
            from_end: false,
            expected_caret: ExpectedCaret {
                run_index: 1,
                run_text: "h1",
                char_index: 2,
                shift_key: "shift-left",
                shift_expected: "1",
            },
        },
    ];

    let failures = run_disappearing_selection_cases(cx, &cases);
    assert!(
        failures.is_empty(),
        "disappearing reference/table markup selection failed:\n{}",
        failures.join("\n")
    );
}

struct EscapedAmpCase {
    name: &'static str,
    initial: &'static str,
    expected_plain_before: &'static str,
    expected_plain_after: &'static str,
    select: &'static str,
}

#[gpui::test]
fn backslash_escaped_amp_shows_verbatim_and_keeps_selection_across_append(cx: &mut TestAppContext) {
    let cases = [
        EscapedAmpCase {
            name: "block_start_word",
            initial: r"\&amp; **word",
            expected_plain_before: "&amp; **word",
            expected_plain_after: "&amp; word",
            select: "word",
        },
        EscapedAmpCase {
            name: "after_emphasis_word",
            initial: r"*x*\&amp; **word",
            expected_plain_before: "x&amp; **word",
            expected_plain_after: "x&amp; word",
            select: "word",
        },
        EscapedAmpCase {
            name: "after_code_word",
            initial: r"`x`\&amp; **word",
            expected_plain_before: "x&amp; **word",
            expected_plain_after: "x&amp; word",
            select: "word",
        },
        EscapedAmpCase {
            name: "after_link_word",
            initial: r"[x](https://u.com)\&amp; **word",
            expected_plain_before: "x&amp; **word",
            expected_plain_after: "x&amp; word",
            select: "word",
        },
        EscapedAmpCase {
            name: "after_line_break_word",
            initial: "a\n\\&amp; **word",
            expected_plain_before: "a &amp; **word",
            expected_plain_after: "a &amp; word",
            select: "word",
        },
        EscapedAmpCase {
            name: "block_start_amp_body",
            initial: r"\&amp; **word",
            expected_plain_before: "&amp; **word",
            expected_plain_after: "&amp; word",
            select: "amp;",
        },
    ];

    let mut failures = Vec::new();
    for case in &cases {
        for backwards in [false, true] {
            let dir = if backwards { "backwards" } else { "forwards" };
            let ctx = format!("{} ({dir})", case.name);
            let mut app = cx.new_app();
            let mut fixture = AppendFixture::open_with_noop_link(&mut app, 640., case.initial);

            assert_eq!(
                fixture.plain_text(),
                case.expected_plain_before,
                "{ctx}: plain_text before append must show `&amp;` as written"
            );
            select_in_run(&mut fixture, 0, case.select, false, backwards, &ctx);

            fixture.append("**");
            assert_eq!(
                fixture.plain_text(),
                case.expected_plain_after,
                "{ctx}: plain_text after append must still show `&amp;` as written"
            );

            let copied = fixture.copy_selected();
            if copied.as_deref() != Some(case.select) {
                failures.push(format!(
                    "{ctx}: Copy after append gave {copied:?}, expected Some({:?})",
                    case.select
                ));
            }
        }
    }

    assert!(
        failures.is_empty(),
        "backslash-escaped `&amp;` selection across append failed:\n{}",
        failures.join("\n")
    );
}

struct EmptyUrlLinkCase {
    name: &'static str,
    chunks: &'static [&'static str],
    expected_plain: &'static str,
}

fn run_empty_url_link_cases(cx: &mut TestAppContext, cases: &[EmptyUrlLinkCase]) -> Vec<String> {
    let mut fixture = AppendFixture::open_with_noop_link(cx, 640., "");
    let mut failures = Vec::new();

    for case in cases {
        let full: String = case.chunks.concat();
        fixture.set_text(&full);
        let set_snap = capture_snapshot(&mut fixture, &format!("{}: set_text", case.name));
        let set_has_link_bounds = fixture.maybe_bounds("markdown-link-0").is_some();

        if set_snap.plain_text != case.expected_plain {
            failures.push(format!(
                "{} (set_text): plain_text={:?}, expected {:?}",
                case.name, set_snap.plain_text, case.expected_plain
            ));
        }
        if !set_snap.links.is_empty() {
            failures.push(format!(
                "{} (set_text): expected no Role::Link nodes, got {:?}",
                case.name, set_snap.links
            ));
        }
        if set_has_link_bounds {
            failures.push(format!(
                "{} (set_text): expected no drawn link target (markdown-link-0 was present)",
                case.name
            ));
        }

        fixture.set_text("");
        for chunk in case.chunks {
            fixture.append(chunk);
        }
        let app_snap = capture_snapshot(&mut fixture, &format!("{}: append", case.name));
        let app_has_link_bounds = fixture.maybe_bounds("markdown-link-0").is_some();

        if app_snap != set_snap {
            failures.push(format!(
                "{} (append): snapshot diverged from set_text (append links={:?}, set_text links={:?})",
                case.name, app_snap.links, set_snap.links
            ));
        }
        if !app_snap.links.is_empty() {
            failures.push(format!(
                "{} (append): expected no Role::Link nodes, got {:?}",
                case.name, app_snap.links
            ));
        }
        if app_has_link_bounds {
            failures.push(format!(
                "{} (append): expected no drawn link target (markdown-link-0 was present)",
                case.name
            ));
        }
    }

    failures
}

#[gpui::test]
fn empty_url_link_suppresses_bare_url_and_inner_image_across_set_text_and_append(
    cx: &mut TestAppContext,
) {
    let cases = [
        EmptyUrlLinkCase {
            name: "inline_empty_link_bare_url",
            chunks: &["[https://x.com]", "()"],
            expected_plain: "https://x.com",
        },
        EmptyUrlLinkCase {
            name: "inline_empty_link_inner_image",
            chunks: &["[![alt](https://img.com)]", "()"],
            expected_plain: "alt",
        },
        EmptyUrlLinkCase {
            name: "ref_empty_link_bare_url_def_at_end",
            chunks: &["[https://x.com][e]\n\n", "[e]: <>"],
            expected_plain: "https://x.com",
        },
        EmptyUrlLinkCase {
            name: "ref_empty_link_inner_image_def_at_end",
            chunks: &["[![alt](https://img.com)][e]\n\n", "[e]: <>"],
            expected_plain: "alt",
        },
        EmptyUrlLinkCase {
            name: "prefix_def_then_inline_empty_link_bare_url",
            chunks: &["[e]: <>\n\nP\n\n", "[https://x.com]()"],
            expected_plain: "P\n\nhttps://x.com",
        },
        EmptyUrlLinkCase {
            name: "prefix_def_then_ref_empty_link_bare_url",
            chunks: &["[e]: <>\n\nP\n\n", "[https://x.com][e]"],
            expected_plain: "P\n\nhttps://x.com",
        },
        EmptyUrlLinkCase {
            name: "prefix_def_then_ref_empty_link_inner_image",
            chunks: &["[e]: <>\n\nP\n\n", "[![alt](https://img.com)][e]"],
            expected_plain: "P\n\nalt",
        },
    ];

    let failures = run_empty_url_link_cases(cx, &cases);
    assert!(
        failures.is_empty(),
        "empty-URL link must suppress bare URLs and inner images:\n{}",
        failures.join("\n")
    );
}

#[gpui::test]
fn empty_url_image_suppresses_bare_url_across_set_text_and_append(cx: &mut TestAppContext) {
    let cases = [
        EmptyUrlLinkCase {
            name: "inline_empty_image_bare_url",
            chunks: &["![https://x.com]", "()"],
            expected_plain: "https://x.com",
        },
        EmptyUrlLinkCase {
            name: "ref_empty_image_bare_url_def_at_end",
            chunks: &["![https://x.com][e]\n\n", "[e]: <>"],
            expected_plain: "https://x.com",
        },
        EmptyUrlLinkCase {
            name: "prefix_def_then_ref_empty_image_bare_url",
            chunks: &["[e]: <>\n\nP\n\n", "![https://x.com][e]"],
            expected_plain: "P\n\nhttps://x.com",
        },
    ];

    let failures = run_empty_url_link_cases(cx, &cases);
    assert!(
        failures.is_empty(),
        "empty-URL image must suppress bare URLs:\n{}",
        failures.join("\n")
    );
}

// =========================================================================
// Round 7: Tight list item nested blocks, paragraph -> table, blocks that
//          change kind, and `\r\n` from character references
// =========================================================================

#[gpui::test]
fn tight_list_item_nested_tilde_code_keeps_selection_and_caret_on_append(cx: &mut TestAppContext) {
    let initial = "- before\n  ~~~\n  code\n  ~~~\n  after";
    let tail = " more";
    let expected_plain = "before\n\ncode\n\nafter more";
    let mut failures = Vec::new();

    for backwards in [false, true] {
        let dir = if backwards { "backwards" } else { "forwards" };
        let ctx = format!("select `code` ({dir})");
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open(&mut app, 640., initial);
        assert_eq!(fixture.plain_text(), "before\n\ncode\n\nafter");

        select_in_run(&mut fixture, 1, "code", false, backwards, &ctx);
        fixture.append(tail);
        assert_eq!(fixture.plain_text(), expected_plain);

        assert_selection_in_run(
            &mut fixture,
            &ExpectedSelection {
                run_index: 1,
                run_text: "code",
                start_char: 0,
                end_char: 4,
                expected_copy: "code",
            },
            backwards,
            &ctx,
            &mut failures,
        );
    }

    {
        let ctx = "caret at `code`@2";
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open(&mut app, 640., initial);
        assert_eq!(fixture.plain_text(), "before\n\ncode\n\nafter");

        place_caret_in_run(&mut fixture, 1, "code", 2, ctx);
        fixture.append(tail);
        assert_eq!(fixture.plain_text(), expected_plain);

        assert_caret_in_run(
            &mut fixture,
            &ExpectedCaret {
                run_index: 1,
                run_text: "code",
                char_index: 2,
                shift_key: "shift-right",
                shift_expected: "d",
            },
            ctx,
            &mut failures,
        );
    }

    assert!(
        failures.is_empty(),
        "tight list item with nested tilde code block failed:\n{}",
        failures.join("\n")
    );
}

#[gpui::test]
fn tight_list_item_nested_backtick_code_keeps_selections_and_trailing_caret_on_append(
    cx: &mut TestAppContext,
) {
    let initial = "- first\n  ```\n  code\n  ```\n  **word";
    let tail = "**";
    let expected_plain = "first\n\ncode\n\nword";
    let selections = [
        ("c", 0usize, 1usize),
        ("co", 0usize, 2usize),
        ("e", 3usize, 4usize),
    ];
    let mut failures = Vec::new();

    for (needle, start_char, end_char) in selections {
        for backwards in [false, true] {
            let dir = if backwards { "backwards" } else { "forwards" };
            let ctx = format!("select `{needle}` ({dir})");
            let mut app = cx.new_app();
            let mut fixture = AppendFixture::open(&mut app, 640., initial);
            assert_eq!(fixture.plain_text(), "first\n\ncode\n\n**word");

            select_in_run(&mut fixture, 1, needle, false, backwards, &ctx);
            fixture.append(tail);
            assert_eq!(fixture.plain_text(), expected_plain);

            assert_selection_in_run(
                &mut fixture,
                &ExpectedSelection {
                    run_index: 1,
                    run_text: "code",
                    start_char,
                    end_char,
                    expected_copy: needle,
                },
                backwards,
                &ctx,
                &mut failures,
            );
        }
    }

    {
        let ctx = "caret at start of `**word`";
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open(&mut app, 640., initial);
        assert_eq!(fixture.plain_text(), "first\n\ncode\n\n**word");

        place_caret_in_run(&mut fixture, 2, "**word", 0, ctx);
        fixture.append(tail);
        assert_eq!(fixture.plain_text(), expected_plain);

        assert_caret_in_run(
            &mut fixture,
            &ExpectedCaret {
                run_index: 2,
                run_text: "word",
                char_index: 0,
                shift_key: "shift-right",
                shift_expected: "w",
            },
            ctx,
            &mut failures,
        );
    }

    assert!(
        failures.is_empty(),
        "tight list item with nested backtick code block failed:\n{}",
        failures.join("\n")
    );
}

#[gpui::test]
fn tight_list_item_nested_heading_keeps_selection_and_caret_on_append(cx: &mut TestAppContext) {
    let initial = "- first\n  # h\n  **word";
    let tail = "**";
    let expected_plain = "first\n\nh\n\nword";
    let mut failures = Vec::new();

    for backwards in [false, true] {
        let dir = if backwards { "backwards" } else { "forwards" };
        let ctx = format!("select `h` ({dir})");
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open(&mut app, 640., initial);
        assert_eq!(fixture.plain_text(), "first\n\nh\n\n**word");

        select_in_run(&mut fixture, 1, "h", false, backwards, &ctx);
        fixture.append(tail);
        assert_eq!(fixture.plain_text(), expected_plain);

        assert_selection_in_run(
            &mut fixture,
            &ExpectedSelection {
                run_index: 1,
                run_text: "h",
                start_char: 0,
                end_char: 1,
                expected_copy: "h",
            },
            backwards,
            &ctx,
            &mut failures,
        );
    }

    {
        let ctx = "caret at start of `h`";
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open(&mut app, 640., initial);
        place_caret_in_run(&mut fixture, 1, "h", 0, ctx);
        fixture.append(tail);
        assert_eq!(fixture.plain_text(), expected_plain);

        assert_caret_in_run(
            &mut fixture,
            &ExpectedCaret {
                run_index: 1,
                run_text: "h",
                char_index: 0,
                shift_key: "shift-right",
                shift_expected: "h",
            },
            ctx,
            &mut failures,
        );
    }

    {
        let ctx = "caret at start of `**word`";
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open(&mut app, 640., initial);
        place_caret_in_run(&mut fixture, 2, "**word", 0, ctx);
        fixture.append(tail);
        assert_eq!(fixture.plain_text(), expected_plain);

        assert_caret_in_run(
            &mut fixture,
            &ExpectedCaret {
                run_index: 2,
                run_text: "word",
                char_index: 0,
                shift_key: "shift-right",
                shift_expected: "w",
            },
            ctx,
            &mut failures,
        );
    }

    assert!(
        failures.is_empty(),
        "tight list item with nested heading failed:\n{}",
        failures.join("\n")
    );
}

#[gpui::test]
fn tight_list_item_nested_thematic_break_keeps_selection_and_caret_on_append(
    cx: &mut TestAppContext,
) {
    let initial = "- a\n  ***\n  b";
    let tail = " more";
    let expected_plain = "a\n\nb more";
    let selections = [
        ("a", 0usize, "a", 0usize, 1usize),
        ("b", 1usize, "b more", 0usize, 1usize),
    ];
    let mut failures = Vec::new();

    for (needle, run_index, after_text, start_char, end_char) in selections {
        for backwards in [false, true] {
            let dir = if backwards { "backwards" } else { "forwards" };
            let ctx = format!("select `{needle}` ({dir})");
            let mut app = cx.new_app();
            let mut fixture = AppendFixture::open(&mut app, 640., initial);
            assert_eq!(fixture.plain_text(), "a\n\nb");

            select_in_run(&mut fixture, run_index, needle, false, backwards, &ctx);
            fixture.append(tail);
            assert_eq!(fixture.plain_text(), expected_plain);

            assert_selection_in_run(
                &mut fixture,
                &ExpectedSelection {
                    run_index,
                    run_text: after_text,
                    start_char,
                    end_char,
                    expected_copy: needle,
                },
                backwards,
                &ctx,
                &mut failures,
            );
        }
    }

    for (label, run_index, before_text, after_text, shift_expected) in [
        ("caret at `a`@0", 0usize, "a", "a", "a"),
        ("caret at `b`@0", 1usize, "b", "b more", "b"),
    ] {
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open(&mut app, 640., initial);
        place_caret_in_run(&mut fixture, run_index, before_text, 0, label);
        fixture.append(tail);
        assert_eq!(fixture.plain_text(), expected_plain);

        assert_caret_in_run(
            &mut fixture,
            &ExpectedCaret {
                run_index,
                run_text: after_text,
                char_index: 0,
                shift_key: "shift-right",
                shift_expected,
            },
            label,
            &mut failures,
        );
    }

    assert!(
        failures.is_empty(),
        "tight list item with nested thematic break failed:\n{}",
        failures.join("\n")
    );
}

#[gpui::test]
fn paragraph_becoming_table_leading_pipe_caret_stays_at_h1_start(cx: &mut TestAppContext) {
    let initial = "aaa\n\n| h1 | h2 |\n";
    let tail = "| - | - |\n| 1 | 2 |";
    let expected_plain = "aaa\n\nh1\th2\n1\t2";
    let expected_caret = ExpectedCaret {
        run_index: 1,
        run_text: "h1",
        char_index: 0,
        shift_key: "shift-right",
        shift_expected: "h",
    };
    let mut failures = Vec::new();

    {
        let ctx = "collapsed caret before leading `|`";
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open(&mut app, 640., initial);
        assert_eq!(fixture.plain_text(), "aaa\n\n| h1 | h2 |");

        place_caret_in_run(&mut fixture, 1, "| h1 | h2 |", 0, ctx);
        fixture.append(tail);
        assert_eq!(fixture.plain_text(), expected_plain);

        assert_caret_in_run(&mut fixture, &expected_caret, ctx, &mut failures);
    }

    for backwards in [false, true] {
        let dir = if backwards { "backwards" } else { "forwards" };
        let ctx = format!("select leading `|` ({dir})");
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open(&mut app, 640., initial);
        assert_eq!(fixture.plain_text(), "aaa\n\n| h1 | h2 |");

        select_in_run(&mut fixture, 1, "|", false, backwards, &ctx);
        fixture.append(tail);
        assert_eq!(fixture.plain_text(), expected_plain);

        assert_caret_in_run(&mut fixture, &expected_caret, &ctx, &mut failures);
    }

    assert!(
        failures.is_empty(),
        "paragraph becoming table leading pipe failed:\n{}",
        failures.join("\n")
    );
}

#[gpui::test]
fn paragraph_becoming_table_cell_selection_ending_at_pipe_excludes_tab(cx: &mut TestAppContext) {
    let initial = "aaa\n\n| h1 | h2 |\n";
    let tail = "| - | - |\n| 1 | 2 |";
    let expected_plain = "aaa\n\nh1\th2\n1\t2";
    let mut failures = Vec::new();

    for backwards in [false, true] {
        let dir = if backwards { "backwards" } else { "forwards" };
        let ctx = format!("select ` h1 |` ({dir})");
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open(&mut app, 640., initial);
        assert_eq!(fixture.plain_text(), "aaa\n\n| h1 | h2 |");

        select_in_run(&mut fixture, 1, " h1 |", false, backwards, &ctx);
        fixture.append(tail);
        assert_eq!(fixture.plain_text(), expected_plain);

        assert_selection_in_run(
            &mut fixture,
            &ExpectedSelection {
                run_index: 1,
                run_text: "h1",
                start_char: 0,
                end_char: 2,
                expected_copy: "h1",
            },
            backwards,
            &ctx,
            &mut failures,
        );
    }

    assert!(
        failures.is_empty(),
        "paragraph becoming table ` h1 |` selection failed:\n{}",
        failures.join("\n")
    );
}

#[gpui::test]
fn paragraph_becoming_table_trailing_header_pipe_collapses_at_h2_end(cx: &mut TestAppContext) {
    let initial = "aaa\n\n| h1 | h2 |\n";
    let tail = "| - | - |\n| 1 | 2 |";
    let expected_plain = "aaa\n\nh1\th2\n1\t2";
    let mut failures = Vec::new();

    for backwards in [false, true] {
        let dir = if backwards { "backwards" } else { "forwards" };
        let ctx = format!("select trailing ` |` ({dir})");
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open(&mut app, 640., initial);
        assert_eq!(fixture.plain_text(), "aaa\n\n| h1 | h2 |");

        select_in_run(&mut fixture, 1, " |", true, backwards, &ctx);
        fixture.append(tail);
        assert_eq!(fixture.plain_text(), expected_plain);

        assert_caret_in_run(
            &mut fixture,
            &ExpectedCaret {
                run_index: 2,
                run_text: "h2",
                char_index: 2,
                shift_key: "shift-left",
                shift_expected: "2",
            },
            &ctx,
            &mut failures,
        );
    }

    assert!(
        failures.is_empty(),
        "paragraph becoming table trailing header pipe failed:\n{}",
        failures.join("\n")
    );
}

#[gpui::test]
fn paragraph_becoming_setext_heading_keeps_disappearing_ref_label_caret(cx: &mut TestAppContext) {
    let initial = "aaa\n\n[word][id]\n";
    let tail = "===\n\nbbb\n\n[id]: https://x.com";
    let expected_plain = "aaa\n\nword\n\nbbb";
    let mut failures = Vec::new();

    for backwards in [false, true] {
        let dir = if backwards { "backwards" } else { "forwards" };
        let ctx = format!("paragraph -> setext select `[id]` ({dir})");
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open_with_noop_link(&mut app, 640., initial);
        assert_eq!(fixture.plain_text(), "aaa\n\n[word][id]");

        select_in_run(&mut fixture, 1, "[id]", false, backwards, &ctx);
        fixture.append(tail);
        assert_eq!(fixture.plain_text(), expected_plain);

        assert_caret_in_run(
            &mut fixture,
            &ExpectedCaret {
                run_index: 1,
                run_text: "word",
                char_index: 4,
                shift_key: "shift-left",
                shift_expected: "d",
            },
            &ctx,
            &mut failures,
        );
    }

    assert!(
        failures.is_empty(),
        "paragraph becoming setext heading disappearing ref label failed:\n{}",
        failures.join("\n")
    );
}

#[gpui::test]
fn tight_list_becoming_loose_keeps_disappearing_ref_label_caret(cx: &mut TestAppContext) {
    let initial = "- [word][id]\n- bbb\n";
    let tail = "\n  more\n\n[id]: https://x.com";
    let expected_plain = "word\nbbb\n\nmore";
    let mut failures = Vec::new();

    for backwards in [false, true] {
        let dir = if backwards { "backwards" } else { "forwards" };
        let ctx = format!("tight -> loose list select `[id]` ({dir})");
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open_with_noop_link(&mut app, 640., initial);
        assert_eq!(fixture.plain_text(), "[word][id]\nbbb");

        select_in_run(&mut fixture, 0, "[id]", false, backwards, &ctx);
        fixture.append(tail);
        assert_eq!(fixture.plain_text(), expected_plain);

        assert_caret_in_run(
            &mut fixture,
            &ExpectedCaret {
                run_index: 0,
                run_text: "word",
                char_index: 4,
                shift_key: "shift-left",
                shift_expected: "d",
            },
            &ctx,
            &mut failures,
        );
    }

    assert!(
        failures.is_empty(),
        "tight list becoming loose disappearing ref label failed:\n{}",
        failures.join("\n")
    );
}

struct CrlfReferenceCase {
    name: &'static str,
    initial: &'static str,
    tail: &'static str,
    expected_plain_after: &'static str,
    expected_selection: ExpectedSelection,
}

#[gpui::test]
fn crlf_from_character_references_matches_set_text_and_keeps_selection(cx: &mut TestAppContext) {
    let cases = [
        CrlfReferenceCase {
            name: "cr_and_lf_references",
            initial: "&#13;&#10; **word",
            tail: "**",
            expected_plain_after: "\n word",
            expected_selection: ExpectedSelection {
                run_index: 1,
                run_text: " word",
                start_char: 1,
                end_char: 5,
                expected_copy: "word",
            },
        },
        CrlfReferenceCase {
            name: "cr_reference_and_hard_break",
            initial: "&#13;  \n**word",
            tail: "**",
            expected_plain_after: "\nword",
            expected_selection: ExpectedSelection {
                run_index: 1,
                run_text: "word",
                start_char: 0,
                end_char: 4,
                expected_copy: "word",
            },
        },
    ];

    let mut failures = Vec::new();
    for case in &cases {
        let full = format!("{}{}", case.initial, case.tail);
        let set_plain = {
            let mut app = cx.new_app();
            let fixture = AppendFixture::open(&mut app, 640., &full);
            fixture.plain_text()
        };
        assert_eq!(
            set_plain, case.expected_plain_after,
            "{}: set_text must collapse CR+LF to one line break",
            case.name
        );

        for backwards in [false, true] {
            let dir = if backwards { "backwards" } else { "forwards" };
            let ctx = format!("{} ({dir})", case.name);
            let mut app = cx.new_app();
            let mut fixture = AppendFixture::open(&mut app, 640., case.initial);

            select_in_run(&mut fixture, 1, "word", false, backwards, &ctx);
            fixture.append(case.tail);

            let actual_plain = fixture.plain_text();
            if actual_plain != set_plain {
                failures.push(format!(
                    "{ctx}: plain_text after append was {actual_plain:?}, expected set_text {set_plain:?}"
                ));
            }

            assert_selection_in_run(
                &mut fixture,
                &case.expected_selection,
                backwards,
                &ctx,
                &mut failures,
            );
        }
    }

    assert!(
        failures.is_empty(),
        "CRLF from character references failed:\n{}",
        failures.join("\n")
    );
}

// =========================================================================
// Round 8: Collapsed carets in vanished blocks, tight-to-loose lists,
//          empty code blocks, and seeded property test of the general rule
// =========================================================================

#[derive(Clone, Debug)]
struct TextBlock {
    role: Role,
    runs: Vec<TextRunEntry>,
    text: String,
}

#[derive(Clone, Copy, Debug)]
struct BlockLocation<'a> {
    block_index: usize,
    run_index: usize,
    block: &'a TextBlock,
    run_text: &'a str,
}

#[derive(Clone, Copy)]
struct ExpectedBlockCaret {
    non_empty_block_index: usize,
    role: Role,
    run_text: &'static str,
    char_index: usize,
    shift_key: &'static str,
    shift_expected: &'static str,
}

fn document_text_blocks(update: &TreeUpdate) -> Vec<TextBlock> {
    let map: NodeMap<'_> = update.nodes.iter().map(|(id, node)| (*id, node)).collect();
    let doc_id = update
        .nodes
        .iter()
        .find_map(|(id, node)| (node.role() == Role::Document).then_some(*id))
        .expect("expected Role::Document node");
    let mut blocks = Vec::new();
    let mut stack = vec![doc_id];
    while let Some(id) = stack.pop() {
        let node = map[&id];
        let mut runs = Vec::new();
        let mut non_runs = Vec::new();
        for &child in node.children() {
            let child_node = map[&child];
            if child_node.role() == Role::TextRun {
                runs.push((child, child_node.value().unwrap_or_default().to_owned()));
            } else {
                non_runs.push(child);
            }
        }
        if !runs.is_empty() {
            let text: String = runs.iter().map(|(_, t)| t.as_str()).collect();
            blocks.push(TextBlock {
                role: node.role(),
                runs,
                text,
            });
        }
        for child in non_runs.into_iter().rev() {
            stack.push(child);
        }
    }
    blocks
}

fn locate_in_blocks<'a>(
    blocks: &'a [&'a TextBlock],
    pos: TextPosition,
) -> Option<BlockLocation<'a>> {
    for (block_index, block) in blocks.iter().enumerate() {
        for (run_index, (id, run_text)) in block.runs.iter().enumerate() {
            if *id == pos.node {
                return Some(BlockLocation {
                    block_index,
                    run_index,
                    block,
                    run_text,
                });
            }
        }
    }
    None
}

fn describe_block_position(blocks: &[TextBlock], pos: TextPosition) -> String {
    for (block_index, block) in blocks.iter().enumerate() {
        for (run_index, (id, text)) in block.runs.iter().enumerate() {
            if *id == pos.node {
                return format!(
                    "block[{block_index}]({:?})/run[{run_index}]={text:?}@{}",
                    block.role, pos.character_index
                );
            }
        }
    }
    format!("unknown({:?})@{}", pos.node, pos.character_index)
}

fn assert_block_caret(
    fixture: &mut AppendFixture,
    expected: &ExpectedBlockCaret,
    context: &str,
    failures: &mut Vec<String>,
) {
    let copied = fixture.copy_selected();
    if copied.is_some() {
        failures.push(format!(
            "{context}: Copy after append gave {copied:?}, expected None (collapsed caret, never a separator)"
        ));
    }

    let after_snap = fixture.snapshot();
    let all_blocks = document_text_blocks(&after_snap);
    let non_empty: Vec<&TextBlock> = all_blocks.iter().filter(|b| !b.text.is_empty()).collect();
    let expected_block = non_empty
        .get(expected.non_empty_block_index)
        .unwrap_or_else(|| {
            panic!(
                "{context}: expected non-empty block[{}]={:?} in {non_empty:?}",
                expected.non_empty_block_index, expected.run_text
            )
        });
    assert_eq!(
        expected_block.role, expected.role,
        "{context}: unexpected role for non-empty block[{}]",
        expected.non_empty_block_index
    );
    assert_eq!(
        expected_block.runs[0].1, expected.run_text,
        "{context}: unexpected text at non-empty block[{}]",
        expected.non_empty_block_index
    );
    let expected_pos = TextPosition {
        node: expected_block.runs[0].0,
        character_index: expected.char_index,
    };

    match document_text_selection(&after_snap) {
        Some(sel) => {
            if sel.anchor != sel.focus {
                failures.push(format!(
                    "{context}: selection not collapsed after append: anchor={} focus={}",
                    describe_block_position(&all_blocks, sel.anchor),
                    describe_block_position(&all_blocks, sel.focus),
                ));
            }
            if sel.anchor != expected_pos || sel.focus != expected_pos {
                failures.push(format!(
                    "{context}: collapsed caret landed at anchor={} focus={}, expected block[{}]({:?})={:?}@{}",
                    describe_block_position(&all_blocks, sel.anchor),
                    describe_block_position(&all_blocks, sel.focus),
                    expected.non_empty_block_index,
                    expected.role,
                    expected.run_text,
                    expected.char_index,
                ));
            }
        }
        None => failures.push(format!(
            "{context}: missing text_selection after append, expected block[{}]({:?})={:?}@{}",
            expected.non_empty_block_index, expected.role, expected.run_text, expected.char_index
        )),
    }

    fixture.key(expected.shift_key);
    let after_shift = fixture.copy_selected();
    if after_shift.as_deref() != Some(expected.shift_expected) {
        failures.push(format!(
            "{context}: {} + Copy gave {after_shift:?}, expected Some({:?})",
            expected.shift_key, expected.shift_expected
        ));
    }
}

// --- Item 1: Collapsed carets in a vanished block go to the next block's start ---

#[gpui::test]
fn collapsed_caret_in_vanishing_reference_definition_lands_at_next_block_start(
    cx: &mut TestAppContext,
) {
    let initial = "aaa\n\n[a]: ";
    let tail = "https://x.com\n\nbbb";
    let mut failures = Vec::new();

    for char_idx in [0usize, 3, 4] {
        let ctx = format!("vanishing ref def caret @{char_idx}");
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open_with_noop_link(&mut app, 640., initial);
        assert_eq!(fixture.plain_text(), "aaa\n\n[a]:");

        place_caret_in_run(&mut fixture, 1, "[a]:", char_idx, &ctx);
        fixture.append(tail);
        assert_eq!(fixture.plain_text(), "aaa\n\nbbb");

        assert_block_caret(
            &mut fixture,
            &ExpectedBlockCaret {
                non_empty_block_index: 1,
                role: Role::Paragraph,
                run_text: "bbb",
                char_index: 0,
                shift_key: "shift-right",
                shift_expected: "b",
            },
            &ctx,
            &mut failures,
        );
    }

    assert!(
        failures.is_empty(),
        "collapsed caret in vanishing reference definition failed:\n{}",
        failures.join("\n")
    );
}

#[gpui::test]
fn collapsed_caret_in_vanishing_thematic_break_lands_at_next_block_start(cx: &mut TestAppContext) {
    let initial = "aaa\n\n--";
    let tail = "-\n\nbbb";
    let mut failures = Vec::new();

    for char_idx in [0usize, 2] {
        let ctx = format!("vanishing thematic break caret @{char_idx}");
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open(&mut app, 640., initial);
        assert_eq!(fixture.plain_text(), "aaa\n\n--");

        place_caret_in_run(&mut fixture, 1, "--", char_idx, &ctx);
        fixture.append(tail);
        assert_eq!(fixture.plain_text(), "aaa\n\nbbb");

        assert_block_caret(
            &mut fixture,
            &ExpectedBlockCaret {
                non_empty_block_index: 1,
                role: Role::Paragraph,
                run_text: "bbb",
                char_index: 0,
                shift_key: "shift-right",
                shift_expected: "b",
            },
            &ctx,
            &mut failures,
        );
    }

    assert!(
        failures.is_empty(),
        "collapsed caret in vanishing thematic break failed:\n{}",
        failures.join("\n")
    );
}

#[gpui::test]
fn collapsed_caret_in_vanishing_multiline_ref_title_lands_at_next_block_start(
    cx: &mut TestAppContext,
) {
    let initial = "aaa\n\n[x]: https://u.com\n\"title";
    let tail = "\"\n\nccc";
    let ctx = "vanishing multiline ref title caret @0";
    let mut failures = Vec::new();

    let mut fixture = AppendFixture::open_with_noop_link(cx, 640., initial);
    assert_eq!(fixture.plain_text(), "aaa\n\n\"title");

    place_caret_in_run(&mut fixture, 1, "\"title", 0, ctx);
    fixture.append(tail);
    assert_eq!(fixture.plain_text(), "aaa\n\nccc");

    assert_block_caret(
        &mut fixture,
        &ExpectedBlockCaret {
            non_empty_block_index: 1,
            role: Role::Paragraph,
            run_text: "ccc",
            char_index: 0,
            shift_key: "shift-right",
            shift_expected: "c",
        },
        ctx,
        &mut failures,
    );

    assert!(
        failures.is_empty(),
        "collapsed caret in vanishing multiline ref title failed:\n{}",
        failures.join("\n")
    );
}

// --- Item 2: Collapsed carets in a tight list that becomes loose ---

struct TightToLooseCaretCase {
    name: &'static str,
    initial: &'static str,
    tail: &'static str,
    before_plain: &'static str,
    after_plain: &'static str,
    before_run_index: usize,
    before_run_text: &'static str,
    expected_caret: ExpectedBlockCaret,
}

#[gpui::test]
fn collapsed_caret_in_tight_list_becoming_loose_stays_at_item_start(cx: &mut TestAppContext) {
    let cases = [
        TightToLooseCaretCase {
            name: "tight_list_plain_item",
            initial: "aaa\n\n- word\n- bbb\n",
            tail: "\n  more",
            before_plain: "aaa\n\nword\nbbb",
            after_plain: "aaa\n\nword\nbbb\n\nmore",
            before_run_index: 1,
            before_run_text: "word",
            expected_caret: ExpectedBlockCaret {
                non_empty_block_index: 1,
                role: Role::Paragraph,
                run_text: "word",
                char_index: 0,
                shift_key: "shift-right",
                shift_expected: "w",
            },
        },
        TightToLooseCaretCase {
            name: "tight_list_unclosed_strong_item",
            initial: "aaa\n\n- **word\n- bbb\n",
            tail: "**\n\n  more",
            before_plain: "aaa\n\n**word\nbbb",
            after_plain: "aaa\n\n**word\nbbb **\n\nmore",
            before_run_index: 1,
            before_run_text: "**word",
            expected_caret: ExpectedBlockCaret {
                non_empty_block_index: 1,
                role: Role::Paragraph,
                run_text: "**word",
                char_index: 0,
                shift_key: "shift-right",
                shift_expected: "*",
            },
        },
        TightToLooseCaretCase {
            name: "nested_tight_list_becoming_loose",
            initial: "- outer\n  - word\n  - bbb\n",
            tail: "\n    more",
            before_plain: "outer\nword\nbbb",
            after_plain: "outer\nword\nbbb\n\nmore",
            before_run_index: 1,
            before_run_text: "word",
            expected_caret: ExpectedBlockCaret {
                non_empty_block_index: 1,
                role: Role::Paragraph,
                run_text: "word",
                char_index: 0,
                shift_key: "shift-right",
                shift_expected: "w",
            },
        },
        TightToLooseCaretCase {
            name: "task_list_becoming_loose_second_item",
            initial: "aaa\n\n- [x] task1\n- [ ] **task2**\n",
            tail: "\n  more",
            before_plain: "aaa\n\ntask1\ntask2",
            after_plain: "aaa\n\ntask1\ntask2\n\nmore",
            before_run_index: 2,
            before_run_text: "task2",
            expected_caret: ExpectedBlockCaret {
                non_empty_block_index: 2,
                role: Role::Paragraph,
                run_text: "task2",
                char_index: 0,
                shift_key: "shift-right",
                shift_expected: "t",
            },
        },
    ];

    let mut failures = Vec::new();
    for case in &cases {
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open(&mut app, 640., case.initial);
        assert_eq!(
            fixture.plain_text(),
            case.before_plain,
            "{}: unexpected plain_text before append",
            case.name
        );

        place_caret_in_run(
            &mut fixture,
            case.before_run_index,
            case.before_run_text,
            0,
            case.name,
        );
        fixture.append(case.tail);
        assert_eq!(
            fixture.plain_text(),
            case.after_plain,
            "{}: unexpected plain_text after append",
            case.name
        );

        assert_block_caret(&mut fixture, &case.expected_caret, case.name, &mut failures);
    }

    assert!(
        failures.is_empty(),
        "collapsed caret in tight list becoming loose failed:\n{}",
        failures.join("\n")
    );
}

#[gpui::test]
fn collapsed_caret_in_paragraph_becoming_loose_ordered_list_stays_at_item_start(
    cx: &mut TestAppContext,
) {
    let initial = "aaa\n\n1";
    let tail = ". word\n\n2. b";
    let mut failures = Vec::new();

    for char_idx in [0usize, 1] {
        let ctx = format!("paragraph -> loose ordered list caret @{char_idx}");
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open(&mut app, 640., initial);
        assert_eq!(fixture.plain_text(), "aaa\n\n1");

        place_caret_in_run(&mut fixture, 1, "1", char_idx, &ctx);
        fixture.append(tail);
        assert_eq!(fixture.plain_text(), "aaa\n\nword\nb");

        assert_block_caret(
            &mut fixture,
            &ExpectedBlockCaret {
                non_empty_block_index: 1,
                role: Role::Paragraph,
                run_text: "word",
                char_index: 0,
                shift_key: "shift-right",
                shift_expected: "w",
            },
            &ctx,
            &mut failures,
        );
    }

    assert!(
        failures.is_empty(),
        "collapsed caret in paragraph becoming loose ordered list failed:\n{}",
        failures.join("\n")
    );
}

// --- Item 3: Empty code blocks hold no selection end ---

#[gpui::test]
fn collapsed_caret_before_empty_open_code_fence_stays_at_prev_block_end_on_append(
    cx: &mut TestAppContext,
) {
    let initial = "aaa\n\nbbb\n\n```\n";
    let tail = "hello";
    let ctx = "caret at end of `bbb` before open fence + `hello`";
    let mut failures = Vec::new();

    let mut fixture = AppendFixture::open(cx, 640., initial);
    assert_eq!(fixture.plain_text(), "aaa\n\nbbb");

    let before_snap = fixture.snapshot();
    let before_blocks = document_text_blocks(&before_snap);
    let before_non_empty: Vec<&TextBlock> = before_blocks
        .iter()
        .filter(|b| !b.text.is_empty())
        .collect();
    assert_eq!(before_non_empty.len(), 2);
    assert_eq!(before_non_empty[1].role, Role::Paragraph);
    assert_eq!(before_non_empty[1].runs[0].1, "bbb");

    let caret = TextPosition {
        node: before_non_empty[1].runs[0].0,
        character_index: 3,
    };
    assert!(
        fixture.set_a11y_selection(TextSelection {
            anchor: caret,
            focus: caret,
        }),
        "{ctx}: failed to set collapsed caret at `bbb`@3"
    );
    assert_eq!(
        fixture.copy_selected(),
        None,
        "{ctx}: setup caret must be collapsed"
    );

    fixture.append(tail);
    assert_eq!(fixture.plain_text(), "aaa\n\nbbb\n\nhello");

    assert_block_caret(
        &mut fixture,
        &ExpectedBlockCaret {
            non_empty_block_index: 1,
            role: Role::Paragraph,
            run_text: "bbb",
            char_index: 3,
            shift_key: "shift-left",
            shift_expected: "b",
        },
        ctx,
        &mut failures,
    );

    assert!(
        failures.is_empty(),
        "collapsed caret before empty open code fence failed:\n{}",
        failures.join("\n")
    );
}

#[gpui::test]
fn selection_before_empty_open_code_fence_publishes_a11y_focus_in_paragraph_run(
    cx: &mut TestAppContext,
) {
    let initial = "aaa\n\nbbb\n\n```\n";
    let mut failures = Vec::new();

    for (label, anchor_idx, focus_idx, expected_copy) in [
        ("select `bbb` forwards", 0usize, 3usize, Some("bbb")),
        ("select `bbb` backwards", 3usize, 0usize, Some("bbb")),
        ("collapsed caret at `bbb`@3", 3usize, 3usize, None),
    ] {
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open(&mut app, 640., initial);
        assert_eq!(fixture.plain_text(), "aaa\n\nbbb");

        let before_snap = fixture.snapshot();
        let before_blocks = document_text_blocks(&before_snap);
        let before_non_empty: Vec<&TextBlock> = before_blocks
            .iter()
            .filter(|b| !b.text.is_empty())
            .collect();
        assert_eq!(before_non_empty.len(), 2);
        assert_eq!(before_non_empty[1].role, Role::Paragraph);
        assert_eq!(before_non_empty[1].runs[0].1, "bbb");
        let bbb_run = before_non_empty[1].runs[0].0;

        let expected_sel = TextSelection {
            anchor: TextPosition {
                node: bbb_run,
                character_index: anchor_idx,
            },
            focus: TextPosition {
                node: bbb_run,
                character_index: focus_idx,
            },
        };
        assert!(
            fixture.set_a11y_selection(expected_sel),
            "{label}: failed to set selection on `bbb`"
        );
        assert_eq!(
            fixture.copy_selected().as_deref(),
            expected_copy,
            "{label}: unexpected clipboard text"
        );

        let snap = fixture.snapshot();
        let all_blocks = document_text_blocks(&snap);
        match document_text_selection(&snap) {
            Some(sel) if sel == expected_sel => {}
            Some(sel) => failures.push(format!(
                "{label}: a11y text_selection was anchor={} focus={}, expected anchor=block[1](Paragraph)=\"bbb\"@{anchor_idx} focus=block[1](Paragraph)=\"bbb\"@{focus_idx}",
                describe_block_position(&all_blocks, sel.anchor),
                describe_block_position(&all_blocks, sel.focus),
            )),
            None => failures.push(format!(
                "{label}: missing a11y text_selection, expected `bbb` paragraph run"
            )),
        }
    }

    assert!(
        failures.is_empty(),
        "selection before empty open code fence published wrong a11y selection:\n{}",
        failures.join("\n")
    );
}

#[gpui::test]
fn collapsed_caret_in_vanishing_ref_before_empty_code_block_lands_at_following_paragraph(
    cx: &mut TestAppContext,
) {
    let initial = "aaa\n\n[a]: ";
    let tail = "https://x.com\n\n```\n```\n\nbbb";
    let expected = ExpectedBlockCaret {
        non_empty_block_index: 1,
        role: Role::Paragraph,
        run_text: "bbb",
        char_index: 0,
        shift_key: "shift-right",
        shift_expected: "b",
    };
    let mut failures = Vec::new();

    for char_idx in [0usize, 3, 4] {
        let ctx = format!("vanishing ref before empty code block caret @{char_idx}");
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open_with_noop_link(&mut app, 640., initial);
        assert_eq!(fixture.plain_text(), "aaa\n\n[a]:");

        place_caret_in_run(&mut fixture, 1, "[a]:", char_idx, &ctx);
        fixture.append(tail);
        assert_eq!(fixture.plain_text(), "aaa\n\nbbb");

        assert_block_caret(&mut fixture, &expected, &ctx, &mut failures);
    }

    for backwards in [false, true] {
        let dir = if backwards { "backwards" } else { "forwards" };
        let ctx = format!("vanishing ref before empty code block select `[a]:` ({dir})");
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open_with_noop_link(&mut app, 640., initial);
        assert_eq!(fixture.plain_text(), "aaa\n\n[a]:");

        select_in_run(&mut fixture, 1, "[a]:", false, backwards, &ctx);
        fixture.append(tail);
        assert_eq!(fixture.plain_text(), "aaa\n\nbbb");

        assert_block_caret(&mut fixture, &expected, &ctx, &mut failures);
    }

    assert!(
        failures.is_empty(),
        "caret/selection in vanishing ref before empty code block failed:\n{}",
        failures.join("\n")
    );
}

// --- Item 4: Seeded property test of the general selection & caret rule ---

struct Lcg(u64);

impl Lcg {
    fn next_u64(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0
    }

    fn next_usize(&mut self, bound: usize) -> usize {
        debug_assert!(bound > 0);
        ((self.next_u64() >> 16) as usize) % bound
    }
}

fn next_word(counter: &mut usize) -> String {
    let id = *counter;
    *counter += 1;
    format!("w{id:02}x")
}

fn generate_snippet(rng: &mut Lcg, counter: &mut usize, is_last: bool) -> String {
    let kind = rng.next_usize(19);
    match kind {
        0 => {
            let a = next_word(counter);
            let b = next_word(counter);
            format!("{a} {b}")
        }
        1 => {
            let a = next_word(counter);
            let b = next_word(counter);
            if rng.next_usize(2) == 0 {
                format!("# {a} {b}")
            } else {
                format!("## {a}")
            }
        }
        2 => {
            let a = next_word(counter);
            let b = next_word(counter);
            if rng.next_usize(2) == 0 {
                format!("{a} {b}\n===")
            } else {
                format!("{a}\n---")
            }
        }
        3 => {
            let a = next_word(counter);
            let b = next_word(counter);
            format!("- {a}\n- {b}")
        }
        4 => {
            let a = next_word(counter);
            let b = next_word(counter);
            let c = next_word(counter);
            format!("- {a}\n- {b}\n\n  {c}")
        }
        5 => {
            let a = next_word(counter);
            let b = next_word(counter);
            format!("1. {a}\n\n2. {b}")
        }
        6 => {
            let a = next_word(counter);
            let b = next_word(counter);
            let c = next_word(counter);
            let d = next_word(counter);
            format!("- {a}\n  - {b}\n  - {c}\n\n    {d}")
        }
        7 => {
            let a = next_word(counter);
            let b = next_word(counter);
            let c = next_word(counter);
            format!("- {a}\n  ~~~\n  {b}\n  ~~~\n  {c}")
        }
        8 => {
            let a = next_word(counter);
            let b = next_word(counter);
            if rng.next_usize(2) == 0 {
                let c = next_word(counter);
                format!("- {a}\n  # {b}\n  {c}")
            } else {
                format!("- {a}\n  ***\n  {b}")
            }
        }
        9 => {
            let a = next_word(counter);
            let b = next_word(counter);
            let c = next_word(counter);
            format!("- [x] {a}\n- [ ] **{b}**\n\n  {c}")
        }
        10 => {
            let a = next_word(counter);
            let b = next_word(counter);
            format!("> {a}\n>\n> {b}")
        }
        11 => {
            let a = next_word(counter);
            let b = next_word(counter);
            format!("```\n{a}\n{b}\n```")
        }
        12 => {
            if is_last && rng.next_usize(2) == 0 {
                "```\n".to_owned()
            } else {
                "```\n```".to_owned()
            }
        }
        13 => {
            let a = next_word(counter);
            let b = next_word(counter);
            let c = next_word(counter);
            let d = next_word(counter);
            format!("| {a} | {b} |\n| - | - |\n| {c} | {d} |")
        }
        14 => {
            let a = next_word(counter);
            let b = next_word(counter);
            format!("| | {a} |\n| - | - |\n| | {b} |")
        }
        15 => {
            let a = next_word(counter);
            let r = rng.next_usize(2);
            format!("[{a}][ref{r}]")
        }
        16 => {
            let a = next_word(counter);
            let r = rng.next_usize(2);
            if rng.next_usize(2) == 0 {
                format!("[ref{r}]: https://x.com/{a}")
            } else {
                let b = next_word(counter);
                format!("[ref{r}]: https://x.com/{a}\n\"{b} title\"")
            }
        }
        17 => {
            if rng.next_usize(2) == 0 {
                "---".to_owned()
            } else {
                "***".to_owned()
            }
        }
        _ => {
            let a = next_word(counter);
            let b = next_word(counter);
            if rng.next_usize(2) == 0 {
                format!("**{a}** *{b}*")
            } else {
                let c = next_word(counter);
                format!("- **{a}\n- {b}\n**\n\n  {c}")
            }
        }
    }
}

fn generate_document(rng: &mut Lcg) -> String {
    let count = 2 + rng.next_usize(4);
    let mut counter = 0usize;
    let mut parts = Vec::with_capacity(count);
    for idx in 0..count {
        parts.push(generate_snippet(rng, &mut counter, idx + 1 == count));
    }
    parts.join("\n\n")
}

fn collect_word_tokens(text: &str) -> HashSet<&str> {
    let mut tokens = HashSet::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i + 4 <= bytes.len() {
        if bytes[i] == b'w'
            && bytes[i + 1].is_ascii_digit()
            && bytes[i + 2].is_ascii_digit()
            && bytes[i + 3] == b'x'
        {
            tokens.insert(&text[i..i + 4]);
            i += 4;
        } else {
            i += 1;
        }
    }
    tokens
}

fn is_at_block_start(loc: BlockLocation<'_>, pos: TextPosition) -> bool {
    loc.run_index == 0 && pos.character_index == 0
}

fn is_at_block_end(loc: BlockLocation<'_>, pos: TextPosition) -> bool {
    loc.run_index + 1 == loc.block.runs.len() && pos.character_index == loc.run_text.chars().count()
}

fn check_no_empty_a11y_run(
    snap: &TreeUpdate,
    phase: &str,
    header: &str,
    failures: &mut Vec<String>,
) -> Option<TextSelection> {
    let all_blocks = document_text_blocks(snap);
    let has_non_empty = all_blocks.iter().any(|b| !b.text.is_empty());
    let sel = document_text_selection(snap);
    match sel {
        Some(sel) => {
            let runs = document_text_runs(snap);
            for (end_name, pos) in [("anchor", sel.anchor), ("focus", sel.focus)] {
                match runs.iter().find(|(id, _)| *id == pos.node) {
                    Some((_, text)) if !text.is_empty() => {}
                    Some((_, _)) => failures.push(format!(
                        "{header} | (c) {phase}: a11y text_selection.{end_name} named an empty run: {}",
                        describe_block_position(&all_blocks, pos),
                    )),
                    None => failures.push(format!(
                        "{header} | (c) {phase}: a11y text_selection.{end_name} referenced missing node {:?}",
                        pos.node,
                    )),
                }
            }
        }
        None if has_non_empty => {
            failures.push(format!(
                "{header} | (c) {phase}: missing a11y text_selection despite non-empty document"
            ));
        }
        None => {}
    }
    sel
}

#[derive(Clone, Copy)]
enum PropertySelectionMode {
    Caret,
    Forwards,
    Backwards,
}

impl PropertySelectionMode {
    fn label(self) -> &'static str {
        match self {
            Self::Caret => "caret",
            Self::Forwards => "forwards",
            Self::Backwards => "backwards",
        }
    }
}

#[gpui::test]
fn property_append_preserves_caret_block_order_no_new_separators_and_no_empty_a11y_run(
    cx: &mut TestAppContext,
) {
    const SEED: u64 = 0x8608_5EED_4A11_C0DE;
    const TARGET_CASES: usize = 300;
    const MAX_ATTEMPTS: usize = 2_000;
    const MAX_REPORTED_FAILURES: usize = 20;

    let mut rng = Lcg(SEED);
    let mut fixture = AppendFixture::open_with_noop_link(cx, 640., "");
    let copy_key = {
        let os = fixture.visual.read(|cx| cx.platform_info().os);
        Keystroke::parse_with_os(&format!("{PRIMARY}-c"), os)
            .expect("valid copy keystroke")
            .with_simulated_ime()
    };
    let mut cases_run = 0usize;
    let mut total_failures = 0usize;
    let mut reported: Vec<String> = Vec::new();

    let mut record = |msg: String| {
        total_failures += 1;
        if reported.len() < MAX_REPORTED_FAILURES {
            reported.push(msg);
        }
    };

    for _ in 0..MAX_ATTEMPTS {
        if cases_run >= TARGET_CASES {
            break;
        }
        let doc = generate_document(&mut rng);
        let splits: Vec<usize> = doc.char_indices().skip(1).map(|(idx, _)| idx).collect();
        if splits.is_empty() {
            continue;
        }
        let split = splits[rng.next_usize(splits.len())];
        let prefix = &doc[..split];
        let suffix = &doc[split..];

        fixture.set_text(prefix);
        let before_snap = fixture.snapshot();
        let before_all = document_text_blocks(&before_snap);
        let before_non_empty: Vec<&TextBlock> =
            before_all.iter().filter(|b| !b.text.is_empty()).collect();
        if before_non_empty.is_empty() {
            continue;
        }

        let case_id = cases_run;
        cases_run += 1;

        let mode = match rng.next_usize(4) {
            0 | 1 => PropertySelectionMode::Caret,
            2 => PropertySelectionMode::Forwards,
            _ => PropertySelectionMode::Backwards,
        };

        // Pick a non-empty block (bias half the time toward the last two blocks,
        // where append transformations are concentrated).
        let block_idx = if before_non_empty.len() > 2 && rng.next_usize(2) == 0 {
            before_non_empty.len() - 1 - rng.next_usize(2)
        } else {
            rng.next_usize(before_non_empty.len())
        };
        let picked_block = before_non_empty[block_idx];
        let non_empty_runs: Vec<(usize, &(NodeId, String))> = picked_block
            .runs
            .iter()
            .enumerate()
            .filter(|(_, (_, text))| !text.is_empty())
            .collect();
        let (_, (run_id, run_text)) = non_empty_runs[rng.next_usize(non_empty_runs.len())];
        let run_chars = run_text.chars().count();

        let (sel_to_set, before_min_block, before_max_block) = match mode {
            PropertySelectionMode::Caret => {
                let char_idx = match rng.next_usize(4) {
                    0 => 0,
                    1 => run_chars,
                    _ => rng.next_usize(run_chars + 1),
                };
                let pos = TextPosition {
                    node: *run_id,
                    character_index: char_idx,
                };
                (
                    TextSelection {
                        anchor: pos,
                        focus: pos,
                    },
                    block_idx,
                    block_idx,
                )
            }
            PropertySelectionMode::Forwards | PropertySelectionMode::Backwards => {
                let cross_block = before_non_empty.len() > 1 && rng.next_usize(5) == 0;
                let (start_pos, end_pos, min_b, max_b) = if cross_block {
                    let b1 = rng.next_usize(before_non_empty.len() - 1);
                    let b2 = b1 + 1 + rng.next_usize(before_non_empty.len() - 1 - b1);
                    let r1 = before_non_empty[b1]
                        .runs
                        .iter()
                        .find(|(_, t)| !t.is_empty())
                        .unwrap();
                    let r2 = before_non_empty[b2]
                        .runs
                        .iter()
                        .rfind(|(_, t)| !t.is_empty())
                        .unwrap();
                    let c1 = rng.next_usize(r1.1.chars().count());
                    let c2 = 1 + rng.next_usize(r2.1.chars().count());
                    (
                        TextPosition {
                            node: r1.0,
                            character_index: c1,
                        },
                        TextPosition {
                            node: r2.0,
                            character_index: c2,
                        },
                        b1,
                        b2,
                    )
                } else {
                    let a = rng.next_usize(run_chars);
                    let b = a + 1 + rng.next_usize(run_chars - a);
                    (
                        TextPosition {
                            node: *run_id,
                            character_index: a,
                        },
                        TextPosition {
                            node: *run_id,
                            character_index: b,
                        },
                        block_idx,
                        block_idx,
                    )
                };
                let sel = if matches!(mode, PropertySelectionMode::Forwards) {
                    TextSelection {
                        anchor: start_pos,
                        focus: end_pos,
                    }
                } else {
                    TextSelection {
                        anchor: end_pos,
                        focus: start_pos,
                    }
                };
                (sel, min_b, max_b)
            }
        };

        let header = format!(
            "seed=0x{SEED:016x} case={case_id} mode={} split={split} prefix={prefix:?} suffix={suffix:?} before_sel=({} -> {})",
            mode.label(),
            describe_block_position(&before_all, sel_to_set.anchor),
            describe_block_position(&before_all, sel_to_set.focus),
        );

        assert!(
            fixture.set_a11y_selection_immediate(sel_to_set),
            "{header}: set_a11y_selection failed"
        );
        let before_copy = fixture.copy_selected_fast(&copy_key).unwrap_or_default();

        fixture.append(suffix);

        let after_snap = fixture.snapshot();
        let after_all = document_text_blocks(&after_snap);
        let after_non_empty: Vec<&TextBlock> =
            after_all.iter().filter(|b| !b.text.is_empty()).collect();
        let after_copy = fixture.copy_selected_fast(&copy_key).unwrap_or_default();

        let mut case_failures = Vec::new();
        // (c) Selection published to accessibility never names an empty run.
        let after_sel =
            check_no_empty_a11y_run(&after_snap, "after-append", &header, &mut case_failures);

        // (a) A caret never lands in a block before the block that held it,
        // unless that block vanished and none follows.
        if matches!(mode, PropertySelectionMode::Caret) {
            if !after_copy.is_empty() {
                case_failures.push(format!(
                    "{header} | (a)/(b): collapsed caret became non-empty selection {after_copy:?}"
                ));
            }
            if let Some(sel) = after_sel {
                if sel.anchor != sel.focus {
                    case_failures.push(format!(
                        "{header} | (a): collapsed caret split into anchor={} focus={}",
                        describe_block_position(&after_all, sel.anchor),
                        describe_block_position(&after_all, sel.focus),
                    ));
                }
                if let Some(loc) = locate_in_blocks(&after_non_empty, sel.focus) {
                    if before_min_block < after_non_empty.len() {
                        if loc.block_index < before_min_block {
                            case_failures.push(format!(
                                "{header} | (a): caret jumped backward from non-empty block[{before_min_block}] to block[{}]={} (following blocks exist: {})",
                                loc.block_index,
                                describe_block_position(&after_all, sel.focus),
                                after_non_empty.len(),
                            ));
                        }
                    } else if !after_non_empty.is_empty() {
                        let last = after_non_empty.len() - 1;
                        if loc.block_index != last || !is_at_block_end(loc, sel.focus) {
                            case_failures.push(format!(
                                "{header} | (a): caret in vanished final block landed at {} instead of end of preceding block[{last}]",
                                describe_block_position(&after_all, sel.focus),
                            ));
                        }
                    }
                }
            }
        }

        // (b) A selection never gains a block separator (\n\n, \n, \t) that it did not have.
        if before_copy.is_empty() {
            if !after_copy.is_empty() {
                case_failures.push(format!(
                    "{header} | (b): empty selection gained text {after_copy:?}"
                ));
            }
        } else if !after_copy.is_empty() {
            let gained_leading =
                !before_copy.starts_with(['\n', '\t']) && after_copy.starts_with(['\n', '\t']);
            let gained_trailing =
                !before_copy.ends_with(['\n', '\t']) && after_copy.ends_with(['\n', '\t']);
            if gained_leading || gained_trailing {
                case_failures.push(format!(
                    "{header} | (b): selection gained boundary separator: before_copy={before_copy:?} -> after_copy={after_copy:?}"
                ));
            }

            let mut boundary_sep_violation = false;
            let mut single_block_split = false;
            let mut internal_table_tab = false;
            if let Some(sel) = after_sel
                && sel.anchor != sel.focus
                && let (Some(a_loc), Some(f_loc)) = (
                    locate_in_blocks(&after_non_empty, sel.anchor),
                    locate_in_blocks(&after_non_empty, sel.focus),
                )
            {
                let a_ord = (
                    a_loc.block_index,
                    a_loc.run_index,
                    sel.anchor.character_index,
                );
                let f_ord = (
                    f_loc.block_index,
                    f_loc.run_index,
                    sel.focus.character_index,
                );
                let ((min_loc, min_pos), (max_loc, max_pos)) = if a_ord <= f_ord {
                    ((a_loc, sel.anchor), (f_loc, sel.focus))
                } else {
                    ((f_loc, sel.focus), (a_loc, sel.anchor))
                };
                if min_loc.block_index != max_loc.block_index {
                    if is_at_block_end(min_loc, min_pos) || is_at_block_start(max_loc, max_pos) {
                        boundary_sep_violation = true;
                        case_failures.push(format!(
                            "{header} | (b): selection end sits on inter-block separator: min={} max={} before_copy={before_copy:?} after_copy={after_copy:?}",
                            describe_block_position(&after_all, min_pos),
                            describe_block_position(&after_all, max_pos),
                        ));
                    }
                    let before_tokens = collect_word_tokens(&before_copy);
                    let after_tokens = collect_word_tokens(&after_copy);
                    let valid_internal = !gained_leading
                        && !gained_trailing
                        && !boundary_sep_violation
                        && after_tokens.is_subset(&before_tokens);
                    if valid_internal && before_min_block == before_max_block {
                        single_block_split = true;
                    }
                    if valid_internal
                        && (matches!(max_loc.block.role, Role::Cell | Role::ColumnHeader)
                            || matches!(min_loc.block.role, Role::Cell | Role::ColumnHeader))
                    {
                        internal_table_tab = true;
                    }
                }
            }

            for sep in ["\n\n", "\n", "\t"] {
                let allowed = if sep == "\t" {
                    single_block_split || internal_table_tab
                } else {
                    single_block_split
                };
                if !allowed && after_copy.contains(sep) && !before_copy.contains(sep) {
                    case_failures.push(format!(
                        "{header} | (b): selection gained separator {sep:?}: before_copy={before_copy:?} -> after_copy={after_copy:?}"
                    ));
                    break;
                }
            }
        }

        for msg in case_failures {
            record(msg);
        }
    }

    assert_eq!(
        cases_run, TARGET_CASES,
        "property test ran only {cases_run}/{TARGET_CASES} valid cases"
    );
    assert!(
        total_failures == 0,
        "seeded property test (seed=0x{SEED:016x}) found {total_failures} violation(s) across {cases_run} cases (showing first {}):\n{}",
        reported.len(),
        reported.join("\n")
    );
}

// =========================================================================
// Round 10: Leading reference definition titles completed by append, and
//           exclusive selection ends inside merged characters moving outward
// =========================================================================

type TextRunNodes<'a> = Vec<(NodeId, &'a Node)>;

fn a11y_contains_role(shape: &A11yShape, role: Role) -> bool {
    shape.role == role
        || shape
            .children
            .iter()
            .any(|child| a11y_contains_role(child, role))
}

fn compare_snapshots(
    actual: &ViewSnapshot,
    expected: &ViewSnapshot,
    context: &str,
    failures: &mut Vec<String>,
) {
    if actual.text != expected.text {
        failures.push(format!(
            "{context}: text() was {:?}, expected {:?}",
            actual.text, expected.text
        ));
    }
    if actual.plain_text != expected.plain_text {
        failures.push(format!(
            "{context}: plain_text() was {:?}, expected {:?}",
            actual.plain_text, expected.plain_text
        ));
    }
    if actual.links != expected.links {
        failures.push(format!(
            "{context}: links were {:?}, expected {:?}",
            actual.links, expected.links
        ));
    }
    if actual.a11y != expected.a11y {
        failures.push(format!(
            "{context}: accessibility tree mismatch:\n  actual:   {:?}\n  expected: {:?}",
            actual.a11y, expected.a11y
        ));
    }
}

struct LeadingRefTitleCase {
    name: &'static str,
    initial: &'static str,
    complete_title: &'static str,
    append_link: &'static str,
    expected_plain_after_link: &'static str,
    expected_links_after_link: &'static [(&'static str, &'static str)],
}

fn run_leading_ref_title_cases(
    cx: &mut TestAppContext,
    cases: &[LeadingRefTitleCase],
) -> Vec<String> {
    let mut failures = Vec::new();
    let mut expected_fixture = AppendFixture::open_with_noop_link(cx, 640., "");

    for case in cases {
        let after_title_source = format!("{}{}", case.initial, case.complete_title);
        let after_link_source = format!("{after_title_source}{}", case.append_link);

        expected_fixture.set_text(&after_title_source);
        let expected_after_title = capture_snapshot(
            &mut expected_fixture,
            &format!("{}: set_text after title", case.name),
        );
        assert_eq!(
            expected_after_title.plain_text, "",
            "{}: set_text after title must consume the title line",
            case.name
        );
        assert!(
            !a11y_contains_role(&expected_after_title.a11y, Role::Paragraph),
            "{}: set_text after title must not publish a Paragraph",
            case.name
        );
        assert!(
            expected_after_title.links.is_empty(),
            "{}: set_text after title must have no links",
            case.name
        );

        expected_fixture.set_text(&after_link_source);
        let expected_after_link = capture_snapshot(
            &mut expected_fixture,
            &format!("{}: set_text after link", case.name),
        );
        assert_eq!(
            expected_after_link.plain_text, case.expected_plain_after_link,
            "{}: set_text after link plain_text mismatch",
            case.name
        );
        let expected_links: LinkList = case
            .expected_links_after_link
            .iter()
            .map(|(label, url)| (Some((*label).to_owned()), Some((*url).to_owned())))
            .collect();
        assert_eq!(
            expected_after_link.links, expected_links,
            "{}: set_text after link links mismatch",
            case.name
        );

        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open_with_noop_link(&mut app, 640., "");
        fixture.set_text(case.initial);
        assert!(
            !fixture.plain_text().is_empty(),
            "{}: setup initial source must show the unfinished title line as a paragraph",
            case.name
        );

        fixture.append(case.complete_title);
        let actual_after_title = capture_snapshot(
            &mut fixture,
            &format!("{}: append complete_title", case.name),
        );
        compare_snapshots(
            &actual_after_title,
            &expected_after_title,
            &format!("{} after append({:?})", case.name, case.complete_title),
            &mut failures,
        );
        if a11y_contains_role(&actual_after_title.a11y, Role::Paragraph) {
            failures.push(format!(
                "{} after append({:?}): title line was still shown as a Paragraph",
                case.name, case.complete_title
            ));
        }

        fixture.append(case.append_link);
        let actual_after_link =
            capture_snapshot(&mut fixture, &format!("{}: append link", case.name));
        compare_snapshots(
            &actual_after_link,
            &expected_after_link,
            &format!("{} after append({:?})", case.name, case.append_link),
            &mut failures,
        );
    }

    failures
}

#[gpui::test]
fn append_leading_ref_def_title_delimiters_match_set_text(cx: &mut TestAppContext) {
    let cases = [
        LeadingRefTitleCase {
            name: "double_quote_title",
            initial: "[r0]: https://x.com/b\n\"tit",
            complete_title: "le\"",
            append_link: "\n\n[w][r0]",
            expected_plain_after_link: "w",
            expected_links_after_link: &[("w", "https://x.com/b")],
        },
        LeadingRefTitleCase {
            name: "single_quote_title",
            initial: "[r0]: https://x.com/b\n'tit",
            complete_title: "le'",
            append_link: "\n\n[w][r0]",
            expected_plain_after_link: "w",
            expected_links_after_link: &[("w", "https://x.com/b")],
        },
        LeadingRefTitleCase {
            name: "paren_title",
            initial: "[r0]: https://x.com/b\n(tit",
            complete_title: "le)",
            append_link: "\n\n[w][r0]",
            expected_plain_after_link: "w",
            expected_links_after_link: &[("w", "https://x.com/b")],
        },
    ];

    let failures = run_leading_ref_title_cases(cx, &cases);
    assert!(
        failures.is_empty(),
        "leading reference definition title completion failed:\n{}",
        failures.join("\n")
    );
}

#[gpui::test]
fn append_two_leading_ref_defs_and_leading_blank_lines_match_set_text(cx: &mut TestAppContext) {
    let cases = [
        LeadingRefTitleCase {
            name: "two_leading_defs_adjacent",
            initial: "[r0]: https://x.com/a\n[r1]: https://x.com/b\n\"tit",
            complete_title: "le\"",
            append_link: "\n\n[v][r0] [w][r1]",
            expected_plain_after_link: "v w",
            expected_links_after_link: &[("v", "https://x.com/a"), ("w", "https://x.com/b")],
        },
        LeadingRefTitleCase {
            name: "two_leading_defs_separated_by_blank_line",
            initial: "[r0]: https://x.com/a\n\n[r1]: https://x.com/b\n'tit",
            complete_title: "le'",
            append_link: "\n\n[v][r0] [w][r1]",
            expected_plain_after_link: "v w",
            expected_links_after_link: &[("v", "https://x.com/a"), ("w", "https://x.com/b")],
        },
        LeadingRefTitleCase {
            name: "two_leading_defs_first_has_title_second_completes",
            initial: "[r0]: https://x.com/a \"first\"\n[r1]: https://x.com/b\n(tit",
            complete_title: "le)",
            append_link: "\n\n[v][r0] [w][r1]",
            expected_plain_after_link: "v w",
            expected_links_after_link: &[("v", "https://x.com/a"), ("w", "https://x.com/b")],
        },
        LeadingRefTitleCase {
            name: "leading_blank_lines_double_quote",
            initial: "\n\n[r0]: https://x.com/b\n\"tit",
            complete_title: "le\"",
            append_link: "\n\n[w][r0]",
            expected_plain_after_link: "w",
            expected_links_after_link: &[("w", "https://x.com/b")],
        },
        LeadingRefTitleCase {
            name: "leading_whitespace_blank_lines_single_quote",
            initial: "   \n\n[r0]: https://x.com/b\n'tit",
            complete_title: "le'",
            append_link: "\n\n[w][r0]",
            expected_plain_after_link: "w",
            expected_links_after_link: &[("w", "https://x.com/b")],
        },
        LeadingRefTitleCase {
            name: "leading_crlf_blank_lines_paren",
            initial: "\r\n\r\n[r0]: https://x.com/b\r\n(tit",
            complete_title: "le)",
            append_link: "\r\n\r\n[w][r0]",
            expected_plain_after_link: "w",
            expected_links_after_link: &[("w", "https://x.com/b")],
        },
    ];

    let failures = run_leading_ref_title_cases(cx, &cases);
    assert!(
        failures.is_empty(),
        "two leading reference definitions / leading blank lines failed:\n{}",
        failures.join("\n")
    );
}

#[gpui::test]
fn append_leading_ref_def_char_stream_and_every_byte_split_match_set_text(cx: &mut TestAppContext) {
    let source = "[r0]: https://x.com/b\n\"title\"\n\n[w][r0]";
    let mut reference = AppendFixture::open_with_noop_link(cx, 640., source);
    let expected_full = capture_snapshot(&mut reference, "leading_ref_def full set_text");
    assert_eq!(expected_full.plain_text, "w");
    assert_eq!(
        expected_full.links,
        vec![(Some("w".to_owned()), Some("https://x.com/b".to_owned()))]
    );

    let mut stream_failures = Vec::new();
    let mut split_failures = Vec::new();

    // 1. Streamed one character at a time, comparing with set_text after every character.
    let mut stream_app = cx.new_app();
    let mut stream = AppendFixture::open_with_noop_link(&mut stream_app, 640., "");
    for (idx, ch) in source.char_indices() {
        let end = idx + ch.len_utf8();
        let piece = &source[idx..end];
        let prefix = &source[..end];
        stream.append(piece);
        reference.set_text(prefix);

        let actual = capture_snapshot(&mut stream, &format!("char stream step {end} ({piece:?})"));
        let expected =
            capture_snapshot(&mut reference, &format!("char stream set_text step {end}"));
        compare_snapshots(
            &actual,
            &expected,
            &format!("char stream after byte {end} ({prefix:?})"),
            &mut stream_failures,
        );
    }

    // 2. Split at every byte boundary: both set_text(prefix)+append(suffix)
    //    and set_text("")+append(prefix)+append(suffix).
    let mut split_app = cx.new_app();
    let mut split_fixture = AppendFixture::open_with_noop_link(&mut split_app, 640., "");
    for split in 1..source.len() {
        assert!(
            source.is_char_boundary(split),
            "source is ASCII so byte {split} must be a char boundary"
        );
        let prefix = &source[..split];
        let suffix = &source[split..];

        split_fixture.set_text(prefix);
        split_fixture.append(suffix);
        let actual = capture_snapshot(
            &mut split_fixture,
            &format!("set_text+append split @{split}"),
        );
        compare_snapshots(
            &actual,
            &expected_full,
            &format!("set_text({prefix:?}) + append({suffix:?})"),
            &mut split_failures,
        );

        split_fixture.set_text("");
        split_fixture.append(prefix);
        split_fixture.append(suffix);
        let actual_two =
            capture_snapshot(&mut split_fixture, &format!("append+append split @{split}"));
        compare_snapshots(
            &actual_two,
            &expected_full,
            &format!("append({prefix:?}) + append({suffix:?})"),
            &mut split_failures,
        );
    }

    assert!(
        stream_failures.is_empty() && split_failures.is_empty(),
        "leading reference definition stream / byte-split equivalence failed \
         ({} char-stream failure(s), {} byte-split failure(s)):\n--- char stream (first 4) ---\n{}\n--- byte splits (first 4) ---\n{}",
        stream_failures.len(),
        split_failures.len(),
        stream_failures
            .iter()
            .take(4)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n"),
        split_failures
            .iter()
            .take(4)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n"),
    );
}

fn block_text_run_nodes<'a>(
    snap: &'a TreeUpdate,
    non_empty_block_index: usize,
) -> TextRunNodes<'a> {
    let map: NodeMap<'_> = snap.nodes.iter().map(|(id, node)| (*id, node)).collect();
    let doc_id = snap
        .nodes
        .iter()
        .find_map(|(id, node)| (node.role() == Role::Document).then_some(*id))
        .expect("expected Role::Document node");
    let mut non_empty_blocks = Vec::new();
    let mut stack = vec![doc_id];
    while let Some(id) = stack.pop() {
        let node = map[&id];
        let mut runs = Vec::new();
        let mut non_runs = Vec::new();
        for &child in node.children() {
            let child_node = map[&child];
            if child_node.role() == Role::TextRun {
                runs.push((child, child_node));
            } else {
                non_runs.push(child);
            }
        }
        if runs
            .iter()
            .any(|(_, run)| !run.value().unwrap_or_default().is_empty())
        {
            non_empty_blocks.push(runs);
        }
        for child in non_runs.into_iter().rev() {
            stack.push(child);
        }
    }
    non_empty_blocks
        .into_iter()
        .nth(non_empty_block_index)
        .unwrap_or_else(|| panic!("missing non-empty block[{non_empty_block_index}]"))
}

fn text_position_at_byte(
    runs: &[(NodeId, &Node)],
    target_byte: usize,
    context: &str,
) -> TextPosition {
    let mut byte = 0usize;
    for &(id, node) in runs {
        let lengths = node.character_lengths();
        for (slot, &len) in lengths.iter().enumerate() {
            if byte == target_byte {
                return TextPosition {
                    node: id,
                    character_index: slot,
                };
            }
            byte += usize::from(len);
        }
        if byte == target_byte {
            return TextPosition {
                node: id,
                character_index: lengths.len(),
            };
        }
    }
    panic!(
        "{context}: byte offset {target_byte} did not land on a published TextRun boundary (total bytes={byte})"
    );
}

struct SelectionMergeCase {
    name: &'static str,
    initial: &'static str,
    tail: &'static str,
    before_plain: &'static str,
    after_plain: &'static str,
    start_block: usize,
    before_start_byte: usize,
    after_start_byte: usize,
    end_block: usize,
    before_end_byte: usize,
    after_end_byte: usize,
    before_copy: &'static str,
    after_copy: &'static str,
}

fn run_selection_merge_cases(cx: &mut TestAppContext, cases: &[SelectionMergeCase]) -> Vec<String> {
    let mut failures = Vec::new();

    for case in cases {
        for backwards in [false, true] {
            let dir = if backwards { "backwards" } else { "forwards" };
            let ctx = format!("{} ({dir})", case.name);
            let mut app = cx.new_app();
            let mut fixture = AppendFixture::open(&mut app, 640., case.initial);
            assert_eq!(
                fixture.plain_text(),
                case.before_plain,
                "{ctx}: unexpected plain_text before append"
            );

            let before_snap = fixture.snapshot();
            let before_start_runs = block_text_run_nodes(&before_snap, case.start_block);
            let before_end_runs = block_text_run_nodes(&before_snap, case.end_block);
            let start_pos = text_position_at_byte(&before_start_runs, case.before_start_byte, &ctx);
            let end_pos = text_position_at_byte(&before_end_runs, case.before_end_byte, &ctx);
            let setup_sel = if backwards {
                TextSelection {
                    anchor: end_pos,
                    focus: start_pos,
                }
            } else {
                TextSelection {
                    anchor: start_pos,
                    focus: end_pos,
                }
            };
            assert!(
                fixture.set_a11y_selection(setup_sel),
                "{ctx}: failed to set setup selection"
            );
            assert_eq!(
                fixture.copy_selected().as_deref(),
                Some(case.before_copy),
                "{ctx}: setup Copy mismatch"
            );

            fixture.append(case.tail);
            assert_eq!(
                fixture.plain_text(),
                case.after_plain,
                "{ctx}: unexpected plain_text after append"
            );

            let copied = fixture.copy_selected();
            if copied.as_deref() != Some(case.after_copy) {
                failures.push(format!(
                    "{ctx}: Copy after append gave {copied:?}, expected Some({:?})",
                    case.after_copy
                ));
            }

            let after_snap = fixture.snapshot();
            let after_blocks = document_text_blocks(&after_snap);
            let after_start_runs = block_text_run_nodes(&after_snap, case.start_block);
            let after_end_runs = block_text_run_nodes(&after_snap, case.end_block);
            let expected_start =
                text_position_at_byte(&after_start_runs, case.after_start_byte, &ctx);
            let expected_end = text_position_at_byte(&after_end_runs, case.after_end_byte, &ctx);
            let expected_sel = if backwards {
                TextSelection {
                    anchor: expected_end,
                    focus: expected_start,
                }
            } else {
                TextSelection {
                    anchor: expected_start,
                    focus: expected_end,
                }
            };

            match document_text_selection(&after_snap) {
                Some(actual_sel) => {
                    if actual_sel != expected_sel {
                        failures.push(format!(
                            "{ctx}: a11y text_selection was anchor={} focus={}, expected anchor={} focus={}",
                            describe_block_position(&after_blocks, actual_sel.anchor),
                            describe_block_position(&after_blocks, actual_sel.focus),
                            describe_block_position(&after_blocks, expected_sel.anchor),
                            describe_block_position(&after_blocks, expected_sel.focus),
                        ));
                    }
                    // Verify the published a11y selection resolves to the exact same text as Copy.
                    assert!(
                        fixture.set_a11y_selection(actual_sel),
                        "{ctx}: published a11y text_selection failed to round-trip"
                    );
                    let a11y_copied = fixture.copy_selected();
                    if a11y_copied != copied {
                        failures.push(format!(
                            "{ctx}: a11y selection copied {a11y_copied:?}, disagreeing with Copy {copied:?}"
                        ));
                    }
                }
                None => failures.push(format!(
                    "{ctx}: missing a11y text_selection after append, expected anchor={} focus={}",
                    describe_block_position(&after_blocks, expected_sel.anchor),
                    describe_block_position(&after_blocks, expected_sel.focus),
                )),
            }
        }
    }

    failures
}

#[gpui::test]
fn append_cross_block_selection_end_inside_merged_character_moves_outward(cx: &mut TestAppContext) {
    let cases = [
        SelectionMergeCase {
            name: "paragraphs_flag_disappearing_emphasis",
            initial: "aaa\n\n🇦**🇧",
            tail: "**",
            before_plain: "aaa\n\n🇦**🇧",
            after_plain: "aaa\n\n🇦🇧",
            start_block: 0,
            before_start_byte: 0,
            after_start_byte: 0,
            end_block: 1,
            before_end_byte: "🇦".len(),
            after_end_byte: "🇦🇧".len(),
            before_copy: "aaa\n\n🇦",
            after_copy: "aaa\n\n🇦🇧",
        },
        SelectionMergeCase {
            name: "paragraphs_flag_disappearing_emphasis_with_trailing_char",
            initial: "aaa\n\n🇦**🇧x",
            tail: "**",
            before_plain: "aaa\n\n🇦**🇧x",
            after_plain: "aaa\n\n🇦🇧x",
            start_block: 0,
            before_start_byte: 0,
            after_start_byte: 0,
            end_block: 1,
            before_end_byte: "🇦".len(),
            after_end_byte: "🇦🇧".len(),
            before_copy: "aaa\n\n🇦",
            after_copy: "aaa\n\n🇦🇧",
        },
        SelectionMergeCase {
            name: "paragraphs_flag_second_half_arrives",
            initial: "aaa\n\n🇦",
            tail: "🇧",
            before_plain: "aaa\n\n🇦",
            after_plain: "aaa\n\n🇦🇧",
            start_block: 0,
            before_start_byte: 0,
            after_start_byte: 0,
            end_block: 1,
            before_end_byte: "🇦".len(),
            after_end_byte: "🇦🇧".len(),
            before_copy: "aaa\n\n🇦",
            after_copy: "aaa\n\n🇦🇧",
        },
        SelectionMergeCase {
            name: "paragraphs_combining_mark_arrives",
            initial: "aaa\n\ne",
            tail: "\u{0301}",
            before_plain: "aaa\n\ne",
            after_plain: "aaa\n\ne\u{0301}",
            start_block: 0,
            before_start_byte: 0,
            after_start_byte: 0,
            end_block: 1,
            before_end_byte: "e".len(),
            after_end_byte: "e\u{0301}".len(),
            before_copy: "aaa\n\ne",
            after_copy: "aaa\n\ne\u{0301}",
        },
        SelectionMergeCase {
            name: "list_combining_mark_arrives",
            initial: "- aaa\n- e",
            tail: "\u{0301}",
            before_plain: "aaa\ne",
            after_plain: "aaa\ne\u{0301}",
            start_block: 0,
            before_start_byte: 0,
            after_start_byte: 0,
            end_block: 1,
            before_end_byte: "e".len(),
            after_end_byte: "e\u{0301}".len(),
            before_copy: "aaa\ne",
            after_copy: "aaa\ne\u{0301}",
        },
        SelectionMergeCase {
            name: "table_row_combining_mark_arrives",
            initial: "| a | b |\n| - | - |\n| aaa | e",
            tail: "\u{0301} |",
            before_plain: "a\tb\naaa\te",
            after_plain: "a\tb\naaa\te\u{0301}",
            start_block: 2,
            before_start_byte: 0,
            after_start_byte: 0,
            end_block: 3,
            before_end_byte: "e".len(),
            after_end_byte: "e\u{0301}".len(),
            before_copy: "aaa\te",
            after_copy: "aaa\te\u{0301}",
        },
        SelectionMergeCase {
            name: "frozen_prefix_to_reparsed_flag_disappearing_emphasis",
            initial: "aaa\n\nbbb\n\n🇦**🇧",
            tail: "**",
            before_plain: "aaa\n\nbbb\n\n🇦**🇧",
            after_plain: "aaa\n\nbbb\n\n🇦🇧",
            start_block: 0,
            before_start_byte: 0,
            after_start_byte: 0,
            end_block: 2,
            before_end_byte: "🇦".len(),
            after_end_byte: "🇦🇧".len(),
            before_copy: "aaa\n\nbbb\n\n🇦",
            after_copy: "aaa\n\nbbb\n\n🇦🇧",
        },
    ];

    let failures = run_selection_merge_cases(cx, &cases);
    assert!(
        failures.is_empty(),
        "cross-block selection end inside merged character failed:\n{}",
        failures.join("\n")
    );
}

#[gpui::test]
fn append_single_block_flag_selection_expands_outward_when_markup_disappears(
    cx: &mut TestAppContext,
) {
    let cases = [
        SelectionMergeCase {
            name: "single_block_select_first_half_of_flag",
            initial: "🇦**🇧",
            tail: "**",
            before_plain: "🇦**🇧",
            after_plain: "🇦🇧",
            start_block: 0,
            before_start_byte: 0,
            after_start_byte: 0,
            end_block: 0,
            before_end_byte: "🇦".len(),
            after_end_byte: "🇦🇧".len(),
            before_copy: "🇦",
            after_copy: "🇦🇧",
        },
        SelectionMergeCase {
            name: "single_block_select_first_half_with_trailing_char",
            initial: "🇦**🇧x",
            tail: "**",
            before_plain: "🇦**🇧x",
            after_plain: "🇦🇧x",
            start_block: 0,
            before_start_byte: 0,
            after_start_byte: 0,
            end_block: 0,
            before_end_byte: "🇦".len(),
            after_end_byte: "🇦🇧".len(),
            before_copy: "🇦",
            after_copy: "🇦🇧",
        },
        SelectionMergeCase {
            name: "single_block_select_second_half_of_flag",
            initial: "🇦**🇧",
            tail: "**",
            before_plain: "🇦**🇧",
            after_plain: "🇦🇧",
            start_block: 0,
            before_start_byte: "🇦**".len(),
            after_start_byte: 0,
            end_block: 0,
            before_end_byte: "🇦**🇧".len(),
            after_end_byte: "🇦🇧".len(),
            before_copy: "🇧",
            after_copy: "🇦🇧",
        },
        SelectionMergeCase {
            name: "single_block_select_first_half_second_half_arrives",
            initial: "🇦",
            tail: "🇧",
            before_plain: "🇦",
            after_plain: "🇦🇧",
            start_block: 0,
            before_start_byte: 0,
            after_start_byte: 0,
            end_block: 0,
            before_end_byte: "🇦".len(),
            after_end_byte: "🇦🇧".len(),
            before_copy: "🇦",
            after_copy: "🇦🇧",
        },
        SelectionMergeCase {
            name: "single_block_select_e_combining_mark_arrives",
            initial: "e",
            tail: "\u{0301}",
            before_plain: "e",
            after_plain: "e\u{0301}",
            start_block: 0,
            before_start_byte: 0,
            after_start_byte: 0,
            end_block: 0,
            before_end_byte: "e".len(),
            after_end_byte: "e\u{0301}".len(),
            before_copy: "e",
            after_copy: "e\u{0301}",
        },
    ];

    let failures = run_selection_merge_cases(cx, &cases);
    assert!(
        failures.is_empty(),
        "single-block flag selection outward expansion failed:\n{}",
        failures.join("\n")
    );
}

#[gpui::test]
fn append_single_block_collapsed_caret_between_flag_halves_moves_to_flag_start(
    cx: &mut TestAppContext,
) {
    let cases = [
        (
            "single_block_caret_after_first_half",
            "🇦**🇧",
            "**",
            0usize,
            "🇦".len(),
            "🇦🇧",
            true,
        ),
        (
            "single_block_caret_before_second_half",
            "🇦**🇧",
            "**",
            0usize,
            "🇦**".len(),
            "🇦🇧",
            true,
        ),
        (
            "single_block_caret_after_first_half_second_half_arrives",
            "🇦",
            "🇧",
            0usize,
            "🇦".len(),
            "🇦🇧",
            true,
        ),
        (
            "second_block_caret_after_first_half",
            "aaa\n\n🇦**🇧",
            "**",
            1usize,
            "🇦".len(),
            "aaa\n\n🇦🇧",
            false,
        ),
    ];

    let mut failures = Vec::new();
    for (name, initial, tail, block_idx, before_byte, after_plain, at_doc_start) in cases {
        let mut app = cx.new_app();
        let mut fixture = AppendFixture::open(&mut app, 640., initial);
        assert_eq!(fixture.plain_text(), initial);

        let before_snap = fixture.snapshot();
        let before_runs = block_text_run_nodes(&before_snap, block_idx);
        let before_pos = text_position_at_byte(&before_runs, before_byte, name);
        assert!(
            fixture.set_a11y_selection(TextSelection {
                anchor: before_pos,
                focus: before_pos,
            }),
            "{name}: failed to set setup collapsed caret"
        );
        assert_eq!(
            fixture.copy_selected(),
            None,
            "{name}: setup caret must be collapsed"
        );

        fixture.append(tail);
        assert_eq!(fixture.plain_text(), after_plain);

        let copied = fixture.copy_selected();
        if copied.is_some() {
            failures.push(format!(
                "{name}: Copy after append gave {copied:?}, expected None (collapsed caret)"
            ));
        }

        let after_snap = fixture.snapshot();
        let after_blocks = document_text_blocks(&after_snap);
        let after_runs = block_text_run_nodes(&after_snap, block_idx);
        let expected_start = text_position_at_byte(&after_runs, 0, name);
        let expected_sel = TextSelection {
            anchor: expected_start,
            focus: expected_start,
        };
        match document_text_selection(&after_snap) {
            Some(sel) if sel == expected_sel => {}
            Some(sel) => failures.push(format!(
                "{name}: collapsed caret landed at anchor={} focus={}, expected flag start {}",
                describe_block_position(&after_blocks, sel.anchor),
                describe_block_position(&after_blocks, sel.focus),
                describe_block_position(&after_blocks, expected_start),
            )),
            None => failures.push(format!(
                "{name}: missing a11y text_selection after append, expected flag start"
            )),
        }

        if at_doc_start {
            fixture.key("shift-left");
            let left_copy = fixture.copy_selected();
            if left_copy.is_some() {
                failures.push(format!(
                    "{name}: shift-left from flag start at document start gave {left_copy:?}, expected None"
                ));
            }
        }

        fixture.key("shift-right");
        let right_copy = fixture.copy_selected();
        if right_copy.as_deref() != Some("🇦🇧") {
            failures.push(format!(
                "{name}: shift-right + Copy from flag start gave {right_copy:?}, expected Some(\"🇦🇧\")"
            ));
        }
    }

    assert!(
        failures.is_empty(),
        "collapsed caret between flag halves failed:\n{}",
        failures.join("\n")
    );
}

// =========================================================================
// Round 12: Eleventh-review findings (items 1 & 2)
// 1. Reference-definition re-parse must not strip the first block's
//    indentation (indented code, indented fences, indented HTML, and
//    indented definitions whose title is completed).
// 2. Duplicate reference definitions (label already taken, including
//    case-folding, multiline titles, intervening labels, and multiline
//    destinations invalidated or titled later) must match set_text.
// =========================================================================

type ExpectedLinkSlice<'a> = &'a [(&'a str, &'a str)];

struct ReparseIndentCase {
    name: &'static str,
    prefix: &'static str,
    chunk: &'static str,
    expected_roles: &'static [Role],
    expected_first_block_text: &'static str,
    expected_links: ExpectedLinkSlice<'static>,
    expect_code_lang_0: bool,
}

struct DuplicateRefCase {
    name: &'static str,
    prefix: &'static str,
    chunk: &'static str,
    expected_roles: &'static [Role],
    expected_plain: &'static str,
    expected_links: ExpectedLinkSlice<'static>,
    follow_up_link: Option<(&'static str, &'static str, ExpectedLinkSlice<'static>)>,
}

/// The roles of the document's blocks. A document with no text publishes one
/// empty, childless `TextRun`, so that it has a text interface from its first
/// tree (#209); that run alone is not a block. Any other run, and an empty run
/// that holds children, is listed.
fn top_level_roles(shape: &A11yShape) -> Vec<Role> {
    shape
        .children
        .iter()
        .filter(|child| {
            !(shape.role == Role::Document
                && shape.children.len() == 1
                && child.role == Role::TextRun
                && child.value.as_deref() == Some("")
                && child.children.is_empty())
        })
        .map(|child| child.role)
        .collect()
}

fn bare_shape(role: Role, value: Option<&str>, children: Vec<A11yShape>) -> A11yShape {
    A11yShape {
        role,
        label: None,
        value: value.map(str::to_owned),
        url: None,
        level: None,
        toggled: None,
        read_only: false,
        position_in_set: None,
        size_of_set: None,
        row_count: None,
        column_count: None,
        row_index: None,
        column_index: None,
        children,
    }
}

#[test]
fn top_level_roles_skips_only_the_sole_empty_childless_text_run_of_a_document() {
    let run =
        |value: &str, children: Vec<A11yShape>| bare_shape(Role::TextRun, Some(value), children);
    let document = |children: Vec<A11yShape>| bare_shape(Role::Document, None, children);
    let paragraph = || bare_shape(Role::Paragraph, None, vec![run("text", vec![])]);

    assert_eq!(
        top_level_roles(&document(vec![run("", vec![])])),
        vec![],
        "the empty document's one empty, childless run is not a block"
    );
    assert_eq!(
        top_level_roles(&document(vec![run("", vec![paragraph()])])),
        vec![Role::TextRun],
        "an empty run that holds blocks is not the empty document's run: it must be listed"
    );
    assert_eq!(
        top_level_roles(&document(vec![run("text", vec![])])),
        vec![Role::TextRun],
        "a run with text is listed"
    );
    assert_eq!(
        top_level_roles(&document(vec![run("", vec![]), paragraph()])),
        vec![Role::TextRun, Role::Paragraph],
        "an empty run beside a block is listed"
    );
    assert_eq!(
        top_level_roles(&bare_shape(Role::Paragraph, None, vec![run("", vec![])])),
        vec![Role::TextRun],
        "the exception is for a Document only"
    );
}

fn collect_node_text(shape: &A11yShape, out: &mut String) {
    if shape.role == Role::TextRun
        && let Some(value) = &shape.value
    {
        out.push_str(value);
    }
    for child in &shape.children {
        collect_node_text(child, out);
    }
}

fn node_text(shape: &A11yShape) -> String {
    let mut out = String::new();
    collect_node_text(shape, &mut out);
    out
}

fn compare_snapshots_detailed(
    actual: &ViewSnapshot,
    expected: &ViewSnapshot,
    context: &str,
    failures: &mut Vec<String>,
) {
    let actual_roles = top_level_roles(&actual.a11y);
    let expected_roles = top_level_roles(&expected.a11y);
    if actual_roles != expected_roles {
        failures.push(format!(
            "{context}: top-level block roles were {actual_roles:?}, expected {expected_roles:?}"
        ));
    }
    compare_snapshots(actual, expected, context, failures);
}

fn expected_link_list(links: ExpectedLinkSlice<'_>) -> LinkList {
    links
        .iter()
        .map(|(label, url)| (Some((*label).to_owned()), Some((*url).to_owned())))
        .collect()
}

fn run_reparse_indent_cases(cx: &mut TestAppContext, cases: &[ReparseIndentCase]) -> Vec<String> {
    let mut failures = Vec::new();
    let mut ref_app = cx.new_app();
    let mut reference = AppendFixture::open_with_noop_link(&mut ref_app, 640., "");
    let mut actual_app = cx.new_app();
    let mut actual_fixture = AppendFixture::open_with_noop_link(&mut actual_app, 640., "");

    for case in cases {
        let full = format!("{}{}", case.prefix, case.chunk);
        reference.set_text(&full);
        let expected_full = capture_snapshot(&mut reference, &format!("{}: set_text", case.name));

        // Verify the reference set_text snapshot matches the expected contract structure.
        assert_eq!(
            top_level_roles(&expected_full.a11y),
            case.expected_roles,
            "{}: set_text top-level roles mismatch",
            case.name
        );
        if !case.expected_roles.is_empty() {
            assert_eq!(
                node_text(&expected_full.a11y.children[0]),
                case.expected_first_block_text,
                "{}: set_text block[0] text mismatch",
                case.name
            );
            if case.expected_roles[0] == Role::Code {
                assert!(
                    !a11y_contains_role(&expected_full.a11y.children[0], Role::Link),
                    "{}: set_text code block[0] must not contain links",
                    case.name
                );
            }
        }
        assert_eq!(
            expected_full.links,
            expected_link_list(case.expected_links),
            "{}: set_text links mismatch",
            case.name
        );
        if case.expect_code_lang_0 {
            assert!(
                reference.maybe_bounds("markdown-code-lang-0").is_some(),
                "{}: set_text must render markdown-code-lang-0",
                case.name
            );
        }

        // 1. Exact set_text(prefix) then append(chunk).
        actual_fixture.set_text(case.prefix);
        actual_fixture.append(case.chunk);
        let actual_split = capture_snapshot(
            &mut actual_fixture,
            &format!("{}: set_text(prefix)+append(chunk)", case.name),
        );
        compare_snapshots_detailed(
            &actual_split,
            &expected_full,
            &format!("{} (set_text(prefix)+append(chunk))", case.name),
            &mut failures,
        );
        if case.expect_code_lang_0
            && actual_fixture
                .maybe_bounds("markdown-code-lang-0")
                .is_none()
        {
            failures.push(format!(
                "{} (set_text(prefix)+append(chunk)): missing markdown-code-lang-0",
                case.name
            ));
        }

        // 2. Streamed one character at a time from empty, compared at every step.
        actual_fixture.set_text("");
        let mut stream_failed = false;
        for (idx, ch) in full.char_indices() {
            let end = idx + ch.len_utf8();
            let piece = &full[idx..end];
            let so_far = &full[..end];
            actual_fixture.append(piece);
            reference.set_text(so_far);
            let actual_step = capture_snapshot(
                &mut actual_fixture,
                &format!("{}: stream byte {end}", case.name),
            );
            let expected_step = capture_snapshot(
                &mut reference,
                &format!("{}: stream set_text byte {end}", case.name),
            );
            let before_count = failures.len();
            compare_snapshots_detailed(
                &actual_step,
                &expected_step,
                &format!("{} (char stream at byte {end}, chunk {piece:?})", case.name),
                &mut failures,
            );
            if failures.len() > before_count {
                stream_failed = true;
                break;
            }
        }
        if !stream_failed
            && case.expect_code_lang_0
            && actual_fixture
                .maybe_bounds("markdown-code-lang-0")
                .is_none()
        {
            failures.push(format!(
                "{} (char stream final): missing markdown-code-lang-0",
                case.name
            ));
        }
    }

    failures
}

#[gpui::test]
fn append_ref_def_reparse_preserves_indented_code_block_role_and_links(cx: &mut TestAppContext) {
    let cases = [
        ReparseIndentCase {
            name: "indented_code_three_blocks",
            prefix: "    code\n\nParagraph.\n\n[read][r]",
            chunk: "\n\n[r]: u",
            expected_roles: &[Role::Code, Role::Paragraph, Role::Paragraph],
            expected_first_block_text: "code",
            expected_links: &[("read", "u")],
            expect_code_lang_0: false,
        },
        ReparseIndentCase {
            name: "indented_code_four_blocks",
            prefix: "    code\n\nParagraph.\n\nMiddle.\n\n[read][r]",
            chunk: "\n\n[r]: u",
            expected_roles: &[
                Role::Code,
                Role::Paragraph,
                Role::Paragraph,
                Role::Paragraph,
            ],
            expected_first_block_text: "code",
            expected_links: &[("read", "u")],
            expect_code_lang_0: false,
        },
        ReparseIndentCase {
            name: "indented_code_after_leading_blank_line",
            prefix: "\n    code\n\nParagraph.\n\n[read][r]",
            chunk: "\n\n[r]: u",
            expected_roles: &[Role::Code, Role::Paragraph, Role::Paragraph],
            expected_first_block_text: "code",
            expected_links: &[("read", "u")],
            expect_code_lang_0: false,
        },
        ReparseIndentCase {
            name: "indented_code_spaces_bold_and_ref_not_link",
            prefix: "    **bold** [x]\n    line2\n\n[x]\n\np1\n\np2",
            chunk: "\n\n[x]: https://x.com",
            expected_roles: &[
                Role::Code,
                Role::Paragraph,
                Role::Paragraph,
                Role::Paragraph,
            ],
            expected_first_block_text: "**bold** [x]\nline2",
            expected_links: &[("x", "https://x.com")],
            expect_code_lang_0: false,
        },
        ReparseIndentCase {
            name: "indented_code_tab_bold_and_ref_not_link",
            prefix: "\t**bold** [x]\n\tline2\n\n[x]\n\np1\n\np2",
            chunk: "\n\n[x]: https://x.com",
            expected_roles: &[
                Role::Code,
                Role::Paragraph,
                Role::Paragraph,
                Role::Paragraph,
            ],
            expected_first_block_text: "**bold** [x]\nline2",
            expected_links: &[("x", "https://x.com")],
            expect_code_lang_0: false,
        },
    ];

    let failures = run_reparse_indent_cases(cx, &cases);
    assert!(
        failures.is_empty(),
        "indented code re-parse on reference definition failed:\n{}",
        failures.join("\n")
    );
}

#[gpui::test]
fn append_ref_def_reparse_preserves_indented_fenced_code_indentation(cx: &mut TestAppContext) {
    let cases = [
        ReparseIndentCase {
            name: "indented_backtick_fence_two_spaces",
            prefix: "  ```\n  body\n  ```\n\n[x]\n\np1\n\np2",
            chunk: "\n\n[x]: https://x.com",
            expected_roles: &[
                Role::Code,
                Role::Paragraph,
                Role::Paragraph,
                Role::Paragraph,
            ],
            expected_first_block_text: "body",
            expected_links: &[("x", "https://x.com")],
            expect_code_lang_0: false,
        },
        ReparseIndentCase {
            name: "indented_tilde_rust_fence_three_spaces",
            prefix: "   ~~~rust\n   let a = 1;\n   ~~~\n\n[x]\n\np1\n\np2",
            chunk: "\n\n[x]: https://x.com",
            expected_roles: &[
                Role::Code,
                Role::Paragraph,
                Role::Paragraph,
                Role::Paragraph,
            ],
            expected_first_block_text: "let a = 1;",
            expected_links: &[("x", "https://x.com")],
            expect_code_lang_0: true,
        },
    ];

    let failures = run_reparse_indent_cases(cx, &cases);
    assert!(
        failures.is_empty(),
        "indented fenced code re-parse on reference definition failed:\n{}",
        failures.join("\n")
    );
}

#[gpui::test]
fn append_ref_def_reparse_preserves_indented_html_block_indentation(cx: &mut TestAppContext) {
    let cases = [
        ReparseIndentCase {
            name: "indented_html_div_three_spaces",
            prefix: "   <div>\n   x\n   </div>\n\n[x]\n\np1\n\np2",
            chunk: "\n\n[x]: https://x.com",
            expected_roles: &[
                Role::Paragraph,
                Role::Paragraph,
                Role::Paragraph,
                Role::Paragraph,
            ],
            expected_first_block_text: "   <div>\n   x\n   </div>",
            expected_links: &[("x", "https://x.com")],
            expect_code_lang_0: false,
        },
        ReparseIndentCase {
            name: "indented_html_comment_three_spaces",
            prefix: "   <!-- c -->\n   x\n\n[x]\n\np1\n\np2",
            chunk: "\n\n[x]: https://x.com",
            expected_roles: &[
                Role::Paragraph,
                Role::Paragraph,
                Role::Paragraph,
                Role::Paragraph,
                Role::Paragraph,
            ],
            expected_first_block_text: "   <!-- c -->",
            expected_links: &[("x", "https://x.com")],
            expect_code_lang_0: false,
        },
    ];

    let failures = run_reparse_indent_cases(cx, &cases);
    assert!(
        failures.is_empty(),
        "indented HTML block re-parse on reference definition failed:\n{}",
        failures.join("\n")
    );
}

#[gpui::test]
fn append_indented_ref_def_title_completion_preserves_earlier_block_and_matches_set_text(
    cx: &mut TestAppContext,
) {
    let cases = [
        ReparseIndentCase {
            name: "indented_def_1_space_standalone",
            prefix: " [r]: https://x.com\n\"tit",
            chunk: "le\"\n\n[read][r]",
            expected_roles: &[Role::Paragraph],
            expected_first_block_text: "read",
            expected_links: &[("read", "https://x.com")],
            expect_code_lang_0: false,
        },
        ReparseIndentCase {
            name: "indented_def_2_spaces_standalone",
            prefix: "  [r]: https://x.com\n'tit",
            chunk: "le'\n\n[read][r]",
            expected_roles: &[Role::Paragraph],
            expected_first_block_text: "read",
            expected_links: &[("read", "https://x.com")],
            expect_code_lang_0: false,
        },
        ReparseIndentCase {
            name: "indented_def_3_spaces_standalone_empty",
            prefix: "   [r]: https://x.com\n(tit",
            chunk: "le)",
            expected_roles: &[],
            expected_first_block_text: "",
            expected_links: &[],
            expect_code_lang_0: false,
        },
        ReparseIndentCase {
            name: "indented_def_3_spaces_next_line_title",
            prefix: "   [r]: https://x.com\n",
            chunk: "\"title\"\n\n[read][r]",
            expected_roles: &[Role::Paragraph],
            expected_first_block_text: "read",
            expected_links: &[("read", "https://x.com")],
            expect_code_lang_0: false,
        },
        ReparseIndentCase {
            name: "indented_def_1_space_after_indented_code",
            prefix: "    code\n\nParagraph.\n\n[read][r]\n\n [r]: https://x.com\n\"tit",
            chunk: "le\"",
            expected_roles: &[Role::Code, Role::Paragraph, Role::Paragraph],
            expected_first_block_text: "code",
            expected_links: &[("read", "https://x.com")],
            expect_code_lang_0: false,
        },
        ReparseIndentCase {
            name: "indented_def_2_spaces_after_indented_code",
            prefix: "    code\n\nParagraph.\n\n[read][r]\n\n  [r]: https://x.com\n'tit",
            chunk: "le'",
            expected_roles: &[Role::Code, Role::Paragraph, Role::Paragraph],
            expected_first_block_text: "code",
            expected_links: &[("read", "https://x.com")],
            expect_code_lang_0: false,
        },
        ReparseIndentCase {
            name: "indented_def_3_spaces_after_indented_code",
            prefix: "    code\n\nParagraph.\n\n[read][r]\n\n   [r]: https://x.com\n(tit",
            chunk: "le)",
            expected_roles: &[Role::Code, Role::Paragraph, Role::Paragraph],
            expected_first_block_text: "code",
            expected_links: &[("read", "https://x.com")],
            expect_code_lang_0: false,
        },
        ReparseIndentCase {
            name: "indented_def_3_spaces_after_indented_fence",
            prefix: "  ```\n  body\n  ```\n\n[read][r]\n\np1\n\n   [r]: https://x.com\n\"tit",
            chunk: "le\"",
            expected_roles: &[Role::Code, Role::Paragraph, Role::Paragraph],
            expected_first_block_text: "body",
            expected_links: &[("read", "https://x.com")],
            expect_code_lang_0: false,
        },
    ];

    let failures = run_reparse_indent_cases(cx, &cases);
    assert!(
        failures.is_empty(),
        "indented reference definition title completion failed:\n{}",
        failures.join("\n")
    );
}

fn run_duplicate_ref_cases(cx: &mut TestAppContext, cases: &[DuplicateRefCase]) -> Vec<String> {
    let mut failures = Vec::new();
    let mut ref_app = cx.new_app();
    let mut reference = AppendFixture::open_with_noop_link(&mut ref_app, 640., "");
    let mut actual_app = cx.new_app();
    let mut actual_fixture = AppendFixture::open_with_noop_link(&mut actual_app, 640., "");

    for case in cases {
        let full = format!("{}{}", case.prefix, case.chunk);
        reference.set_text(&full);
        let expected_full = capture_snapshot(&mut reference, &format!("{}: set_text", case.name));

        // Verify the reference set_text snapshot matches the expected contract structure.
        assert_eq!(
            top_level_roles(&expected_full.a11y),
            case.expected_roles,
            "{}: set_text top-level roles mismatch",
            case.name
        );
        assert_eq!(
            expected_full.plain_text, case.expected_plain,
            "{}: set_text plain_text mismatch",
            case.name
        );
        assert_eq!(
            expected_full.links,
            expected_link_list(case.expected_links),
            "{}: set_text links mismatch",
            case.name
        );

        // 1. Exact set_text(prefix) + append(chunk), plus optional follow-up link check.
        actual_fixture.set_text(case.prefix);
        actual_fixture.append(case.chunk);
        let actual_exact = capture_snapshot(
            &mut actual_fixture,
            &format!("{}: exact set_text(prefix)+append(chunk)", case.name),
        );
        compare_snapshots_detailed(
            &actual_exact,
            &expected_full,
            &format!("{} (exact set_text(prefix)+append(chunk))", case.name),
            &mut failures,
        );
        if let Some((follow_chunk, follow_plain, follow_links)) = case.follow_up_link {
            let follow_full = format!("{full}{follow_chunk}");
            reference.set_text(&follow_full);
            let expected_follow = capture_snapshot(
                &mut reference,
                &format!("{}: follow-up set_text", case.name),
            );
            assert_eq!(
                expected_follow.plain_text, follow_plain,
                "{}: follow-up set_text plain_text mismatch",
                case.name
            );
            assert_eq!(
                expected_follow.links,
                expected_link_list(follow_links),
                "{}: follow-up set_text links mismatch",
                case.name
            );

            actual_fixture.append(follow_chunk);
            let actual_follow = capture_snapshot(
                &mut actual_fixture,
                &format!("{}: follow-up append", case.name),
            );
            compare_snapshots_detailed(
                &actual_follow,
                &expected_follow,
                &format!("{} (follow-up append({follow_chunk:?}))", case.name),
                &mut failures,
            );
        }

        // 2. Every char split: both set_text(prefix)+append(suffix) and
        //    set_text("")+append(prefix)+append(suffix).
        let mut split_failures = 0usize;
        for (split, _) in full.char_indices().skip(1) {
            let prefix = &full[..split];
            let suffix = &full[split..];

            actual_fixture.set_text(prefix);
            actual_fixture.append(suffix);
            let actual_sa = capture_snapshot(
                &mut actual_fixture,
                &format!("{}: set_text+append split @{split}", case.name),
            );
            let before = failures.len();
            compare_snapshots_detailed(
                &actual_sa,
                &expected_full,
                &format!(
                    "{} (set_text({prefix:?})+append({suffix:?}) @{split})",
                    case.name
                ),
                &mut failures,
            );
            if failures.len() > before {
                split_failures += 1;
                if split_failures >= 2 {
                    break;
                }
            }

            actual_fixture.set_text("");
            actual_fixture.append(prefix);
            actual_fixture.append(suffix);
            let actual_aa = capture_snapshot(
                &mut actual_fixture,
                &format!("{}: append+append split @{split}", case.name),
            );
            let before = failures.len();
            compare_snapshots_detailed(
                &actual_aa,
                &expected_full,
                &format!(
                    "{} (append({prefix:?})+append({suffix:?}) @{split})",
                    case.name
                ),
                &mut failures,
            );
            if failures.len() > before {
                split_failures += 1;
                if split_failures >= 2 {
                    break;
                }
            }
        }

        // 3. Streamed one character at a time, compared against set_text at every step.
        actual_fixture.set_text("");
        for (idx, ch) in full.char_indices() {
            let end = idx + ch.len_utf8();
            let piece = &full[idx..end];
            let so_far = &full[..end];
            actual_fixture.append(piece);
            reference.set_text(so_far);
            let actual_step = capture_snapshot(
                &mut actual_fixture,
                &format!("{}: stream byte {end}", case.name),
            );
            let expected_step = capture_snapshot(
                &mut reference,
                &format!("{}: stream set_text byte {end}", case.name),
            );
            let before = failures.len();
            compare_snapshots_detailed(
                &actual_step,
                &expected_step,
                &format!("{} (char stream at byte {end}, chunk {piece:?})", case.name),
                &mut failures,
            );
            if failures.len() > before {
                break;
            }
        }
    }

    failures
}

#[gpui::test]
fn append_duplicate_ref_def_title_completion_and_case_folding_match_set_text(
    cx: &mut TestAppContext,
) {
    let cases = [
        DuplicateRefCase {
            name: "duplicate_label_completing_title",
            prefix: "[a]: https://1.com \"t1\"\n[a]: https://2.com\n\"tit",
            chunk: "le\"",
            expected_roles: &[],
            expected_plain: "",
            expected_links: &[],
            follow_up_link: Some(("\n\n[go][a]", "go", &[("go", "https://1.com")])),
        },
        DuplicateRefCase {
            name: "duplicate_label_case_folded_completing_title",
            prefix: "[A]: https://1.com \"t1\"\n[a]: https://2.com\n\"tit",
            chunk: "le\"",
            expected_roles: &[],
            expected_plain: "",
            expected_links: &[],
            follow_up_link: Some(("\n\n[go][a]", "go", &[("go", "https://1.com")])),
        },
        DuplicateRefCase {
            name: "duplicate_label_next_line_title",
            prefix: "[a]: https://1.com \"t1\"\n[a]: https://2.com\n",
            chunk: "\"title\"",
            expected_roles: &[],
            expected_plain: "",
            expected_links: &[],
            follow_up_link: Some(("\n\n[go][a]", "go", &[("go", "https://1.com")])),
        },
        DuplicateRefCase {
            name: "duplicate_label_case_folded_next_line_title",
            prefix: "[A]: https://1.com \"t1\"\n[a]: https://2.com\n",
            chunk: "\"title\"",
            expected_roles: &[],
            expected_plain: "",
            expected_links: &[],
            follow_up_link: Some(("\n\n[go][a]", "go", &[("go", "https://1.com")])),
        },
        DuplicateRefCase {
            name: "duplicate_label_indented_second_def_completing_title",
            prefix: "[a]: https://1.com \"t1\"\n   [a]: https://2.com\n\"tit",
            chunk: "le\"",
            expected_roles: &[],
            expected_plain: "",
            expected_links: &[],
            follow_up_link: Some(("\n\n[go][a]", "go", &[("go", "https://1.com")])),
        },
        DuplicateRefCase {
            name: "duplicate_label_unicode_case_folded_completing_title",
            prefix: "[STRASSE]: https://1.com \"t1\"\n[straße]: https://2.com\n\"tit",
            chunk: "le\"",
            expected_roles: &[],
            expected_plain: "",
            expected_links: &[],
            follow_up_link: Some(("\n\n[go][straße]", "go", &[("go", "https://1.com")])),
        },
    ];

    let failures = run_duplicate_ref_cases(cx, &cases);
    assert!(
        failures.is_empty(),
        "duplicate reference definition title completion failed:\n{}",
        failures.join("\n")
    );
}

#[gpui::test]
fn append_duplicate_ref_def_multiline_title_and_intervening_label_match_set_text(
    cx: &mut TestAppContext,
) {
    let cases = [
        DuplicateRefCase {
            name: "duplicate_r_multiline_title_keeps_old_link",
            prefix: "[r]: old\n[r]: https://r.test\n",
            chunk: "\"title\nsecond line\"\n\n[read][r]",
            expected_roles: &[Role::Paragraph],
            expected_plain: "read",
            expected_links: &[("read", "old")],
            follow_up_link: None,
        },
        DuplicateRefCase {
            name: "duplicate_r_with_titled_intervening_label",
            prefix: "[r]: old\n[other]: https://other.test \"to\"\n[r]: https://r.test\n",
            chunk: "\"title\nsecond line\"\n\n[read][r]",
            expected_roles: &[Role::Paragraph],
            expected_plain: "read",
            expected_links: &[("read", "old")],
            follow_up_link: Some((
                " [mid][other]",
                "read mid",
                &[("read", "old"), ("mid", "https://other.test")],
            )),
        },
        DuplicateRefCase {
            name: "duplicate_r_with_untitled_intervening_label",
            prefix: "[r]: old\n[other]: https://other.test\n[r]: https://r.test\n",
            chunk: "\"title\nsecond line\"\n\n[read][r]",
            expected_roles: &[Role::Paragraph],
            expected_plain: "read",
            expected_links: &[("read", "old")],
            follow_up_link: Some((
                " [mid][other]",
                "read mid",
                &[("read", "old"), ("mid", "https://other.test")],
            )),
        },
    ];

    let failures = run_duplicate_ref_cases(cx, &cases);
    assert!(
        failures.is_empty(),
        "duplicate reference definition multiline title / intervening label failed:\n{}",
        failures.join("\n")
    );
}

#[gpui::test]
fn append_duplicate_multiline_dest_ref_def_invalidation_and_title_match_set_text(
    cx: &mut TestAppContext,
) {
    let cases = [
        DuplicateRefCase {
            name: "duplicate_multiline_dest_invalidated_shows_text",
            prefix: "[a]: https://1.com \"t1\"\n[a]:\nhttps://2.com",
            chunk: " invalid",
            expected_roles: &[Role::Paragraph],
            expected_plain: "a: https://2.com invalid",
            expected_links: &[("a", "https://1.com"), ("https://2.com", "https://2.com")],
            follow_up_link: Some((
                "\n\n[go][a]",
                "a: https://2.com invalid\n\ngo",
                &[
                    ("a", "https://1.com"),
                    ("https://2.com", "https://2.com"),
                    ("go", "https://1.com"),
                ],
            )),
        },
        DuplicateRefCase {
            name: "duplicate_multiline_dest_title_consumed",
            prefix: "[a]: https://1.com \"t1\"\n[a]:\nhttps://2.com",
            chunk: "\n\"title\"",
            expected_roles: &[],
            expected_plain: "",
            expected_links: &[],
            follow_up_link: Some(("\n\n[go][a]", "go", &[("go", "https://1.com")])),
        },
    ];

    let failures = run_duplicate_ref_cases(cx, &cases);
    assert!(
        failures.is_empty(),
        "duplicate multiline-destination reference definition failed:\n{}",
        failures.join("\n")
    );
}

// =========================================================================
// Round 13: Twelfth-review findings (items 1 & 2)
// 1. A reference-definition title ending in an odd number of backslashes
//    (1 or 3, across `"`, `'`, and `(...)` delimiters, and on duplicate
//    labels) must still allow `syntax_continuation` to keep the definition
//    open so completing chunks match `set_text` structurally.
// 2. A line inside a reference definition that looks like another definition
//    (in a multiline destination or a multiline title) must not shadow the
//    enclosing definition as the continuation start.
// =========================================================================

struct ChunkSeqRefCase {
    name: &'static str,
    chunks: &'static [&'static str],
    expected_roles: &'static [Role],
    expected_plain: &'static str,
    expected_links: ExpectedLinkSlice<'static>,
}

fn run_chunk_seq_ref_cases(cx: &mut TestAppContext, cases: &[ChunkSeqRefCase]) -> Vec<String> {
    let mut failures = Vec::new();
    let mut ref_app = cx.new_app();
    let mut reference = AppendFixture::open_with_noop_link(&mut ref_app, 640., "");
    let mut actual_app = cx.new_app();
    let mut actual_fixture = AppendFixture::open_with_noop_link(&mut actual_app, 640., "");

    for case in cases {
        let full: String = case.chunks.concat();
        reference.set_text(&full);
        let expected_full = capture_snapshot(&mut reference, &format!("{}: set_text", case.name));

        // Verify set_text itself matches the expected CommonMark structure.
        assert_eq!(
            top_level_roles(&expected_full.a11y),
            case.expected_roles,
            "{}: set_text top-level roles mismatch",
            case.name
        );
        assert_eq!(
            expected_full.plain_text, case.expected_plain,
            "{}: set_text plain_text mismatch",
            case.name
        );
        assert_eq!(
            expected_full.links,
            expected_link_list(case.expected_links),
            "{}: set_text links mismatch",
            case.name
        );

        // 1. Exact chunk list after set_text(""), checked after every chunk and at the end.
        actual_fixture.set_text("");
        let mut so_far = String::new();
        for (chunk_idx, chunk) in case.chunks.iter().enumerate() {
            actual_fixture.append(chunk);
            so_far.push_str(chunk);
            reference.set_text(&so_far);
            let actual_step = capture_snapshot(
                &mut actual_fixture,
                &format!("{}: chunk #{chunk_idx}", case.name),
            );
            let expected_step = capture_snapshot(
                &mut reference,
                &format!("{}: set_text after chunk #{chunk_idx}", case.name),
            );
            compare_snapshots_detailed(
                &actual_step,
                &expected_step,
                &format!("{} (chunk #{chunk_idx} {chunk:?})", case.name),
                &mut failures,
            );
        }

        // 2. Every 2-way char split: both set_text(prefix)+append(suffix) and
        //    set_text("")+append(prefix)+append(suffix).
        let mut split_failures = 0usize;
        for (split, _) in full.char_indices().skip(1) {
            let prefix = &full[..split];
            let suffix = &full[split..];

            actual_fixture.set_text(prefix);
            actual_fixture.append(suffix);
            let actual_sa = capture_snapshot(
                &mut actual_fixture,
                &format!("{}: set_text+append split @{split}", case.name),
            );
            let before = failures.len();
            compare_snapshots_detailed(
                &actual_sa,
                &expected_full,
                &format!(
                    "{} (set_text({prefix:?})+append({suffix:?}) @{split})",
                    case.name
                ),
                &mut failures,
            );
            if failures.len() > before {
                split_failures += 1;
                if split_failures >= 2 {
                    break;
                }
            }

            actual_fixture.set_text("");
            actual_fixture.append(prefix);
            actual_fixture.append(suffix);
            let actual_aa = capture_snapshot(
                &mut actual_fixture,
                &format!("{}: append+append split @{split}", case.name),
            );
            let before = failures.len();
            compare_snapshots_detailed(
                &actual_aa,
                &expected_full,
                &format!(
                    "{} (append({prefix:?})+append({suffix:?}) @{split})",
                    case.name
                ),
                &mut failures,
            );
            if failures.len() > before {
                split_failures += 1;
                if split_failures >= 2 {
                    break;
                }
            }
        }

        // 3. Streamed one character at a time from "", compared against set_text at every step.
        actual_fixture.set_text("");
        for (idx, ch) in full.char_indices() {
            let end = idx + ch.len_utf8();
            let piece = &full[idx..end];
            let prefix = &full[..end];
            actual_fixture.append(piece);
            reference.set_text(prefix);
            let actual_step = capture_snapshot(
                &mut actual_fixture,
                &format!("{}: stream byte {end}", case.name),
            );
            let expected_step = capture_snapshot(
                &mut reference,
                &format!("{}: stream set_text byte {end}", case.name),
            );
            let before = failures.len();
            compare_snapshots_detailed(
                &actual_step,
                &expected_step,
                &format!("{} (char stream at byte {end}, chunk {piece:?})", case.name),
                &mut failures,
            );
            if failures.len() > before {
                break;
            }
        }
    }

    failures
}

#[gpui::test]
fn append_ref_def_title_ending_in_backslashes_matches_set_text(cx: &mut TestAppContext) {
    let cases = [
        DuplicateRefCase {
            name: "double_quote_title_trailing_backslash_then_x",
            prefix: "[r]: https://x.com\n\"title\\",
            chunk: "x\"",
            expected_roles: &[],
            expected_plain: "",
            expected_links: &[],
            follow_up_link: Some(("\n\n[go][r]", "go", &[("go", "https://x.com")])),
        },
        DuplicateRefCase {
            name: "double_quote_title_trailing_backslash_then_escaped_quote_and_close",
            prefix: "[r]: https://x.com\n\"title\\",
            chunk: "\"\"",
            expected_roles: &[],
            expected_plain: "",
            expected_links: &[],
            follow_up_link: Some(("\n\n[go][r]", "go", &[("go", "https://x.com")])),
        },
        DuplicateRefCase {
            name: "single_quote_title_trailing_backslash_then_x",
            prefix: "[r]: https://x.com\n'title\\",
            chunk: "x'",
            expected_roles: &[],
            expected_plain: "",
            expected_links: &[],
            follow_up_link: Some(("\n\n[go][r]", "go", &[("go", "https://x.com")])),
        },
        DuplicateRefCase {
            name: "paren_title_trailing_backslash_then_x",
            prefix: "[r]: https://x.com\n(title\\",
            chunk: "x)",
            expected_roles: &[],
            expected_plain: "",
            expected_links: &[],
            follow_up_link: Some(("\n\n[go][r]", "go", &[("go", "https://x.com")])),
        },
        DuplicateRefCase {
            name: "double_quote_title_three_trailing_backslashes_then_x",
            prefix: "[r]: https://x.com\n\"title\\\\\\",
            chunk: "x\"",
            expected_roles: &[],
            expected_plain: "",
            expected_links: &[],
            follow_up_link: Some(("\n\n[go][r]", "go", &[("go", "https://x.com")])),
        },
    ];
    assert!(
        cases[4].prefix.ends_with(r"\\\"),
        "three-backslash case must end with exactly three literal backslashes"
    );

    let failures = run_duplicate_ref_cases(cx, &cases);
    assert!(
        failures.is_empty(),
        "reference definition title ending in backslashes failed:\n{}",
        failures.join("\n")
    );
}

#[gpui::test]
fn append_duplicate_ref_def_title_ending_in_backslashes_matches_set_text(cx: &mut TestAppContext) {
    let cases = [DuplicateRefCase {
        name: "duplicate_label_double_quote_title_trailing_backslash_then_x",
        prefix: "[a]: https://1.com\n[a]: https://2.com\n\"title\\",
        chunk: "x\"",
        expected_roles: &[],
        expected_plain: "",
        expected_links: &[],
        follow_up_link: Some(("\n\n[go][a]", "go", &[("go", "https://1.com")])),
    }];

    let failures = run_duplicate_ref_cases(cx, &cases);
    assert!(
        failures.is_empty(),
        "duplicate reference definition title ending in backslashes failed:\n{}",
        failures.join("\n")
    );
}

#[gpui::test]
fn append_def_like_destination_line_inside_ref_def_matches_set_text(cx: &mut TestAppContext) {
    let cases = [
        ChunkSeqRefCase {
            name: "def_like_dest_line_invalidated",
            chunks: &["[a]:\n[b]:c", " invalid", "\n\n[x][a] [y][b]"],
            expected_roles: &[Role::Paragraph, Role::Paragraph],
            expected_plain: "[a]: [b]:c invalid\n\n[x][a] [y][b]",
            expected_links: &[],
        },
        ChunkSeqRefCase {
            name: "def_like_dest_line_completing_title",
            chunks: &["[a]:\n[b]:c\n\"tit", "le\"", "\n\n[x][a] [y][b]"],
            expected_roles: &[Role::Paragraph],
            expected_plain: "x [y][b]",
            expected_links: &[("x", "[b]:c")],
        },
        ChunkSeqRefCase {
            name: "def_like_dest_line_next_line_title",
            chunks: &["[a]:\n[b]:c", "\n\"title\"", "\n\n[x][a] [y][b]"],
            expected_roles: &[Role::Paragraph],
            expected_plain: "x [y][b]",
            expected_links: &[("x", "[b]:c")],
        },
    ];

    let failures = run_chunk_seq_ref_cases(cx, &cases);
    assert!(
        failures.is_empty(),
        "definition-like destination line inside reference definition failed:\n{}",
        failures.join("\n")
    );
}

#[gpui::test]
fn append_def_like_title_line_inside_ref_def_matches_set_text(cx: &mut TestAppContext) {
    let cases = [ChunkSeqRefCase {
        name: "def_like_title_line_invalidated_by_trailing_junk",
        chunks: &[
            "[a]: https://1.com\n\"line1\n[b]:https://2.com\"",
            " junk",
            "\n\n[x][a] [y][b]",
        ],
        expected_roles: &[Role::Paragraph, Role::Paragraph],
        expected_plain: "\"line1 [b]:https://2.com\" junk\n\nx [y][b]",
        expected_links: &[("https://2.com", "https://2.com"), ("x", "https://1.com")],
    }];

    let failures = run_chunk_seq_ref_cases(cx, &cases);
    assert!(
        failures.is_empty(),
        "definition-like title line inside reference definition failed:\n{}",
        failures.join("\n")
    );
}

// =========================================================================
// Moved from deleted `markdown_append_work.rs`: behaviours that still hold
// under full background parses (flag-boundary caret/selection survival and
// append ≡ set_text equivalence after blank/definition/container prefixes),
// with all `last_append_work` and append-timing assertions removed.
// =========================================================================

const FLAG_PAIR: &str = "🇦🇧";

fn make_flag_doc(pairs: usize) -> (String, usize) {
    let flag_len = pairs * FLAG_PAIR.len();
    let doc = format!(
        "{}\n\nSecond ordinary paragraph.\n\nThird ordinary paragraph.",
        FLAG_PAIR.repeat(pairs)
    );
    (doc, flag_len)
}

#[gpui::test]
fn append_keeps_caret_before_last_flag_across_paragraph_appends(cx: &mut TestAppContext) {
    let (doc, flag_len) = make_flag_doc(128);
    let mut fixture = AppendFixture::open(cx, 480., &doc);
    let snap = fixture.snapshot();
    let runs0 = block_text_run_nodes(&snap, 0);
    let caret = text_position_at_byte(&runs0, flag_len - FLAG_PAIR.len(), "caret before last flag");
    assert!(
        fixture.set_a11y_selection(TextSelection {
            anchor: caret,
            focus: caret,
        }),
        "setup: set collapsed caret right before the last flag"
    );
    assert_eq!(fixture.copy_selected(), None);

    for i in 0..12 {
        fixture.append(&format!("\n\nAppended paragraph {i:02}."));
    }

    assert_eq!(
        fixture.copy_selected(),
        None,
        "after appends: caret must remain collapsed"
    );
    fixture.key("shift-right");
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some(FLAG_PAIR),
        "after appends: shift-right + Copy must select exactly one flag"
    );
    fixture.key("shift-right");
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some("🇦🇧\n"),
        "after appends: caret must still be right before the last flag of block 0"
    );
}

#[gpui::test]
fn append_keeps_forwards_selection_in_flag_paragraph(cx: &mut TestAppContext) {
    let (doc, flag_len) = make_flag_doc(128);
    let mut fixture = AppendFixture::open(cx, 480., &doc);
    let snap = fixture.snapshot();
    let runs0 = block_text_run_nodes(&snap, 0);
    let anchor = text_position_at_byte(&runs0, flag_len - 3 * FLAG_PAIR.len(), "forwards anchor");
    let focus = text_position_at_byte(&runs0, flag_len - FLAG_PAIR.len(), "forwards focus");
    assert!(fixture.set_a11y_selection(TextSelection { anchor, focus }));

    let expected_two = format!("{FLAG_PAIR}{FLAG_PAIR}");
    let expected_three = format!("{FLAG_PAIR}{FLAG_PAIR}{FLAG_PAIR}");
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some(expected_two.as_str())
    );

    for i in 0..12 {
        fixture.append(&format!("\n\nAppended paragraph {i:02}."));
    }

    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some(expected_two.as_str()),
        "forwards selection must survive appends"
    );
    fixture.key("shift-right");
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some(expected_three.as_str()),
        "forwards selection direction must be preserved after appends"
    );
}

#[gpui::test]
fn append_keeps_backwards_selection_in_flag_paragraph(cx: &mut TestAppContext) {
    let (doc, flag_len) = make_flag_doc(128);
    let mut fixture = AppendFixture::open(cx, 480., &doc);
    let snap = fixture.snapshot();
    let runs0 = block_text_run_nodes(&snap, 0);
    let start = text_position_at_byte(&runs0, flag_len - 3 * FLAG_PAIR.len(), "backwards start");
    let end = text_position_at_byte(&runs0, flag_len - FLAG_PAIR.len(), "backwards end");
    assert!(fixture.set_a11y_selection(TextSelection {
        anchor: end,
        focus: start,
    }));

    let expected_two = format!("{FLAG_PAIR}{FLAG_PAIR}");
    let expected_three = format!("{FLAG_PAIR}{FLAG_PAIR}{FLAG_PAIR}");
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some(expected_two.as_str())
    );

    for i in 0..12 {
        fixture.append(&format!("\n\nAppended paragraph {i:02}."));
    }

    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some(expected_two.as_str()),
        "backwards selection must survive appends"
    );
    fixture.key("shift-left");
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some(expected_three.as_str()),
        "backwards selection direction must be preserved after appends"
    );
}

#[gpui::test]
fn append_keeps_cross_block_selection_flag_paragraph_to_last_block(cx: &mut TestAppContext) {
    let (doc, flag_len) = make_flag_doc(128);
    let mut fixture = AppendFixture::open(cx, 480., &doc);
    let snap = fixture.snapshot();
    let runs0 = block_text_run_nodes(&snap, 0);
    let runs2 = block_text_run_nodes(&snap, 2);
    let anchor = text_position_at_byte(&runs0, flag_len - FLAG_PAIR.len(), "cross-block anchor");
    let focus = text_position_at_byte(&runs2, "Third".len(), "cross-block focus");
    assert!(fixture.set_a11y_selection(TextSelection { anchor, focus }));

    let expected = format!("{FLAG_PAIR}\n\nSecond ordinary paragraph.\n\nThird");
    assert_eq!(fixture.copy_selected().as_deref(), Some(expected.as_str()));

    for i in 0..12 {
        fixture.append(&format!("\n\nAppended paragraph {i:02}."));
    }

    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some(expected.as_str()),
        "cross-block flag selection must survive paragraph appends"
    );
    fixture.key("shift-right");
    let extended = format!("{expected} ");
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some(extended.as_str()),
        "cross-block focus must remain after `Third`"
    );
}

#[gpui::test]
fn append_keeps_backwards_cross_block_selection_while_last_block_reparses(cx: &mut TestAppContext) {
    let (doc, flag_len) = make_flag_doc(128);
    let mut fixture = AppendFixture::open(cx, 480., &doc);
    let snap = fixture.snapshot();
    let runs0 = block_text_run_nodes(&snap, 0);
    let runs2 = block_text_run_nodes(&snap, 2);
    let in_flags = text_position_at_byte(&runs0, flag_len - FLAG_PAIR.len(), "backwards focus");
    let in_last = text_position_at_byte(&runs2, "Third".len(), "backwards anchor");
    assert!(fixture.set_a11y_selection(TextSelection {
        anchor: in_last,
        focus: in_flags,
    }));

    let expected = format!("{FLAG_PAIR}\n\nSecond ordinary paragraph.\n\nThird");
    assert_eq!(fixture.copy_selected().as_deref(), Some(expected.as_str()));

    for _ in 0..12 {
        fixture.append(" x");
    }

    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some(expected.as_str()),
        "backwards cross-block selection must survive inline appends"
    );
    fixture.key("shift-left");
    let extended = format!("{FLAG_PAIR}{expected}");
    assert_eq!(
        fixture.copy_selected().as_deref(),
        Some(extended.as_str()),
        "backwards cross-block focus must remain right before the last flag"
    );
}

#[gpui::test]
fn append_keeps_caret_on_flag_boundary_in_reparsed_last_block(cx: &mut TestAppContext) {
    let flag_run = FLAG_PAIR.repeat(2_000);
    let flag_run_len = flag_run.len();

    // Case A: `🇦🇧` × 2,000 then `**`, append `**`, both standalone and as the
    // last block after two ordinary paragraphs, with the caret right after the
    // 2,000 flags (before `**`) and right before the 2,000th flag.
    let single_block_stars = format!("{flag_run}**");
    let multi_block_stars =
        format!("First ordinary paragraph.\n\nSecond ordinary paragraph.\n\n{flag_run}**");
    for (doc, block_index, doc_label) in [
        (&single_block_stars, 0usize, "single block"),
        (&multi_block_stars, 2usize, "last block"),
    ] {
        for (offset, key_after, expected_after, pos_label) in [
            (
                flag_run_len,
                "shift-left",
                FLAG_PAIR,
                "caret right after 2,000 flags before `**` (shift-left)",
            ),
            (
                flag_run_len,
                "shift-right",
                "*",
                "caret right after 2,000 flags before `**` (shift-right)",
            ),
            (
                flag_run_len - FLAG_PAIR.len(),
                "shift-right",
                FLAG_PAIR,
                "caret right before 2,000th flag before `**` (shift-right)",
            ),
            (
                flag_run_len - FLAG_PAIR.len(),
                "shift-left",
                FLAG_PAIR,
                "caret right before 2,000th flag before `**` (shift-left)",
            ),
        ] {
            let mut app = cx.new_app();
            let mut fixture = AppendFixture::open(&mut app, 480., doc);
            let snap = fixture.snapshot();
            let runs = block_text_run_nodes(&snap, block_index);
            let caret = text_position_at_byte(&runs, offset, pos_label);
            assert!(
                fixture.set_a11y_selection(TextSelection {
                    anchor: caret,
                    focus: caret,
                }),
                "{doc_label} / {pos_label}: setup set_a11y_selection failed"
            );
            assert_eq!(
                fixture.copy_selected(),
                None,
                "{doc_label} / {pos_label}: setup caret collapsed"
            );

            fixture.append("**");
            assert_eq!(
                fixture.copy_selected(),
                None,
                "{doc_label} / {pos_label}: caret must stay collapsed after append"
            );
            fixture.key(key_after);
            assert_eq!(
                fixture.copy_selected().as_deref(),
                Some(expected_after),
                "{doc_label} / {pos_label}: caret must stay on a grapheme boundary, never between halves of a flag"
            );
        }
    }

    // Case B: closing `**` disappears between the two halves (`🇦` and `🇧`) of
    // a flag right after `🇦🇧` × 2,000 in the last block. Boundary clamping must
    // snap the caret onto a flag boundary instead of leaving it between halves.
    let doc_merge =
        format!("First ordinary paragraph.\n\nSecond ordinary paragraph.\n\n{flag_run}🇦**🇧");
    let after_a = flag_run_len + "🇦".len();
    let before_b = after_a + "**".len();
    for (offset, label) in [
        (after_a, "caret right after `🇦` before disappearing `**`"),
        (before_b, "caret right after disappearing `**` before `🇧`"),
    ] {
        for key_after in ["shift-left", "shift-right"] {
            let mut app = cx.new_app();
            let mut fixture = AppendFixture::open(&mut app, 480., &doc_merge);
            let snap = fixture.snapshot();
            let runs2 = block_text_run_nodes(&snap, 2);
            let caret = text_position_at_byte(&runs2, offset, label);
            assert!(
                fixture.set_a11y_selection(TextSelection {
                    anchor: caret,
                    focus: caret,
                }),
                "{label} ({key_after}): setup set_a11y_selection failed"
            );
            assert_eq!(
                fixture.copy_selected(),
                None,
                "{label} ({key_after}): setup caret collapsed"
            );
            assert!(
                fixture.plain_text().ends_with("🇦**🇧"),
                "{label} ({key_after}): setup plain text must still show literal `**` between `🇦` and `🇧`"
            );

            fixture.append("**");
            assert!(
                fixture.plain_text().ends_with("🇦🇧🇦🇧"),
                "{label} ({key_after}): appending `**` must close strong emphasis and join `🇦` and `🇧` into a flag"
            );
            assert_eq!(
                fixture.copy_selected(),
                None,
                "{label} ({key_after}): caret must stay collapsed after append"
            );
            fixture.key(key_after);
            let copied = fixture.copy_selected();
            if key_after == "shift-left" {
                assert_eq!(
                    copied.as_deref(),
                    Some(FLAG_PAIR),
                    "{label} (shift-left): caret must sit on a flag boundary (never select half-flag `🇦`)"
                );
            } else {
                assert!(
                    matches!(copied.as_deref(), Some(FLAG_PAIR) | None),
                    "{label} (shift-right): caret must sit on a flag boundary (expected whole flag or EOF, never half-flag `🇧`, got {copied:?})"
                );
            }
        }
    }
}

#[gpui::test]
fn append_after_blank_and_finished_ref_def_prefixes_matches_set_text(cx: &mut TestAppContext) {
    let mut ref_app = cx.new_app();
    let mut reference = AppendFixture::open_with_noop_link(&mut ref_app, 480., "");
    let mut actual_app = cx.new_app();
    let mut actual = AppendFixture::open_with_noop_link(&mut actual_app, 480., "");

    let finished_defs: String = (1..=10)
        .map(|n| format!("[r{n}]: https://x.com/{n} \"t{n}\"\n"))
        .collect();
    let mixed_prefix: String = (1..=6)
        .map(|n| format!("\n   \n\r\n[r{n}]: https://x.com/{n} \"t{n}\"\n    \n"))
        .collect();

    let cases: [(&str, String, &str, usize, usize); 10] = [
        ("lf_blanks_1_block", "\n".repeat(32), "Tail.", 1, 0),
        (
            "lf_blanks_2_blocks",
            "\n".repeat(32),
            "First.\n\nTail.",
            2,
            0,
        ),
        ("crlf_blanks_1_block", "\r\n".repeat(16), "Tail.", 1, 0),
        (
            "crlf_blanks_2_blocks",
            "\r\n".repeat(16),
            "First.\r\n\r\nTail.",
            2,
            0,
        ),
        (
            "space_blanks_1_block",
            "   \n    \n".repeat(12),
            "Tail.",
            1,
            0,
        ),
        (
            "space_blanks_2_blocks",
            "   \n    \n".repeat(12),
            "First.\n\nTail.",
            2,
            0,
        ),
        (
            "finished_defs_no_blank_1_block",
            finished_defs.clone(),
            "Tail.",
            1,
            10,
        ),
        (
            "finished_defs_with_blank_2_blocks",
            format!("{finished_defs}\n"),
            "First.\n\nTail.",
            2,
            10,
        ),
        ("mixed_prefix_1_block", mixed_prefix.clone(), "Tail.", 1, 6),
        (
            "mixed_prefix_2_blocks",
            format!("{mixed_prefix}\n"),
            "First.\n\nTail.",
            2,
            6,
        ),
    ];

    for (label, prefix, body, expected_blocks, def_count) in cases {
        let initial = format!("{prefix}{body}");
        actual.set_text(&initial);
        let mut full = initial;
        for chunk in [" one", " two", " three"] {
            actual.append(chunk);
            full.push_str(chunk);
        }
        reference.set_text(&full);
        let actual_snap = capture_snapshot(&mut actual, &format!("{label} append"));
        let expected_snap = capture_snapshot(&mut reference, &format!("{label} set_text"));
        assert_eq!(actual_snap, expected_snap, "{label}: append != set_text");
        assert_eq!(
            actual_snap.a11y.children.len(),
            expected_blocks,
            "{label}: unexpected block count"
        );

        if def_count > 0 {
            let ref_chunk = format!(" [first][r1] [last][r{def_count}]");
            actual.append(&ref_chunk);
            full.push_str(&ref_chunk);
            reference.set_text(&full);
            let linked_actual = capture_snapshot(&mut actual, &format!("{label} linked append"));
            let linked_expected =
                capture_snapshot(&mut reference, &format!("{label} linked set_text"));
            assert_eq!(
                linked_actual, linked_expected,
                "{label}: follow-up reference links append != set_text"
            );
            assert_eq!(
                linked_actual.links,
                vec![
                    (Some("first".to_owned()), Some("https://x.com/1".to_owned())),
                    (
                        Some("last".to_owned()),
                        Some(format!("https://x.com/{def_count}")),
                    ),
                ],
                "{label}: leading reference definitions must resolve after appends"
            );
        }
    }
}

#[gpui::test]
fn append_after_whitespace_blank_line_following_ref_def_matches_set_text(cx: &mut TestAppContext) {
    struct WsBlankCase {
        label: &'static str,
        def_line: &'static str,
        ws_blank: &'static str,
        line_break: &'static str,
        after_ws_blank: &'static str,
        expected_blocks: usize,
        close_quote: bool,
        ref_link_chunk: &'static str,
        expected_link: (&'static str, &'static str),
    }

    let cases = [
        WsBlankCase {
            label: "spaces_blank_before_quoted_para",
            def_line: "[r]: u",
            ws_blank: "        ",
            line_break: "\n",
            after_ws_blank: "\n\"Paragraph\"\n\nTail.",
            expected_blocks: 2,
            close_quote: false,
            ref_link_chunk: " [read][r]",
            expected_link: ("read", "u"),
        },
        WsBlankCase {
            label: "spaces_blank_before_quoted_tail",
            def_line: "[r0]: https://x.com/0",
            ws_blank: "        ",
            line_break: "\n",
            after_ws_blank: "\n\n\"Tail.",
            expected_blocks: 1,
            close_quote: true,
            ref_link_chunk: " [w][r0]",
            expected_link: ("w", "https://x.com/0"),
        },
        WsBlankCase {
            label: "tabs_blank_before_quoted_para",
            def_line: "[r]: u",
            ws_blank: "\t\t\t\t",
            line_break: "\n",
            after_ws_blank: "\n\"Paragraph\"\n\nTail.",
            expected_blocks: 2,
            close_quote: false,
            ref_link_chunk: " [read][r]",
            expected_link: ("read", "u"),
        },
        WsBlankCase {
            label: "tabs_blank_before_quoted_tail",
            def_line: "[r0]: https://x.com/0",
            ws_blank: "\t\t\t\t",
            line_break: "\n",
            after_ws_blank: "\n\n\"Tail.",
            expected_blocks: 1,
            close_quote: true,
            ref_link_chunk: " [w][r0]",
            expected_link: ("w", "https://x.com/0"),
        },
        WsBlankCase {
            label: "crlf_spaces_blank_before_quoted_para",
            def_line: "[r]: u",
            ws_blank: "        ",
            line_break: "\r\n",
            after_ws_blank: "\r\n\"Paragraph\"\r\n\r\nTail.",
            expected_blocks: 2,
            close_quote: false,
            ref_link_chunk: " [read][r]",
            expected_link: ("read", "u"),
        },
        WsBlankCase {
            label: "crlf_spaces_blank_before_quoted_tail",
            def_line: "[r0]: https://x.com/0",
            ws_blank: "        ",
            line_break: "\r\n",
            after_ws_blank: "\r\n\r\n\"Tail.",
            expected_blocks: 1,
            close_quote: true,
            ref_link_chunk: " [w][r0]",
            expected_link: ("w", "https://x.com/0"),
        },
        WsBlankCase {
            label: "crlf_tabs_blank_before_quoted_para",
            def_line: "[r]: u",
            ws_blank: "\t\t\t\t",
            line_break: "\r\n",
            after_ws_blank: "\r\n\"Paragraph\"\r\n\r\nTail.",
            expected_blocks: 2,
            close_quote: false,
            ref_link_chunk: " [read][r]",
            expected_link: ("read", "u"),
        },
        WsBlankCase {
            label: "crlf_tabs_blank_before_quoted_tail",
            def_line: "[r0]: https://x.com/0",
            ws_blank: "\t\t\t\t",
            line_break: "\r\n",
            after_ws_blank: "\r\n\r\n\"Tail.",
            expected_blocks: 1,
            close_quote: true,
            ref_link_chunk: " [w][r0]",
            expected_link: ("w", "https://x.com/0"),
        },
    ];

    let mut ref_app = cx.new_app();
    let mut reference = AppendFixture::open_with_noop_link(&mut ref_app, 480., "");
    let mut actual_app = cx.new_app();
    let mut actual = AppendFixture::open_with_noop_link(&mut actual_app, 480., "");

    for case in cases {
        let mut full = format!(
            "{}{}{}{}",
            case.def_line, case.line_break, case.ws_blank, case.after_ws_blank
        );
        actual.set_text(&full);
        for chunk in [" x", " y", " z"] {
            actual.append(chunk);
            full.push_str(chunk);
        }
        if case.close_quote {
            actual.append("\"");
            full.push('"');
        }
        actual.append(case.ref_link_chunk);
        full.push_str(case.ref_link_chunk);

        reference.set_text(&full);
        let actual_snap = capture_snapshot(&mut actual, &format!("{} append", case.label));
        let expected_snap = capture_snapshot(&mut reference, &format!("{} set_text", case.label));
        assert_eq!(
            actual_snap, expected_snap,
            "{}: append != set_text",
            case.label
        );
        assert_eq!(
            actual_snap.a11y.children.len(),
            case.expected_blocks,
            "{}: closing quote after whitespace blank line must not be absorbed as a title",
            case.label
        );
        assert_eq!(
            actual_snap.links,
            vec![(
                Some(case.expected_link.0.to_owned()),
                Some(case.expected_link.1.to_owned()),
            )],
            "{}: reference definition before blank whitespace line must resolve",
            case.label
        );
    }
}

#[gpui::test]
fn append_after_titled_def_in_later_blockquote_or_list_matches_set_text(cx: &mut TestAppContext) {
    let mut ref_app = cx.new_app();
    let mut reference = AppendFixture::open_with_noop_link(&mut ref_app, 480., "");
    let mut actual_app = cx.new_app();
    let mut actual = AppendFixture::open_with_noop_link(&mut actual_app, 480., "");

    let cases = [
        (
            "blockquote_titled_def",
            "[r]: https://x.com\n\"not a title\n\n> [other]: https://y.com \"t\"\n\nParagraph 0.\n\nParagraph 1.",
            Role::Blockquote,
        ),
        (
            "list_titled_def",
            "[r]: https://x.com\n\"not a title\n\n- [other]: https://y.com \"t\"\n\nParagraph 0.\n\nParagraph 1.",
            Role::List,
        ),
    ];

    for (label, initial, container_role) in cases {
        let mut full = initial.to_owned();
        actual.set_text(&full);
        for chunk in [" a", " b", "\"", " [a][r] [b][other]"] {
            actual.append(chunk);
            full.push_str(chunk);
        }
        reference.set_text(&full);
        let actual_snap = capture_snapshot(&mut actual, &format!("{label} append"));
        let expected_snap = capture_snapshot(&mut reference, &format!("{label} set_text"));
        assert_eq!(actual_snap, expected_snap, "{label}: append != set_text");
        assert_eq!(
            actual_snap.a11y.children[0].role,
            Role::Paragraph,
            "{label}: closing quote must not absorb `\"not a title`"
        );
        assert_eq!(
            actual_snap.a11y.children[1].role, container_role,
            "{label}: block[1] must remain {container_role:?}"
        );
        assert_eq!(
            actual_snap.links,
            vec![
                (Some("a".to_owned()), Some("https://x.com".to_owned())),
                (Some("b".to_owned()), Some("https://y.com".to_owned())),
            ],
            "{label}: both `[r]` and container `[other]` definitions must resolve"
        );
    }
}
