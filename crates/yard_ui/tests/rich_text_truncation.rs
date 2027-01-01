#[allow(dead_code)]
#[path = "support/a11y.rs"]
mod a11y;
#[allow(dead_code)]
#[path = "support/rich_text.rs"]
mod support;

use gpui::{
    FontStyle, FontWeight, IntoElement, SharedString, TestAppContext, accesskit::Role, div, point,
    px, size,
};
use std::{cell::RefCell, rc::Rc, sync::Arc};
use support::{CodeAwareTextSystem, Fixture, accessible_text};
use unicode_segmentation::UnicodeSegmentation;
use yard_ui::{LabelSize, RichText, RichTextLayout, Span, TextColor};

fn assert_valid_runs_and_graphemes(layout: &RichTextLayout, original: &str) {
    let mut offset = 0;
    for run in &layout.runs {
        assert!(run.len > 0, "layout must not contain zero-length runs");
        let end = offset + run.len;
        assert!(
            layout.text.is_char_boundary(offset)
                && layout.text.is_char_boundary(end)
                && end <= layout.text.len(),
            "run range {offset}..{end} invalid for {:?}",
            layout.text
        );
        offset = end;
    }
    assert_eq!(offset, layout.text.len());

    if layout.truncated {
        assert!(
            layout.text.ends_with('…'),
            "truncated text must end with ellipsis: {:?}",
            layout.text
        );
        let prefix = layout.text.strip_suffix('…').unwrap();
        assert!(
            original.starts_with(prefix),
            "truncated prefix {prefix:?} must be a prefix of original {original:?}"
        );
        let grapheme_ends: Vec<usize> = original
            .grapheme_indices(true)
            .map(|(idx, g)| idx + g.len())
            .collect();
        assert!(
            prefix.is_empty() || grapheme_ends.contains(&prefix.len()),
            "truncation cut at byte {} split a grapheme cluster in {original:?}",
            prefix.len()
        );
    }
}

fn assert_ellipsis_has_base_style(layout: &RichTextLayout, base_color: TextColor, cx: &gpui::App) {
    assert!(layout.truncated, "expected layout to be truncated");
    let last = layout.runs.last().expect("truncated layout has runs");
    let start = layout.text.len() - last.len;
    assert_eq!(
        &layout.text[start..],
        "…",
        "ellipsis must be its own trailing run so it never inherits link or code styles"
    );
    let ui_font = yard_ui::ui_font(cx);
    assert_eq!(last.font.family, ui_font.family);
    assert_eq!(last.font.weight, FontWeight::NORMAL);
    assert_eq!(last.font.style, FontStyle::Normal);
    assert_eq!(last.color, base_color.hsla(cx));
    assert!(last.background_color.is_none());
    assert!(last.underline.is_none());
    assert!(last.strikethrough.is_none());
}

