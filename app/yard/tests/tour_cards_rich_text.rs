#![cfg(feature = "dev")]

#[allow(dead_code)]
#[path = "../../../crates/yard_ui/tests/support/a11y.rs"]
mod a11y;
mod tour_cards_support;

use gpui::{
    AnyWindowHandle, Background, Bounds, ClipboardItem, DevicePixels, Font, FontId, FontMetrics,
    FontRun, FontStyle, FontWeight, GlyphId, LineLayout, NoopTextSystem, Pixels,
    PlatformTextSystem, RenderGlyphParams, Result, Size, TestAppContext, TextRenderingMode,
    VisualTestContext,
    accesskit::{Node, Role, TreeUpdate},
    point, px,
};
use serde_json::json;
use std::{
    borrow::Cow,
    sync::{Arc, Mutex},
};
use tour_cards_support::{
    BootedTour, EnvGuard, TourSpec, approx, contains_rect, focused_border_quads_in, lock_tests,
    no_menus, verify_tour_card_template_with_env,
    window_bars_support::{bounds, click, draw, resize},
};
use yard_test::{TestApp, capture_logs, capture_trace, press_key};
use yard_ui::{A11yPreferences, LabelSize, Menu, TextColor, set_system_a11y_preferences_for_test};

const TOUR: TourSpec = TourSpec::simple(
    "rich_text_tour",
    "rich-text-tour",
    "RICH_TEXT_TOUR",
    "spans",
    &[("rich_text_tour", rich_text_tour::init)],
)
.with_expected_titles(&["Rich text"])
.without_buttons();

const COPY: &str = if cfg!(target_os = "macos") {
    "cmd-c"
} else {
    "ctrl-c"
};
const SELECT_ALL: &str = if cfg!(target_os = "macos") {
    "cmd-a"
} else {
    "ctrl-a"
};

const CASES: &[&str] = &["spans", "links", "truncate", "selectable"];

const LINKS_ALLOWED_ID: &str = "rich-text-tour-links-allowed";
const LINKS_REFUSED_ID: &str = "rich-text-tour-links-refused";
const TRUNCATE_ONE_ID: &str = "rich-text-tour-truncate-one";
const TRUNCATE_LINK_ID: &str = "rich-text-tour-truncate-link";
const TRUNCATE_CODE_ID: &str = "rich-text-tour-truncate-code";
const SELECTABLE_SELECTOR: &str = "rich-text-tour-selectable";

const MENU_ROW_SELECTORS: [&str; 16] = [
    "menu-row-0",
    "menu-row-1",
    "menu-row-2",
    "menu-row-3",
    "menu-row-4",
    "menu-row-5",
    "menu-row-6",
    "menu-row-7",
    "menu-row-8",
    "menu-row-9",
    "menu-row-10",
    "menu-row-11",
    "menu-row-12",
    "menu-row-13",
    "menu-row-14",
    "menu-row-15",
];

#[derive(Clone, Debug, PartialEq)]
struct RecordedRun {
    text: String,
    font_id: FontId,
    font: Font,
}

#[derive(Clone, Debug, PartialEq)]
struct RecordedLine {
    text: String,
    font_size: Pixels,
    runs: Vec<RecordedRun>,
}

/// A `PlatformTextSystem` that assigns a distinct `FontId` per `Font` so GPUI preserves
/// font and decoration run boundaries, recording every shaped line and its resolved runs
/// while delegating metrics and layout geometry to `NoopTextSystem`.
#[derive(Default)]
struct RichTextRecorder {
    fonts: Mutex<Vec<Font>>,
    lines: Mutex<Vec<RecordedLine>>,
}

impl PlatformTextSystem for RichTextRecorder {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> Result<()> {
        NoopTextSystem.add_fonts(fonts)
    }

    fn all_font_names(&self) -> Vec<String> {
        NoopTextSystem.all_font_names()
    }

    fn font_id(&self, font: &Font) -> Result<FontId> {
        let mut fonts = self.fonts.lock().unwrap();
        if let Some(index) = fonts.iter().position(|existing| existing == font) {
            return Ok(FontId(index + 1));
        }
        fonts.push(font.clone());
        Ok(FontId(fonts.len()))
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
        let fonts = self.fonts.lock().unwrap();
        let mut offset = 0usize;
        let mut recorded_runs = Vec::with_capacity(runs.len());
        for run in runs {
            let end = (offset + run.len).min(text.len());
            if end > offset && text.is_char_boundary(offset) && text.is_char_boundary(end) {
                let font = fonts
                    .get(run.font_id.0.saturating_sub(1))
                    .cloned()
                    .unwrap_or_default();
                recorded_runs.push(RecordedRun {
                    text: text[offset..end].to_owned(),
                    font_id: run.font_id,
                    font,
                });
            }
            offset = end;
        }
        drop(fonts);
        self.lines.lock().unwrap().push(RecordedLine {
            text: text.to_owned(),
            font_size,
            runs: recorded_runs,
        });
        NoopTextSystem.layout_line(text, font_size, runs)
    }

    fn recommended_rendering_mode(&self, font: FontId, size: Pixels) -> TextRenderingMode {
        NoopTextSystem.recommended_rendering_mode(font, size)
    }
}

struct RecordedTour {
    cx: TestAppContext,
    app: TestApp,
    recorder: Arc<RichTextRecorder>,
}

impl RecordedTour {
    fn open(case: Option<&str>, width: f32, height: f32) -> Self {
        let _env = EnvGuard::set(case.map(|value| ("RICH_TEXT_TOUR", value)));
        let recorder = Arc::new(RichTextRecorder::default());
        let mut cx = TestAppContext::build_with_text_system(
            gpui::TestDispatcher::new(0),
            None,
            recorder.clone(),
        );
        cx.update(|cx| {
            set_system_a11y_preferences_for_test(
                cx,
                A11yPreferences {
                    high_contrast: None,
                    reduce_motion: None,
                    text_scale: Some(1.0),
                },
            );
        });
        let app = TestApp::builder()
            .application(yard::startup::application())
            .menus(no_menus)
            .settings(json!({
                "theme": {
                    "ui_font_size": 16.,
                    "ui_density": "default",
                    "mode": "dark"
                },
                "accessibility": {
                    "scale_text": false
                }
            }))
            .extension(
                "rich_text_tour",
                tour_cards_support::instrument_initializer("rich_text_tour", rich_text_tour::init),
            )
            .boot(&mut cx);
        tour_cards_support::open_requested_tour_pages(app.window().into(), &mut cx);
        let window: AnyWindowHandle = app.window().into();
        resize(window, &mut cx, width, height);
        Self { cx, app, recorder }
    }