#[gpui::test]
fn truncate_and_max_lines_clamp_only_when_overflowing_and_respect_hard_breaks(
    cx: &mut TestAppContext,
) {
    let mut fixture = Fixture::open(cx, 360., |_, _| div().into_any_element());

    fixture.visual.update(|window, cx| {
        let short = RichText::new().text("Short line").truncate();
        let short_layout = short.layout(px(360.), window, cx);
        assert!(!short_layout.truncated);
        assert_eq!(short_layout.line_count, 1);
        assert_eq!(short_layout.text, "Short line");
        assert_valid_runs_and_graphemes(&short_layout, short.plain_text());

        let long_text = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda";
        let single = RichText::new().text(long_text).truncate();
        let single_layout = single.layout(px(140.), window, cx);
        assert!(single_layout.truncated);
        assert_eq!(single_layout.line_count, 1);
        assert!(single_layout.text.len() < long_text.len());
        assert_valid_runs_and_graphemes(&single_layout, single.plain_text());
        assert_ellipsis_has_base_style(&single_layout, TextColor::Default, cx);

        let two_lines = RichText::new().text(long_text).max_lines(2);
        let two_layout = two_lines.layout(px(140.), window, cx);
        assert!(two_layout.truncated);
        assert_eq!(two_layout.line_count, 2);
        assert!(
            two_layout.text.len() > single_layout.text.len(),
            "max_lines(2) must keep more text than single-line truncate: {:?} vs {:?}",
            two_layout.text,
            single_layout.text
        );
        assert_valid_runs_and_graphemes(&two_layout, two_lines.plain_text());
        assert_ellipsis_has_base_style(&two_layout, TextColor::Default, cx);

        let fitting_two = RichText::new().text("Line one\nLine two").max_lines(2);
        let fitting_layout = fitting_two.layout(px(360.), window, cx);
        assert!(!fitting_layout.truncated);
        assert_eq!(fitting_layout.line_count, 2);
        assert_eq!(fitting_layout.text, "Line one\nLine two");

        let hard_overflow = RichText::new()
            .text("Line one\nLine two\nLine three")
            .max_lines(2);
        let hard_layout = hard_overflow.layout(px(360.), window, cx);
        assert!(hard_layout.truncated);
        assert_eq!(hard_layout.line_count, 2);
        assert!(
            !hard_layout.text.contains("Line three"),
            "third hard line must be clamped: {:?}",
            hard_layout.text
        );
        assert_ellipsis_has_base_style(&hard_layout, TextColor::Default, cx);
    });
}

#[gpui::test]
fn truncation_measures_on_shaped_runs_so_wider_code_font_fits(cx: &mut TestAppContext) {
    let text_system = CodeAwareTextSystem::default();
    let mut app =
        TestAppContext::build_with_text_system(cx.dispatcher.clone(), None, Arc::new(text_system));
    let mut fixture = Fixture::open(&mut app, 360., |_, _| div().into_any_element());

    let sample = "abcdefghijklmnopqrstuvwx";
    let wrap_width = px(140.);

    fixture.visual.update(|window, cx| {
        let plain = RichText::new().text(sample).truncate();
        let code = RichText::new().code(sample).truncate();

        let plain_layout = plain.layout(wrap_width, window, cx);
        let code_layout = code.layout(wrap_width, window, cx);

        assert!(code_layout.truncated, "wide code text must truncate at 140px");
        assert!(
            code_layout.text.len() < plain_layout.text.len(),
            "Lilex code font is wider than UI font in CodeAwareTextSystem, so code must cut earlier: code={:?} vs plain={:?}",
            code_layout.text,
            plain_layout.text
        );
        assert_ellipsis_has_base_style(&code_layout, TextColor::Default, cx);

        let font_size = LabelSize::Default.rems().to_pixels(window.rem_size());
        let shaped = window
            .text_system()
            .shape_text(
                SharedString::from(code_layout.text.clone()),
                font_size,
                &code_layout.runs,
                None,
                None,
            )
            .expect("truncated runs shape cleanly");
        assert_eq!(shaped.len(), 1);
        assert!(
            shaped[0].width() <= wrap_width + px(0.5),
            "truncated code line width {:?} must fit inside wrap_width {:?}",
            shaped[0].width(),
            wrap_width
        );
    });
}

#[gpui::test]
fn cuts_inside_link_and_inside_code_keep_ellipsis_in_base_style_and_clip_link_hitbox(
    cx: &mut TestAppContext,
) {
    let clicked = Rc::new(RefCell::new(Vec::<String>::new()));
    let clicked_cb = clicked.clone();
    let mut fixture = Fixture::open(cx, 130., move |_, _| {
        let clicked = clicked_cb.clone();
        RichText::new()
            .id("cut-link")
            .color(TextColor::Muted)
            .text("See ")
            .link(
                "documentation-for-very-long-link-target",
                "https://example.com/long",
            )
            .truncate()
            .on_link(move |url, _, _| clicked.borrow_mut().push(url.to_owned()))
            .into_any_element()
    });

    fixture.visual.update(|window, cx| {
        let rt_link = RichText::new()
            .id("cut-link")
            .color(TextColor::Muted)
            .text("See ")
            .link(
                "documentation-for-very-long-link-target",
                "https://example.com/long",
            )
            .truncate();
        let layout = rt_link.layout(px(130.), window, cx);
        assert!(layout.truncated);
        assert_valid_runs_and_graphemes(&layout, rt_link.plain_text());
        assert_ellipsis_has_base_style(&layout, TextColor::Muted, cx);
        assert_eq!(layout.links.len(), 1, "partially visible link remains");
        let link = &layout.links[0];
        let ellipsis_start = layout.text.len() - "…".len();
        assert!(
            link.range.end <= ellipsis_start,
            "link byte range {:?} must stop before ellipsis at {ellipsis_start}",
            link.range
        );
        assert!(
            !link.label.contains('…'),
            "clipped link label must not include ellipsis: {:?}",
            link.label
        );
        assert_eq!(link.url.as_ref(), "https://example.com/long");

        // Cut inside inline code span.
        let rt_code = RichText::new()
            .color(TextColor::Muted)
            .text("Run ")
            .code("cargo_xtask_update_with_very_long_flag_name")
            .truncate();
        let code_layout = rt_code.layout(px(130.), window, cx);
        assert!(code_layout.truncated);
        assert_valid_runs_and_graphemes(&code_layout, rt_code.plain_text());
        assert_ellipsis_has_base_style(&code_layout, TextColor::Muted, cx);
        assert!(
            code_layout
                .runs
                .iter()
                .take(code_layout.runs.len() - 1)
                .any(|run| run.font.family == yard_ui::code_font(cx).family),
            "visible code prefix must still use Lilex"
        );
    });

    // Clicking the visible portion of the cut link activates it; clicking past
    // the link's right edge (on the ellipsis) must not activate the link.
    let link_bounds = fixture.bounds("cut-link/link/0");
    let container_bounds = fixture.bounds("rt-container");
    assert!(
        link_bounds.right() < container_bounds.right(),
        "visible link bounds {link_bounds:?} should stop before trailing ellipsis in {container_bounds:?}"
    );
    fixture.click("cut-link/link/0");
    assert_eq!(&*clicked.borrow(), &["https://example.com/long"]);

    let ellipsis_point = point(link_bounds.right() + px(2.), link_bounds.center().y);
    fixture.click_at(ellipsis_point);
    assert_eq!(
        clicked.borrow().len(),
        1,
        "clicking the ellipsis after a cut link must not open the link"
    );
}

#[gpui::test]
fn truncation_preserves_unicode_vietnamese_cjk_and_emoji_grapheme_boundaries(
    cx: &mut TestAppContext,
) {
    let mut fixture = Fixture::open(cx, 360., |_, _| div().into_any_element());

    let cases = [
        "Tiếng Việt có dấu và chữ e\u{301} kết hợp dài hơn khung hiển thị",
        "日本語の長いテキストと漢字テスト文字列を途中で省略する",
        "Deploy 🚀👩🏽‍💻🇻🇳🚀👩🏽‍💻🇻🇳🚀👩🏽‍💻🇻🇳 status",
        "Mix Tiếng Việt + 日本語 + 👩🏽‍💻 + code",
    ];

    fixture.visual.update(|window, cx| {
        for sample in cases {
            for width in [60., 95., 140., 200.] {
                let single = RichText::new().text(sample).truncate();
                let layout = single.layout(px(width), window, cx);
                assert_valid_runs_and_graphemes(&layout, single.plain_text());
                assert!(layout.line_count <= 1);
                if layout.truncated {
                    assert_ellipsis_has_base_style(&layout, TextColor::Default, cx);
                }

                let clamped = RichText::new().text(sample).max_lines(2);
                let multi = clamped.layout(px(width), window, cx);
                assert_valid_runs_and_graphemes(&multi, clamped.plain_text());
                assert!(multi.line_count <= 2);
                if multi.truncated {
                    assert_ellipsis_has_base_style(&multi, TextColor::Default, cx);
                }
            }
        }
    });
}