    fn visual(&self) -> VisualTestContext {
        self.app.visual(&self.cx)
    }

    fn redraw(&mut self) {
        let window: AnyWindowHandle = self.app.window().into();
        draw(window, &mut self.cx);
    }

    fn resize_and_draw(&mut self, width: f32, height: f32) {
        let window: AnyWindowHandle = self.app.window().into();
        resize(window, &mut self.cx, width, height);
    }

    fn shaped_lines(&mut self) -> Vec<RecordedLine> {
        self.recorder.lines.lock().unwrap().clear();
        self.cx
            .read(|cx| cx.text_system().add_fonts(vec![]).unwrap());
        self.redraw();
        self.recorder.lines.lock().unwrap().clone()
    }
}

fn open(case: Option<&str>) -> BootedTour {
    let mut tour = BootedTour::open_with_env(TOUR, case, 16., 1400., 1100.);
    tour.redraw();
    tour
}

fn subtract_recorded_baseline(
    all: Vec<RecordedLine>,
    baseline: &[RecordedLine],
) -> Vec<RecordedLine> {
    let mut remaining: Vec<RecordedLine> = baseline.to_vec();
    let mut out = Vec::new();
    for line in all {
        if let Some(pos) = remaining
            .iter()
            .position(|base| base.text == line.text && approx(base.font_size, line.font_size))
        {
            remaining.remove(pos);
        } else if !line.text.is_empty() {
            out.push(line);
        }
    }
    out
}

fn clipboard(visual: &VisualTestContext) -> String {
    visual
        .read(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
        .expect("expected text in the test clipboard")
}

fn seed_clipboard(visual: &mut VisualTestContext) {
    visual.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("untouched".into())));
}

fn rendered_tree(visual: &mut VisualTestContext, id: &'static str) -> TreeUpdate {
    let drawn = a11y::draw_tree(visual);
    let card = bounds(visual, TOUR.card_selector());
    let scale = visual.update(|window, _| window.scale_factor());
    let in_card = |node: &Node| {
        node.bounds().is_some_and(|rect| {
            let x0 = px((rect.x0 / f64::from(scale)) as f32);
            let y0 = px((rect.y0 / f64::from(scale)) as f32);
            let x1 = px((rect.x1 / f64::from(scale)) as f32);
            let y1 = px((rect.y1 / f64::from(scale)) as f32);
            x0 >= card.left() - px(1.)
                && x1 <= card.right() + px(1.)
                && y0 >= card.top() - px(1.)
                && y1 <= card.bottom() + px(1.)
        })
    };
    let mut labels: Vec<_> = drawn
        .nodes
        .iter()
        .filter(|(nid, node)| {
            node.role() == Role::Label
                && in_card(node)
                && a11y::parent_of(&drawn, *nid)
                    .is_none_or(|pid| a11y::node(&drawn, pid).role() != Role::Group)
                && node.value().is_some_and(|v| v.ends_with('…'))
        })
        .map(|(nid, node)| (*nid, node.bounds().unwrap().y0))
        .collect();
    labels.sort_by(|a, b| a.1.total_cmp(&b.1));
    let mut groups: Vec<_> = drawn
        .nodes
        .iter()
        .filter(|(_, node)| {
            node.role() == Role::Group
                && node.label().is_none()
                && node.value().is_none()
                && in_card(node)
                && node
                    .children()
                    .iter()
                    .any(|cid| a11y::node(&drawn, *cid).role() == Role::Link)
        })
        .map(|(nid, node)| (*nid, node.bounds().unwrap().y0))
        .collect();
    groups.sort_by(|a, b| a.1.total_cmp(&b.1));
    let root_id = match id {
        LINKS_ALLOWED_ID => {
            groups
                .iter()
                .find(|(nid, _)| {
                    a11y::descendants(&drawn, *nid).iter().any(|(_, n)| {
                        n.role() == Role::Link
                            && n.url()
                                .is_some_and(|u| u.to_ascii_lowercase().starts_with("https://"))
                    })
                })
                .unwrap_or_else(|| panic!("missing `{id}` in drawn tree"))
                .0
        }
        LINKS_REFUSED_ID => {
            groups
                .iter()
                .find(|(nid, _)| {
                    a11y::descendants(&drawn, *nid).iter().any(|(_, n)| {
                        n.role() == Role::Link
                            && n.url()
                                .is_some_and(|u| u.to_ascii_lowercase().starts_with("javascript:"))
                    })
                })
                .unwrap_or_else(|| panic!("missing `{id}` in drawn tree"))
                .0
        }
        TRUNCATE_ONE_ID => {
            labels
                .first()
                .unwrap_or_else(|| panic!("missing `{id}` in drawn tree"))
                .0
        }
        TRUNCATE_CODE_ID => {
            labels
                .last()
                .unwrap_or_else(|| panic!("missing `{id}` in drawn tree"))
                .0
        }
        TRUNCATE_LINK_ID => {
            groups
                .first()
                .unwrap_or_else(|| panic!("missing `{id}` in drawn tree"))
                .0
        }
        other => panic!("unexpected RichText id `{other}`"),
    };
    a11y::subtree(&drawn, root_id)
}

fn tree_root(tree: &TreeUpdate) -> &Node {
    let root_id = tree.tree.as_ref().expect("tree root").root;
    &tree
        .nodes
        .iter()
        .find(|(id, _)| *id == root_id)
        .expect("root node present")
        .1
}

fn tree_links(tree: &TreeUpdate) -> Vec<(usize, String, String)> {
    tree.nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::Link)
        .enumerate()
        .map(|(index, (_, node))| {
            (
                index,
                node.label().unwrap_or_default().to_owned(),
                node.url().unwrap_or_default().to_owned(),
            )
        })
        .collect()
}

fn linked_group_text(tree: &TreeUpdate) -> String {
    let root = tree_root(tree);
    assert_eq!(root.role(), Role::Group);
    assert!(root.value().is_none(), "linked RichText Group has no value");
    root.children()
        .iter()
        .map(|child| {
            let node = &tree
                .nodes
                .iter()
                .find(|(id, _)| id == child)
                .expect("child node present")
                .1;
            match node.role() {
                Role::Label => node.value().expect("text Label has a value"),
                Role::Link => node.label().expect("Link has a label"),
                role => panic!("unexpected linked RichText child {role:?}"),
            }
        })
        .collect()
}

fn tree_height_px(visual: &mut VisualTestContext, tree: &TreeUpdate) -> Pixels {
    let scale = visual.update(|window, _| window.scale_factor());
    let rect = tree_root(tree)
        .bounds()
        .expect("rendered RichText root node has bounds");
    px(((rect.y1 - rect.y0) / f64::from(scale)) as f32)
}

fn link_selector(id: &str, index: usize) -> &'static str {
    Box::leak(format!("{id}/link/{index}").into_boxed_str())
}

fn urls_match(actual: &str, expected: &str) -> bool {
    actual
        .trim_end_matches('/')
        .eq_ignore_ascii_case(expected.trim_end_matches('/'))
}

fn has_credentials_url(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return false;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    authority.contains('@')
}

fn is_vietnamese_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{0102}'..='\u{0103}'
            | '\u{0110}'..='\u{0111}'
            | '\u{01A0}'..='\u{01A1}'
            | '\u{01AF}'..='\u{01B0}'
            | '\u{1EA0}'..='\u{1EF9}'
    )
}

fn is_cjk_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{3040}'..='\u{30FF}'
            | '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{AC00}'..='\u{D7AF}'
    )
}

fn is_emoji_char(ch: char) -> bool {
    matches!(ch, '\u{2600}'..='\u{27BF}' | '\u{1F300}'..='\u{1FAFF}')
}

fn has_code_chip_in(visual: &mut VisualTestContext, area: Bounds<Pixels>) -> bool {
    visual.update(|window, cx| {
        let chip_bg = Background::from(
            yard_ui::color("element_background", cx).expect("element_background color"),
        );
        let scale = window.scale_factor();
        let to_px = |value: gpui::ScaledPixels| px(value.as_f32() / scale);
        window.painted_quads().into_iter().any(|quad| {
            if quad.background != chip_bg {
                return false;
            }
            let rect = Bounds::new(quad.bounds.origin.map(to_px), quad.bounds.size.map(to_px));
            rect.size.width > px(0.)
                && rect.size.height > px(0.)
                && contains_rect(area.dilate(px(1.)), rect)
        })
    })
}

fn group_count(visual: &mut VisualTestContext) -> usize {
    (0..16)
        .take_while(|&index| visual.debug_bounds(TOUR.group_selector(index)).is_some())
        .count()
}

fn subtract_strings(all: Vec<String>, baseline: &[String]) -> Vec<String> {
    let mut remaining: Vec<String> = baseline.to_vec();
    let mut out = Vec::new();
    for line in all {
        if let Some(pos) = remaining.iter().position(|base| base == &line) {
            remaining.remove(pos);
        } else {
            out.push(line);
        }
    }
    out
}

fn small_lines(tour: &mut BootedTour) -> Vec<String> {
    tour.text.lines.lock().unwrap().clear();
    tour.text.sized.lock().unwrap().clear();
    tour.cx
        .read(|cx| cx.text_system().add_fonts(vec![]).unwrap());
    tour.redraw();
    tour.text
        .sized
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, size)| approx(*size, px(12.)))
        .map(|(text, _)| text.clone())
        .collect()
}

fn recorded_small_lines(tour: &mut RecordedTour) -> Vec<String> {
    tour.shaped_lines()
        .into_iter()
        .filter(|line| approx(line.font_size, px(12.)))
        .map(|line| line.text)
        .collect()
}

fn click_menu_item(visual: &mut VisualTestContext, label: &str) {
    let (_, root, rows) = visual
        .update(|window, cx| Menu::a11y_nodes(window, cx))
        .expect("expected a context menu to be open");
    assert_eq!(root.role(), Role::Menu);
    let mut labels = Vec::new();
    let mut target_index = None;
    for (index, (_, node)) in rows.into_iter().enumerate() {
        if node.role() != Role::MenuItem {
            continue;
        }
        let item_label = node.label().unwrap_or_default().to_owned();
        let enabled = !node.is_disabled();
        if item_label == label {
            assert!(
                enabled,
                "context menu item {label:?} must be enabled before clicking"
            );
            target_index = Some(index);
        }
        labels.push((item_label, enabled));
    }
    let index = target_index.unwrap_or_else(|| {
        panic!("context menu item {label:?} not found in {labels:?}");
    });
    click(visual, MENU_ROW_SELECTORS[index]);
}

fn status_shows_copied_summary(status: &str, copied: &str) -> bool {
    let byte_len = copied.len().to_string();
    let char_len = copied.chars().count().to_string();
    if status.contains(&byte_len) || status.contains(&char_len) {
        return true;
    }
    let trimmed = copied.trim();
    let lower_status = status.to_lowercase();
    let preview: String = trimmed.chars().take(6).collect();
    if preview.chars().count() >= 4 && lower_status.contains(&preview.to_lowercase()) {
        return true;
    }
    if let Some(first_word) = trimmed.split_whitespace().next()
        && first_word.chars().count() >= 4
        && lower_status.contains(&first_word.to_lowercase())
    {
        return true;
    }
    false
}

#[test]
fn rich_text_tour_follows_the_shared_card_template_in_every_case() {
    let _lock = lock_tests();
    for &case in CASES {
        verify_tour_card_template_with_env(TOUR, case);
        let tour = open(Some(case));
        let mut visual = tour.visual();
        let groups = group_count(&mut visual);
        assert!(
            groups >= 1,
            "{case}: expected at least one group in the card"
        );
        for index in 0..groups {
            let group = bounds(&mut visual, TOUR.group_selector(index));
            let heading = bounds(&mut visual, TOUR.heading_selector(index));
            let status = bounds(&mut visual, TOUR.status_selector(index));
            assert!(
                contains_rect(group, heading),
                "{case}: group {index} must contain its heading"
            );
            assert!(
                contains_rect(group, status),
                "{case}: group {index} must contain its status line"
            );
        }
    }
}