#[gpui::test]
fn truncation_adapts_across_narrow_wide_densities_and_20px_ui_font(cx: &mut TestAppContext) {
    let content = || {
        RichText::new()
            .id("scaled-rich")
            .text("Run ")
            .code("cargo xtask update --check")
            .text(" and review the ")
            .span(
                Span::new("release notes and upgrade checklist")
                    .bold()
                    .link("https://example.com/notes"),
            )
            .text(" before restarting the workspace.")
            .truncate()
    };

    for density in ["compact", "default", "comfortable"] {
        let mut results: Vec<(f32, f32, RichTextLayout)> = Vec::new();
        for window_width in [360., 1400.] {
            for font_size in [16., 20.] {
                let mut app = cx.new_app();
                let mut fixture = Fixture::open_with_window(
                    &mut app,
                    size(px(window_width), px(300.)),
                    px(window_width - 32.),
                    move |_, _| content().into_any_element(),
                );
                fixture.set_scale(density, font_size);
                let layout = fixture.visual.update(|window, cx| {
                    let layout = content().layout(px(window_width - 32.), window, cx);
                    assert_valid_runs_and_graphemes(&layout, content().plain_text());
                    assert_eq!(layout.line_count, 1);
                    if layout.truncated {
                        assert_ellipsis_has_base_style(&layout, TextColor::Default, cx);
                    }
                    layout
                });
                results.push((window_width, font_size, layout));
            }
        }

        let narrow_16 = &results[0].2;
        let narrow_20 = &results[1].2;
        let wide_16 = &results[2].2;
        let wide_20 = &results[3].2;

        assert!(
            narrow_16.truncated,
            "{density}: narrow 360px window at 16px should truncate"
        );
        assert!(
            narrow_20.truncated,
            "{density}: narrow 360px window at 20px should truncate"
        );
        assert!(
            narrow_20.text.len() <= narrow_16.text.len(),
            "{density}: 20px UI font must fit no more characters than 16px: {:?} vs {:?}",
            narrow_20.text,
            narrow_16.text
        );
        assert!(
            !wide_16.truncated && !wide_20.truncated,
            "{density}: wide 1400px window should fit without truncation"
        );
    }
}

#[gpui::test]
fn links_past_truncation_cut_are_removed_from_tab_order_hitboxes_and_accessibility(
    cx: &mut TestAppContext,
) {
    let opened = Rc::new(RefCell::new(Vec::<String>::new()));
    let opened_cb = opened.clone();
    let make = move || {
        let opened = opened_cb.clone();
        RichText::new()
            .id("cut-links")
            .link("First", "https://example.com/first")
            .text(" and a long filler sentence that definitely overflows the narrow container before ")
            .link("Hidden", "https://example.com/hidden")
            .truncate()
            .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
    };

    let render_make = make.clone();
    let mut fixture = Fixture::open(cx, 160., move |_, _| render_make().into_any_element());

    // 1. Layout and hitboxes contain only the first link.
    let layout = fixture
        .visual
        .update(|window, cx| make().layout(px(160.), window, cx));
    assert!(layout.truncated);
    assert_eq!(layout.links.len(), 1, "past-cut link must be dropped");
    assert_eq!(layout.links[0].label.as_ref(), "First");
    assert!(fixture.visual.debug_bounds("cut-links/link/0").is_some());
    assert!(
        fixture.visual.debug_bounds("cut-links/link/1").is_none(),
        "hidden link past the cut must have no hitbox"
    );

    // 2. Tab order visits: before -> link 0 -> after (never a hidden stop).
    assert_eq!(fixture.focused(), Some(fixture.before.clone()));
    fixture.key("tab");
    let link_focus = fixture.focused().expect("first visible link takes focus");
    assert_ne!(link_focus, fixture.before);
    assert_ne!(link_focus, fixture.after);
    fixture.key("enter");
    assert_eq!(&*opened.borrow(), &["https://example.com/first"]);

    fixture.key("tab");
    assert_eq!(
        fixture.focused(),
        Some(fixture.after.clone()),
        "hidden link past the cut must be removed from tab order"
    );

    // 3. Accessibility tree contains only the visible Role::Link child.
    let tree = a11y::draw_tree(&mut fixture.visual);
    let links: Vec<_> = tree
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::Link)
        .collect();
    assert_eq!(links.len(), 1, "only visible links appear in accessibility");
    assert_eq!(links[0].1.label(), Some("First"));
    assert_eq!(links[0].1.url(), Some("https://example.com/first"));
}