#[test]
fn spans_tour_draws_every_inline_style_code_font_semantic_color_and_scripts() {
    let _lock = lock_tests();
    let baseline = RecordedTour::open(None, 1400., 1100.).shaped_lines();
    let mut tour = RecordedTour::open(Some("spans"), 1400., 1100.);
    let all_lines = tour.shaped_lines();
    let card_lines = subtract_recorded_baseline(all_lines, &baseline);
    let body_lines: Vec<&RecordedLine> = card_lines
        .iter()
        .filter(|line| approx(line.font_size, px(14.)))
        .collect();
    assert!(
        !body_lines.is_empty(),
        "spans tour must shape 14 px RichText body lines; got {card_lines:?}"
    );

    let mut visual = tour.visual();
    let card = bounds(&mut visual, TOUR.card_selector());

    let ui_family = visual.read(|cx| yard_ui::ui_font(cx).family);
    let code_family = visual.read(|cx| yard_ui::code_font(cx).family);
    assert_eq!(code_family.as_ref(), "Lilex");

    let all_body_runs: Vec<&RecordedRun> = body_lines.iter().flat_map(|line| &line.runs).collect();

    assert!(
        all_body_runs.iter().any(|run| {
            run.font.family == ui_family
                && run.font.weight >= FontWeight::BOLD
                && run.font.style == FontStyle::Normal
        }),
        "spans tour must include a bold run in the UI font; runs={all_body_runs:?}"
    );
    assert!(
        all_body_runs.iter().any(|run| {
            run.font.family == ui_family
                && run.font.weight == FontWeight::NORMAL
                && run.font.style == FontStyle::Italic
        }),
        "spans tour must include an italic run in the UI font; runs={all_body_runs:?}"
    );
    assert!(
        all_body_runs.iter().any(|run| {
            run.font.family == ui_family
                && run.font.weight >= FontWeight::BOLD
                && run.font.style == FontStyle::Italic
        }),
        "spans tour must include a bold italic run in the UI font; runs={all_body_runs:?}"
    );
    assert!(
        all_body_runs
            .iter()
            .any(|run| run.font.family == code_family),
        "spans tour must include inline code shaped in the code font ({code_family}); runs={all_body_runs:?}"
    );
    assert!(
        has_code_chip_in(&mut visual, card),
        "spans tour inline code must paint its element_background chip inside the card"
    );

    let (default_color, underlines) = visual.update(|window, cx| {
        let scale = window.scale_factor();
        let to_px = |value: gpui::ScaledPixels| px(value.as_f32() / scale);
        let in_card: Vec<_> = window
            .painted_underlines()
            .into_iter()
            .filter(|underline| {
                let rect = Bounds::new(
                    underline.bounds.origin.map(to_px),
                    underline.bounds.size.map(to_px),
                );
                rect.size.width > px(0.) && contains_rect(card.dilate(px(1.)), rect)
            })
            .collect();
        (TextColor::Default.hsla(cx), in_card)
    });
    assert!(
        !underlines.is_empty(),
        "spans tour must paint a strikethrough run inside the card"
    );

    // RichText sets `underline: None`, and GPUI's `font_runs` splits consecutive same-FontId
    // runs only when color or strikethrough changes. Count transitions on maximal (paragraph)
    // lines so wrapped row reshapes do not double-count.
    let mut maximal_body_lines: Vec<&RecordedLine> = Vec::new();
    for &line in &body_lines {
        let is_duplicate = maximal_body_lines
            .iter()
            .any(|seen| seen.text == line.text && seen.runs == line.runs);
        let is_wrapped_fragment = body_lines
            .iter()
            .any(|other| other.text.len() > line.text.len() && other.text.contains(&line.text));
        if !is_duplicate && !is_wrapped_fragment {
            maximal_body_lines.push(line);
        }
    }
    let same_font_transitions: usize = maximal_body_lines
        .iter()
        .map(|line| {
            line.runs
                .windows(2)
                .filter(|pair| pair[0].font_id == pair[1].font_id)
                .count()
        })
        .sum();
    let has_colored_strike = underlines
        .iter()
        .any(|underline| underline.color != default_color);
    assert!(
        has_colored_strike || same_font_transitions > 2 * underlines.len(),
        "spans tour must include a semantic color span (observed {same_font_transitions} same-font decoration transitions vs {} painted strikethrough(s)); lines={maximal_body_lines:?}",
        underlines.len(),
    );

    let body_text: String = body_lines
        .iter()
        .map(|line| line.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        body_text.chars().any(is_vietnamese_char),
        "spans tour must include Vietnamese text; shaped={body_text:?}"
    );
    assert!(
        body_text.chars().any(is_cjk_char),
        "spans tour must include CJK text; shaped={body_text:?}"
    );
    assert!(
        body_text.chars().any(is_emoji_char),
        "spans tour must include emoji text; shaped={body_text:?}"
    );
}