#[gpui::test]
fn max_lines_clamps_on_width_when_wide_linked_glyph_overflows_one_row(cx: &mut TestAppContext) {
    let text_system = CodeAwareTextSystem::default();
    let mut app =
        TestAppContext::build_with_text_system(cx.dispatcher.clone(), None, Arc::new(text_system));
    let mut fixture = Fixture::open(&mut app, 360., |_, _| div().into_any_element());

    // Choose a width that fits an ellipsis (`0.5 * font_size` in CodeAwareTextSystem)
    // but does not fit one wide CJK or emoji glyph (`1.0 * font_size`).
    let narrow_width = fixture.visual.update(|window, cx| {
        let font_size = LabelSize::Default.rems().to_pixels(yard_ui::ui_font_size(cx));
        let ellipsis_run = RichText::new().text("…").runs(cx);
        let ellipsis_width = window
            .text_system()
            .shape_line("…".into(), font_size, &ellipsis_run, None)
            .width();
        let cjk_run = RichText::new().text("漢").runs(cx);
        let cjk_width = window
            .text_system()
            .shape_line("漢".into(), font_size, &cjk_run, None)
            .width();
        assert!(
            ellipsis_width < cjk_width,
            "expected ellipsis ({ellipsis_width:?}) to be narrower than a wide glyph ({cjk_width:?})"
        );
        (ellipsis_width + cjk_width) / 2.0
    });

    for (kind, glyph, url) in [
        ("cjk", "漢", "https://example.com/cjk"),
        ("emoji", "🚀", "https://example.com/emoji"),
    ] {
        // 1. A single wide linked glyph with max_lines(2) overflows one row on width:
        //    it must clamp to an ellipsis instead of overflowing, with no visible link.
        let mut single_app = TestAppContext::build_with_text_system(
            cx.dispatcher.clone(),
            None,
            Arc::new(CodeAwareTextSystem::default()),
        );
        let mut single_fixture =
            Fixture::open(&mut single_app, narrow_width.into(), move |_, _| {
                RichText::new()
                    .id(format!("wide-{kind}"))
                    .link(glyph, url)
                    .max_lines(2)
                    .into_any_element()
            });
        single_fixture.visual.update(|window, cx| {
            let single = RichText::new()
                .id(format!("wide-{kind}"))
                .link(glyph, url)
                .max_lines(2);
            let layout = single.layout(narrow_width, window, cx);
            assert!(
                layout.truncated,
                "{kind}: single wide glyph overflowing narrow width {narrow_width:?} with max_lines(2) must clamp"
            );
            assert_eq!(layout.line_count, 1);
            assert_eq!(
                layout.text, "…",
                "{kind}: visible prefix is empty so only the ellipsis remains"
            );
            assert!(
                layout.links.is_empty(),
                "{kind}: link must follow the empty visible prefix and disappear"
            );
            assert_valid_runs_and_graphemes(&layout, single.plain_text());
            assert_ellipsis_has_base_style(&layout, TextColor::Default, cx);

            let font_size = LabelSize::Default.rems().to_pixels(yard_ui::ui_font_size(cx));
            let shaped = window
                .text_system()
                .shape_line(layout.text.clone().into(), font_size, &layout.runs, None);
            assert!(
                shaped.width() <= narrow_width + px(0.5),
                "{kind}: clamped row width {:?} must fit inside {narrow_width:?}",
                shaped.width()
            );
        });
        let snapshot = a11y::draw_tree(&mut single_fixture.visual);
        let (_, root) = a11y::find_by_role(&snapshot, Role::Label);
        assert_eq!(
            root.role(),
            Role::Label,
            "{kind}: when no link survives clamping, root role must become Label"
        );
        assert_eq!(
            root.value(),
            Some("…"),
            "{kind}: accessible text must follow the visible clamped text"
        );
        assert!(
            snapshot
                .nodes
                .iter()
                .all(|(_, node)| node.role() != Role::Link),
            "{kind}: clamped-away link must emit no AccessKit Link node"
        );

        // 2. A narrow link on row 1 followed by a wide linked glyph overflowing row 2:
        //    row 2 clamps on width while row 1's visible prefix and link remain.
        let mut two_app = TestAppContext::build_with_text_system(
            cx.dispatcher.clone(),
            None,
            Arc::new(CodeAwareTextSystem::default()),
        );
        let mut two_fixture = Fixture::open(&mut two_app, narrow_width.into(), move |_, _| {
            RichText::new()
                .id(format!("prefix-wide-{kind}"))
                .link("a", "https://example.com/a")
                .text("\n")
                .link(glyph, url)
                .max_lines(2)
                .into_any_element()
        });
        two_fixture.visual.update(|window, cx| {
            let two_row = RichText::new()
                .id(format!("prefix-wide-{kind}"))
                .link("a", "https://example.com/a")
                .text("\n")
                .link(glyph, url)
                .max_lines(2);
            let two_layout = two_row.layout(narrow_width, window, cx);
            assert!(
                two_layout.truncated,
                "{kind}: row 2 wide glyph overflowing narrow width with max_lines(2) must clamp"
            );
            assert_eq!(two_layout.line_count, 2);
            assert_eq!(two_layout.text, "a\n…");
            assert_eq!(
                two_layout.links.len(),
                1,
                "{kind}: only the visible row-1 link should remain"
            );
            assert_eq!(two_layout.links[0].label.as_ref(), "a");
            assert_eq!(two_layout.links[0].url.as_ref(), "https://example.com/a");
            assert_valid_runs_and_graphemes(&two_layout, two_row.plain_text());
            assert_ellipsis_has_base_style(&two_layout, TextColor::Default, cx);
        });
        let two_drawn = a11y::draw_tree(&mut two_fixture.visual);
        let (two_root_id, two_root) = a11y::find_by_role(&two_drawn, Role::Group);
        assert_eq!(two_root.role(), Role::Group);
        let two_snapshot = a11y::subtree(&two_drawn, two_root_id);
        assert_eq!(
            accessible_text(&two_snapshot),
            "a\n…",
            "{kind}: the group's children hold the visible clamped text"
        );
        let link_nodes: Vec<_> = two_snapshot
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == Role::Link)
            .collect();
        assert_eq!(
            link_nodes.len(),
            1,
            "{kind}: only the visible row-1 link should appear in accessibility"
        );
        assert_eq!(link_nodes[0].1.label(), Some("a"));
        assert_eq!(link_nodes[0].1.url(), Some("https://example.com/a"));
    }

    // 3. When rendered at `narrow_width`, the clamped-away wide glyph link has no hitbox or tab stop.
    let mut rendered_app = TestAppContext::build_with_text_system(
        cx.dispatcher.clone(),
        None,
        Arc::new(CodeAwareTextSystem::default()),
    );
    let mut rendered = Fixture::open_with_window(
        &mut rendered_app,
        size(px(360.), px(240.)),
        narrow_width,
        |_, _| {
            RichText::new()
                .id("rendered-wide-cjk")
                .link("漢", "https://example.com/cjk")
                .max_lines(2)
                .into_any_element()
        },
    );
    assert!(
        rendered
            .visual
            .debug_bounds("rendered-wide-cjk/link/0")
            .is_none(),
        "clamped-away wide glyph link must have no hitbox"
    );
    assert_eq!(rendered.focused(), Some(rendered.before.clone()));
    rendered.key("tab");
    assert_eq!(
        rendered.focused(),
        Some(rendered.after.clone()),
        "clamped-away wide glyph link must have no tab stop"
    );
}