#[test]
fn links_tour_opens_allowed_urls_refuses_disallowed_ones_in_status_and_supports_keyboard() {
    let _lock = lock_tests();
    let mut tour = open(Some("links"));
    let mut visual = tour.visual();

    let allowed_tree = rendered_tree(&mut visual, LINKS_ALLOWED_ID);
    let allowed_links = tree_links(&allowed_tree);
    let (https_idx, _, https_url) = allowed_links
        .iter()
        .find(|(_, _, url)| url.to_ascii_lowercase().starts_with("https://"))
        .cloned()
        .unwrap_or_else(|| {
            panic!("expected an https:// link in `{LINKS_ALLOWED_ID}`; got {allowed_links:?}")
        });
    let (mailto_idx, _, mailto_url) = allowed_links
        .iter()
        .find(|(_, _, url)| url.to_ascii_lowercase().starts_with("mailto:"))
        .cloned()
        .unwrap_or_else(|| {
            panic!("expected a mailto: link in `{LINKS_ALLOWED_ID}`; got {allowed_links:?}")
        });

    let refused_tree = rendered_tree(&mut visual, LINKS_REFUSED_ID);
    let refused_links = tree_links(&refused_tree);
    let (js_idx, _, js_url) = refused_links
        .iter()
        .find(|(_, _, url)| url.to_ascii_lowercase().starts_with("javascript:"))
        .cloned()
        .unwrap_or_else(|| {
            panic!("expected a javascript: link in `{LINKS_REFUSED_ID}`; got {refused_links:?}")
        });
    let (file_idx, _, file_url) = refused_links
        .iter()
        .find(|(_, _, url)| url.to_ascii_lowercase().starts_with("file:"))
        .cloned()
        .unwrap_or_else(|| {
            panic!("expected a file: link in `{LINKS_REFUSED_ID}`; got {refused_links:?}")
        });
    let (creds_idx, _, creds_url) = refused_links
        .iter()
        .find(|(_, _, url)| has_credentials_url(url))
        .cloned()
        .unwrap_or_else(|| {
            panic!(
                "expected an http(s):// URL with credentials in `{LINKS_REFUSED_ID}`; got {refused_links:?}"
            )
        });

    assert_eq!(visual.cx.opened_url(), None);

    // 1. Clicking allowed https:// and mailto: links opens through YARD's checked opener.
    let https_sel = link_selector(LINKS_ALLOWED_ID, https_idx);
    let mailto_sel = link_selector(LINKS_ALLOWED_ID, mailto_idx);
    capture_trace(|trace| {
        click(&mut visual, https_sel);
        tour.redraw();
        let opened = visual
            .cx
            .opened_url()
            .expect("clicking https:// link must open via checked opener");
        assert!(
            urls_match(&opened, &https_url),
            "expected {https_url:?} to open, got {opened:?}"
        );
        assert!(
            trace.groups().iter().any(|group| {
                group.name == "rich-text-link-open"
                    && group.fields.get("via").is_some_and(|via| via == "click")
            }),
            "expected rich-text-link-open{{via=click}} trace group: {:?}",
            trace.groups()
        );
        assert!(
            trace.group("external-open").is_some(),
            "allowed link must open through external-open"
        );
        assert!(
            !trace
                .lines()
                .iter()
                .any(|line| line.message.contains(&https_url)),
            "link URL must not appear in trace lines"
        );
    });

    click(&mut visual, mailto_sel);
    tour.redraw();
    let opened_mailto = visual
        .cx
        .opened_url()
        .expect("clicking mailto: link must open via checked opener");
    assert!(
        urls_match(&opened_mailto, &mailto_url),
        "expected {mailto_url:?} to open, got {opened_mailto:?}"
    );

    // 2. Clicking refused links (javascript:, file:, URL with credentials) never opens them
    //    and reports the refusal in the group's status line.
    let refused_rect = bounds(&mut visual, link_selector(LINKS_REFUSED_ID, js_idx));
    let refused_group = (0..group_count(&mut visual))
        .find(|&index| {
            let group = bounds(&mut visual, TOUR.group_selector(index));
            contains_rect(group, refused_rect)
        })
        .expect("refused links must sit inside a tour group");
    let refused_group_rect = bounds(&mut visual, TOUR.group_selector(refused_group));
    let refused_status_rect = bounds(&mut visual, TOUR.status_selector(refused_group));
    assert!(contains_rect(refused_group_rect, refused_status_rect));

    for (idx, url, expected_reason) in [
        (js_idx, js_url.as_str(), "scheme not allowed"),
        (creds_idx, creds_url.as_str(), "invalid url"),
        (file_idx, file_url.as_str(), "scheme not allowed"),
    ] {
        let before_opened = visual.cx.opened_url();
        let before_status = small_lines(&mut tour);
        capture_trace(|trace| {
            click(&mut visual, link_selector(LINKS_REFUSED_ID, idx));
            tour.redraw();
            assert_eq!(
                visual.cx.opened_url(),
                before_opened,
                "refused URL {url:?} must never reach GPUI open_url"
            );
            let ext_group = trace
                .group("external-open")
                .expect("refused link must go through external-open");
            assert!(
                trace
                    .lines_in(&ext_group)
                    .iter()
                    .any(|line| line.level == tracing::Level::INFO
                        && line.message.contains("refused")),
                "expected INFO refusal inside external-open for {url:?}: {:?}",
                trace.lines_in(&ext_group)
            );
            assert!(
                !trace.lines().iter().any(|line| line.message.contains(url)
                    || line.fields.values().any(|value| value.contains(url))),
                "refused URL {url:?} must not leak into trace logs"
            );
        });
        let after_status = small_lines(&mut tour);
        let changed = subtract_strings(after_status.clone(), &before_status);
        assert!(
            changed
                .iter()
                .any(|line| line.to_lowercase().contains(expected_reason)),
            "clicking refused link {url:?} must update the group status line with {expected_reason:?}; before={before_status:?}, after={after_status:?}, changed={changed:?}"
        );
    }

    // 3. Keyboard Tab reaches the https:// link with a focus ring and Enter opens it.
    let window: AnyWindowHandle = tour.app.window().into();
    visual.update(|window, cx| {
        window.blur(cx);
        window.activate_window();
    });
    draw(window, &mut tour.cx);

    let mut reached_https = false;
    for _ in 0..40 {
        press_key(&mut visual, "tab");
        draw(window, &mut tour.cx);
        let https_bounds = bounds(&mut visual, https_sel);
        if !focused_border_quads_in(&mut visual, https_bounds.dilate(px(4.))).is_empty() {
            reached_https = true;
            break;
        }
    }
    assert!(
        reached_https,
        "pressing Tab must focus `{https_sel}` with a visible focus ring"
    );

    capture_trace(|trace| {
        press_key(&mut visual, "enter");
        draw(window, &mut tour.cx);
        let opened = visual
            .cx
            .opened_url()
            .expect("pressing Enter on focused https:// link must open it");
        assert!(
            urls_match(&opened, &https_url),
            "expected Enter on focused link to open {https_url:?}, got {opened:?}"
        );
        assert!(
            trace.groups().iter().any(|group| {
                group.name == "rich-text-link-open"
                    && group.fields.get("via").is_some_and(|via| via == "key")
            }),
            "expected rich-text-link-open{{via=key}} trace group: {:?}",
            trace.groups()
        );
    });
}

#[test]
fn truncate_tour_clamps_one_line_and_multiline_inside_link_and_code_with_plain_ellipsis() {
    let _lock = lock_tests();
    let baseline = RecordedTour::open(None, 1400., 1100.).shaped_lines();
    let mut tour = RecordedTour::open(Some("truncate"), 1400., 1100.);
    let all_lines = tour.shaped_lines();
    let card_lines = subtract_recorded_baseline(all_lines, &baseline);
    let mut visual = tour.visual();
    let card = bounds(&mut visual, TOUR.card_selector());

    let line_height = (LabelSize::Default.rems().to_pixels(px(16.)) * 1.4).ceil();
    let ui_family = visual.read(|cx| yard_ui::ui_font(cx).family);
    let code_family = visual.read(|cx| yard_ui::code_font(cx).family);

    // 1. One-line clamp ends with an ellipsis and stays one row tall.
    let one_tree = rendered_tree(&mut visual, TRUNCATE_ONE_ID);
    let one_text = tree_root(&one_tree)
        .value()
        .expect("one-line truncated RichText exposes its clamped value");
    let one_height = tree_height_px(&mut visual, &one_tree);
    assert!(
        one_text.ends_with('…'),
        "`{TRUNCATE_ONE_ID}` must clamp with an ellipsis; got {one_text:?}"
    );
    assert!(
        approx(one_height, line_height),
        "`{TRUNCATE_ONE_ID}` must stay 1 line tall ({line_height:?}), got {one_height:?}"
    );

    // 2. Two/three-line clamp with cut inside the first link; trailing link past the cut is absent
    //    from both the accessibility tree and the tab sequence.
    let link_tree = rendered_tree(&mut visual, TRUNCATE_LINK_ID);
    let link_text = linked_group_text(&link_tree);
    let link_height = tree_height_px(&mut visual, &link_tree);
    assert!(
        link_text.ends_with('…'),
        "`{TRUNCATE_LINK_ID}` must clamp with an ellipsis; got {link_text:?}"
    );
    assert!(
        approx(link_height, line_height * 2.) || approx(link_height, line_height * 3.),
        "`{TRUNCATE_LINK_ID}` must clamp to 2 or 3 lines ({:?} or {:?}), got {link_height:?}",
        line_height * 2.,
        line_height * 3.,
    );
    let visible_links = tree_links(&link_tree);
    assert_eq!(
        visible_links.len(),
        1,
        "`{TRUNCATE_LINK_ID}` must expose only the cut first link in the accessibility tree; got {visible_links:?}"
    );
    assert!(
        visual
            .debug_bounds(link_selector(TRUNCATE_LINK_ID, 1))
            .is_none(),
        "trailing link past the cut must not mount a hitbox in `{TRUNCATE_LINK_ID}`"
    );
    let (first_idx, first_label, first_url) = &visible_links[0];
    assert_eq!(*first_idx, 0);
    let prefix_before_ellipsis = link_text.strip_suffix('…').unwrap();
    assert!(
        !first_label.is_empty() && prefix_before_ellipsis.ends_with(first_label.as_str()),
        "`{TRUNCATE_LINK_ID}` must cut inside a link so the visible link prefix ({first_label:?}) runs up to the ellipsis in {link_text:?}"
    );
    let link_start = prefix_before_ellipsis.len() - first_label.len();
    let unclamped_line = card_lines
        .iter()
        .find(|line| {
            approx(line.font_size, px(14.))
                && !line.text.ends_with('…')
                && line.text.starts_with(prefix_before_ellipsis)
                && line.text.len() > prefix_before_ellipsis.len()
        })
        .unwrap_or_else(|| {
            panic!(
                "expected unclamped paragraph for `{TRUNCATE_LINK_ID}` starting with {prefix_before_ellipsis:?}; shaped={card_lines:?}"
            )
        });
    let mut run_offset = 0usize;
    let mut first_link_run_idx = None;
    for (idx, run) in unclamped_line.runs.iter().enumerate() {
        if run_offset == link_start {
            first_link_run_idx = Some(idx);
            break;
        }
        run_offset += run.text.len();
    }
    let first_link_run_idx = first_link_run_idx.unwrap_or_else(|| {
        panic!("expected unclamped first link run at byte {link_start} in {unclamped_line:?}")
    });
    let unclamped_first_link = &unclamped_line.runs[first_link_run_idx].text;
    assert!(
        unclamped_first_link
            .strip_prefix(first_label.as_str())
            .is_some_and(|rest| !rest.is_empty()),
        "`{TRUNCATE_LINK_ID}` visible label ({first_label:?}) must be a strict prefix of the unclamped first link ({unclamped_first_link:?})"
    );
    assert!(
        unclamped_line.runs.len() > first_link_run_idx + 2,
        "`{TRUNCATE_LINK_ID}` fixture must include a trailing link past the cut; runs={:?}",
        unclamped_line.runs
    );
    let trailing_link_label = &unclamped_line.runs[first_link_run_idx + 2].text;
    assert!(
        !trailing_link_label.is_empty()
            && !link_text.contains(trailing_link_label.as_str())
            && visible_links.iter().all(|(_, label, url)| {
                label != trailing_link_label && !url.to_ascii_lowercase().starts_with("mailto:")
            }),
        "trailing link ({trailing_link_label:?}) past the cut must be absent from `{TRUNCATE_LINK_ID}` value ({link_text:?}) and accessibility tree ({visible_links:?})"
    );
    let cut_link_bounds = bounds(&mut visual, link_selector(TRUNCATE_LINK_ID, *first_idx));
    assert!(
        contains_rect(card, cut_link_bounds),
        "visible portion of cut link must remain clickable inside card"
    );

    let first_link_node_id = link_tree
        .nodes
        .iter()
        .find_map(|(id, node)| (node.role() == Role::Link).then_some(*id))
        .expect("cut first link node id present in accessibility tree");
    let window: AnyWindowHandle = tour.app.window().into();
    visual.update(|window, cx| {
        window.blur(cx);
        window.activate_window();
    });
    draw(window, &mut tour.cx);

    let mut visited = Vec::new();
    let mut chrome_stops = 0usize;
    let mut card_ring_stops = 0usize;
    let mut cut_link_hits = 0usize;
    for _ in 0..40 {
        press_key(&mut visual, "tab");
        draw(window, &mut tour.cx);
        let Some(focused) = visual.update(|window, cx| window.focused(cx)) else {
            break;
        };
        if visited.contains(&focused) {
            break;
        }
        visited.push(focused);
        let title = bounds(&mut visual, "yard-title-bar");
        let cases = bounds(&mut visual, "tour-cases:rich_text_tour");
        // The page tab and Cases row precede the card in the keyboard sequence.
        if !focused_border_quads_in(&mut visual, title).is_empty()
            || !focused_border_quads_in(&mut visual, cases).is_empty()
            || !focused_border_quads_in(
                &mut visual,
                gpui::Bounds::new(
                    gpui::point(px(0.), title.bottom()),
                    gpui::size(card.right(), cases.top() - title.bottom()),
                ),
            )
            .is_empty()
        {
            chrome_stops += 1;
            continue;
        }
        if !focused_border_quads_in(&mut visual, card.dilate(px(4.))).is_empty() {
            card_ring_stops += 1;
        }
        if !focused_border_quads_in(&mut visual, cut_link_bounds.dilate(px(4.))).is_empty() {
            cut_link_hits += 1;
            assert_eq!(
                rendered_tree(&mut visual, TRUNCATE_LINK_ID).focus,
                first_link_node_id,
                "focusing the visible cut link by Tab must report its accessibility node as focused"
            );
            press_key(&mut visual, "enter");
            draw(window, &mut tour.cx);
            let opened = visual
                .cx
                .opened_url()
                .expect("pressing Enter on the visible cut link must open its URL");
            assert!(
                urls_match(&opened, first_url),
                "Enter on cut link must open {first_url:?}, got {opened:?}"
            );
        }
    }
    assert_eq!(
        cut_link_hits, 1,
        "tab sequence must focus the visible cut link exactly once"
    );
    assert_eq!(
        card_ring_stops, 1,
        "no trailing link or other element inside the truncate card may receive tab focus"
    );
    assert_eq!(
        visited.len() - chrome_stops,
        1,
        "trailing link past the cut must be absent from the tab sequence (excluding title bar stops, only the visible cut link may be visited; visited={})",
        visited.len()
    );

    // 3. Two/three-line clamp with cut inside code; ellipsis drawn in plain UI font.
    let code_tree = rendered_tree(&mut visual, TRUNCATE_CODE_ID);
    let code_text = tree_root(&code_tree)
        .value()
        .expect("multi-line code clamp exposes its clamped value");
    let code_height = tree_height_px(&mut visual, &code_tree);
    assert!(
        code_text.ends_with('…'),
        "`{TRUNCATE_CODE_ID}` must clamp with an ellipsis; got {code_text:?}"
    );
    assert!(
        approx(code_height, line_height * 2.) || approx(code_height, line_height * 3.),
        "`{TRUNCATE_CODE_ID}` must clamp to 2 or 3 lines ({:?} or {:?}), got {code_height:?}",
        line_height * 2.,
        line_height * 3.,
    );
    let has_cut_code_with_plain_ellipsis = card_lines.iter().any(|line| {
        if !approx(line.font_size, px(14.)) || !line.text.ends_with('…') || line.runs.len() < 2 {
            return false;
        }
        let prev = &line.runs[line.runs.len() - 2];
        let last = &line.runs[line.runs.len() - 1];
        prev.font.family == code_family
            && last.text == "…"
            && last.font.family == ui_family
            && last.font.weight == FontWeight::NORMAL
            && last.font.style == FontStyle::Normal
    });
    assert!(
        has_cut_code_with_plain_ellipsis,
        "`{TRUNCATE_CODE_ID}` must cut inside a {code_family} code span followed by a plain {ui_family} ellipsis; shaped={card_lines:?}"
    );

    // 4. Narrowing the window keeps all three clamped with an ellipsis.
    drop(visual);
    tour.resize_and_draw(360., 1100.);
    let mut narrow_visual = tour.visual();
    for id in [TRUNCATE_ONE_ID, TRUNCATE_LINK_ID, TRUNCATE_CODE_ID] {
        let tree = rendered_tree(&mut narrow_visual, id);
        let text = if tree_root(&tree).role() == Role::Group {
            linked_group_text(&tree)
        } else {
            tree_root(&tree)
                .value()
                .expect("clamped RichText value in narrow window")
                .to_owned()
        };
        assert!(
            text.ends_with('…'),
            "`{id}` must remain truncated with an ellipsis at 360 px width; got {text:?}"
        );
    }
}

#[test]
fn selectable_tour_has_paragraphs_code_and_links_and_copies_plain_text_into_status() {
    let _lock = lock_tests();
    let baseline = RecordedTour::open(None, 1400., 1100.).shaped_lines();
    let mut tour = RecordedTour::open(Some("selectable"), 1400., 1100.);
    let initial_lines = subtract_recorded_baseline(tour.shaped_lines(), &baseline);

    let mut visual = tour.visual();
    let card = bounds(&mut visual, TOUR.card_selector());
    let group_0 = bounds(&mut visual, TOUR.group_selector(0));
    let status_0 = bounds(&mut visual, TOUR.status_selector(0));
    let selectable_rect = bounds(&mut visual, SELECTABLE_SELECTOR);
    assert!(
        contains_rect(group_0, selectable_rect),
        "`{SELECTABLE_SELECTOR}` must sit inside `{}`",
        TOUR.group_selector(0)
    );
    assert!(
        contains_rect(group_0, status_0),
        "group 0 must contain its status line"
    );

    // Code span present in the code font with its chip background.
    let code_family = visual.read(|cx| yard_ui::code_font(cx).family);
    assert!(
        initial_lines.iter().any(|line| {
            approx(line.font_size, px(14.))
                && line.runs.iter().any(|run| run.font.family == code_family)
        }),
        "selectable tour must include inline code in {code_family}; lines={initial_lines:?}"
    );
    assert!(
        has_code_chip_in(&mut visual, selectable_rect),
        "selectable tour inline code must paint its element_background chip"
    );

    // Click near the top-left of SelectableRichText to focus it without clicking a link.
    seed_clipboard(&mut visual);
    tour.redraw();
    let before_small = recorded_small_lines(&mut tour);

    let focus_point = point(
        selectable_rect.left() + px(2.),
        selectable_rect.top() + px(2.),
    );
    visual.simulate_click(focus_point, Default::default());
    tour.redraw();
    let in_rich_text_context = visual.update(|window, _| {
        window
            .context_stack()
            .iter()
            .any(|ctx| ctx.primary().is_some_and(|entry| entry.key == "RichText"))
    });
    assert!(
        in_rich_text_context,
        "`{SELECTABLE_SELECTOR}` must focus a SelectableRichText (key context `RichText`)"
    );

    // 1. With an empty selection, Copy leaves clipboard and status unchanged.
    capture_trace(|trace| {
        press_key(&mut visual, COPY);
        tour.redraw();
        assert_eq!(
            clipboard(&visual),
            "untouched",
            "Copy with an empty selection must leave the clipboard untouched"
        );
        assert!(
            trace.group("rich-text-copy").is_none(),
            "Copy with an empty selection must not emit rich-text-copy: {:?}",
            trace.groups()
        );
    });
    assert_eq!(
        recorded_small_lines(&mut tour),
        before_small,
        "Copy with an empty selection must leave the status line unchanged"
    );

    // 2. Select all and keyboard Copy puts multi-paragraph plain text on clipboard and updates status.
    let copied = capture_trace(|trace| {
        press_key(&mut visual, SELECT_ALL);
        press_key(&mut visual, COPY);
        tour.redraw();
        let text = clipboard(&visual);
        assert_ne!(
            text, "untouched",
            "select-all and copy must replace the test clipboard"
        );
        assert!(
            text.lines().filter(|line| !line.trim().is_empty()).count() >= 2,
            "selectable tour must have multiple paragraphs; copied={text:?}"
        );
        assert!(
            trace.groups().iter().any(|group| {
                group.name == "rich-text-copy"
                    && group.fields.get("kind").is_some_and(|k| k == "selection")
                    && group.fields.get("via").is_some_and(|v| v == "key")
            }),
            "expected rich-text-copy{{kind=selection, via=key}} trace group: {:?}",
            trace.groups()
        );
        assert!(
            !trace
                .lines()
                .iter()
                .any(|line| line.message.contains(&text)),
            "copied text must never appear in trace logs"
        );
        text
    });

    let after_key_copy = recorded_small_lines(&mut tour);
    let updated_status = subtract_strings(after_key_copy.clone(), &before_small);
    assert!(
        !updated_status.is_empty(),
        "copying from SelectableRichText must update the group's status line; before={before_small:?}, after={after_key_copy:?}"
    );
    assert!(
        updated_status
            .iter()
            .any(|status| status_shows_copied_summary(status, &copied)),
        "group status line must report what was copied (length or short preview of {copied:?}); updated={updated_status:?}"
    );

    // 3. Context menu Copy Link copies the link URL without opening it and updates the status line.
    seed_clipboard(&mut visual);
    let before_opened = visual.cx.opened_url();
    press_key(&mut visual, "tab");
    tour.redraw();
    press_key(&mut visual, "shift-f10");
    tour.redraw();
    let copied_url = capture_trace(|trace| {
        click_menu_item(&mut visual, "Copy Link");
        tour.redraw();
        assert!(
            visual
                .update(|window, cx| Menu::a11y_nodes(window, cx))
                .is_none(),
            "context menu must close after clicking Copy Link"
        );
        assert_eq!(
            visual.cx.opened_url(),
            before_opened,
            "Copy Link must not open the link"
        );
        let url = clipboard(&visual);
        assert_ne!(
            url, "untouched",
            "context menu Copy Link must replace the clipboard"
        );
        assert_ne!(
            url, copied,
            "context menu Copy Link must copy the link URL rather than the selection"
        );
        assert!(
            url.to_ascii_lowercase().starts_with("https://")
                || url.to_ascii_lowercase().starts_with("mailto:"),
            "context menu Copy Link must put the link URL on the clipboard; got {url:?}"
        );
        assert!(
            trace.groups().iter().any(|group| {
                group.name == "rich-text-copy"
                    && group.fields.get("kind").is_some_and(|k| k == "link")
                    && group.fields.get("via").is_some_and(|v| v == "menu")
            }),
            "expected rich-text-copy{{kind=link, via=menu}} trace group: {:?}",
            trace.groups()
        );
        assert!(
            !trace.lines().iter().any(|line| line.message.contains(&url)),
            "copied link URL must never appear in trace logs"
        );
        url
    });

    let after_link_copy = recorded_small_lines(&mut tour);
    let updated_link_status = subtract_strings(after_link_copy.clone(), &after_key_copy);
    assert!(
        !updated_link_status.is_empty(),
        "context menu Copy Link must update the group's status line; before={after_key_copy:?}, after={after_link_copy:?}"
    );
    assert!(
        updated_link_status
            .iter()
            .any(|status| status_shows_copied_summary(status, &copied_url)),
        "group status line must report the copied link URL ({copied_url:?}); updated={updated_link_status:?}"
    );

    // 4. Context menu Copy copies the active selection text and updates the status line.
    seed_clipboard(&mut visual);
    visual.simulate_click(focus_point, Default::default());
    tour.redraw();
    press_key(&mut visual, SELECT_ALL);
    tour.redraw();
    press_key(&mut visual, "shift-f10");
    tour.redraw();
    capture_trace(|trace| {
        click_menu_item(&mut visual, "Copy");
        tour.redraw();
        assert!(
            visual
                .update(|window, cx| Menu::a11y_nodes(window, cx))
                .is_none(),
            "context menu must close after clicking Copy"
        );
        assert_eq!(
            clipboard(&visual),
            copied,
            "context menu Copy must put the selection text on the clipboard"
        );
        assert!(
            trace.groups().iter().any(|group| {
                group.name == "rich-text-copy"
                    && group.fields.get("kind").is_some_and(|k| k == "selection")
                    && group.fields.get("via").is_some_and(|v| v == "menu")
            }),
            "expected rich-text-copy{{kind=selection, via=menu}} trace group: {:?}",
            trace.groups()
        );
        assert!(
            !trace
                .lines()
                .iter()
                .any(|line| line.message.contains(&copied)),
            "copied text must never appear in trace logs"
        );
    });

    let after_menu_copy = recorded_small_lines(&mut tour);
    let updated_menu_status = subtract_strings(after_menu_copy.clone(), &after_link_copy);
    assert!(
        !updated_menu_status.is_empty(),
        "context menu Copy must update the group's status line; before={after_link_copy:?}, after={after_menu_copy:?}"
    );
    assert!(
        updated_menu_status
            .iter()
            .any(|status| status_shows_copied_summary(status, &copied)),
        "group status line must report the copied selection ({copied:?}); updated={updated_menu_status:?}"
    );

    // 5. Tabbing from SelectableRichText reaches an inline link inside it and Enter activates it.
    let window: AnyWindowHandle = tour.app.window().into();
    visual.simulate_click(focus_point, Default::default());
    draw(window, &mut tour.cx);
    press_key(&mut visual, "tab");
    draw(window, &mut tour.cx);
    let link_rings = focused_border_quads_in(&mut visual, selectable_rect.dilate(px(4.)));
    assert!(
        !link_rings.is_empty()
            && link_rings
                .iter()
                .all(|(ring, _)| contains_rect(card, *ring)),
        "Tab from SelectableRichText must move keyboard focus to a link inside `{SELECTABLE_SELECTOR}`"
    );
    capture_trace(|trace| {
        press_key(&mut visual, "enter");
        draw(window, &mut tour.cx);
        let opened = visual
            .cx
            .opened_url()
            .expect("pressing Enter on focused link inside SelectableRichText must open it");
        assert!(
            urls_match(&opened, &copied_url),
            "Enter on the inline link must open the same URL copied by Copy Link ({copied_url:?}), got {opened:?}"
        );
        assert!(
            trace.groups().iter().any(|group| {
                group.name == "rich-text-link-open"
                    && group.fields.get("via").is_some_and(|via| via == "key")
            }),
            "pressing Enter on a link inside SelectableRichText must activate it via rich-text-link-open{{via=key}}: {:?}",
            trace.groups()
        );
    });
}

#[test]
fn unknown_rich_text_tour_case_warns_and_draws_nothing() {
    let _lock = lock_tests();
    let baseline_text = open(None).shaped_lines();
    capture_logs(|trace| {
        let mut unknown = open(Some("unknown-rich-text-case"));
        assert!(
            unknown
                .visual()
                .debug_bounds(TOUR.card_selector())
                .is_none(),
            "unknown case must not draw the tour card"
        );
        tour_cards_support::assert_refused_page(
            &mut unknown,
            &baseline_text,
            "rich_text_tour",
            true,
        );
        let warnings = trace.warnings();
        assert!(
            warnings.iter().any(|message| {
                message.contains("RICH_TEXT_TOUR") || message.contains("unknown-rich-text-case")
            }),
            "expected an unknown case warning: {warnings:?}"
        );
    });
}
