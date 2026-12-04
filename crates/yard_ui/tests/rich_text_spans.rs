#![cfg(feature = "dev")]

#[allow(dead_code)]
#[path = "support/rich_text.rs"]
mod support;

use gpui::{FontStyle, FontWeight, IntoElement, TestAppContext, TextRun};
use support::Fixture;
use yard_ui::{LabelSize, RichText, Span, TextColor};

fn run_slices<'a>(text: &'a str, runs: &'a [TextRun]) -> Vec<(&'a str, &'a TextRun)> {
    let mut offset = 0;
    let mut out = Vec::with_capacity(runs.len());
    for run in runs {
        let end = offset + run.len;
        assert!(
            text.is_char_boundary(offset) && text.is_char_boundary(end) && end <= text.len(),
            "run range {offset}..{end} out of bounds for {text:?}"
        );
        out.push((&text[offset..end], run));
        offset = end;
    }
    assert_eq!(
        offset,
        text.len(),
        "flattened runs must cover plain_text byte for byte"
    );
    out
}

#[gpui::test]
fn builder_and_combined_spans_flatten_to_expected_fonts_weights_styles_and_colors(
    cx: &mut TestAppContext,
) {
    cx.update(yard_ui::init);

    let rich = RichText::new()
        .text("Run ")
        .bold("build")
        .text(" ")
        .italic("quickly")
        .text(" ")
        .bold_italic("now")
        .text(" ")
        .strikethrough("old")
        .text(" ")
        .code("cargo xtask update")
        .text(" and read ")
        .link("docs", "https://example.com/docs")
        .text(" or ")
        .span(
            Span::new("upgrade guide")
                .bold()
                .link("https://example.com/guide"),
        )
        .text(" ")
        .span(
            Span::new("alert")
                .italic()
                .strikethrough()
                .color(TextColor::Error),
        )
        .text(" ")
        .span(Span::new("cmd()").code().bold().color(TextColor::Warning));

    assert_eq!(
        rich.plain_text(),
        "Run build quickly now old cargo xtask update and read docs or upgrade guide alert cmd()"
    );

    cx.read(|cx| {
        let ui_font = yard_ui::ui_font(cx);
        let code_font = yard_ui::code_font(cx);
        let default_color = TextColor::Default.hsla(cx);
        let accent = TextColor::Accent.hsla(cx);
        let error = TextColor::Error.hsla(cx);
        let warning = TextColor::Warning.hsla(cx);

        let text = rich.plain_text();
        let runs = rich.runs(cx);
        let slices = run_slices(text, &runs);

        let find = |needle: &str| -> &TextRun {
            slices
                .iter()
                .find(|(slice, _)| *slice == needle)
                .unwrap_or_else(|| panic!("missing flattened run for {needle:?}: {slices:?}"))
                .1
        };

        let plain = find("Run ");
        assert_eq!(plain.font.family, ui_font.family);
        assert_eq!(plain.font.weight, FontWeight::NORMAL);
        assert_eq!(plain.font.style, FontStyle::Normal);
        assert_eq!(plain.color, default_color);
        assert!(plain.background_color.is_none());
        assert!(plain.strikethrough.is_none());

        let bold = find("build");
        assert_eq!(bold.font.family, ui_font.family);
        assert_eq!(bold.font.weight, FontWeight::BOLD);
        assert_eq!(bold.font.style, FontStyle::Normal);
        assert_eq!(bold.color, default_color);

        let italic = find("quickly");
        assert_eq!(italic.font.family, ui_font.family);
        assert_eq!(italic.font.weight, FontWeight::NORMAL);
        assert_eq!(italic.font.style, FontStyle::Italic);
        assert_eq!(italic.color, default_color);

        let bold_italic = find("now");
        assert_eq!(bold_italic.font.family, ui_font.family);
        assert_eq!(bold_italic.font.weight, FontWeight::BOLD);
        assert_eq!(bold_italic.font.style, FontStyle::Italic);

        let strike = find("old");
        assert!(strike.strikethrough.is_some());

        let code = find("cargo xtask update");
        assert_eq!(
            code.font.family, code_font.family,
            "code span must use Lilex"
        );
        assert_eq!(code.font.weight, FontWeight::NORMAL);
        assert_eq!(code.font.style, FontStyle::Normal);

        let link = find("docs");
        assert_eq!(link.font.family, ui_font.family);
        assert_eq!(link.font.weight, FontWeight::NORMAL);
        assert_eq!(link.color, accent, "links must use text_accent");

        let bold_link = find("upgrade guide");
        assert_eq!(bold_link.font.family, ui_font.family);
        assert_eq!(bold_link.font.weight, FontWeight::BOLD);
        assert_eq!(bold_link.color, accent);

        let alert = find("alert");
        assert_eq!(alert.font.style, FontStyle::Italic);
        assert!(alert.strikethrough.is_some());
        assert_eq!(alert.color, error);

        let colored_code = find("cmd()");
        assert_eq!(colored_code.font.family, code_font.family);
        assert_eq!(colored_code.font.weight, FontWeight::BOLD);
        assert_eq!(colored_code.color, warning);
    });
}

#[gpui::test]
fn base_color_applies_to_uncolored_spans_without_overriding_links_or_explicit_span_colors(
    cx: &mut TestAppContext,
) {
    cx.update(yard_ui::init);

    let rich = RichText::new()
        .color(TextColor::Muted)
        .size(LabelSize::Small)
        .text("Muted ")
        .bold("still muted ")
        .span(Span::new("explicit success ").color(TextColor::Success))
        .link("accent link", "https://example.com/");

    cx.read(|cx| {
        let text = rich.plain_text();
        let runs = rich.runs(cx);
        let slices = run_slices(text, &runs);

        assert_eq!(slices[0].1.color, TextColor::Muted.hsla(cx));
        assert_eq!(slices[1].1.color, TextColor::Muted.hsla(cx));
        assert_eq!(slices[2].1.color, TextColor::Success.hsla(cx));
        assert_eq!(slices[3].1.color, TextColor::Accent.hsla(cx));
    });
}

#[gpui::test]
fn empty_spans_are_dropped_and_never_produce_zero_length_runs_or_links(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);

    let all_empty = RichText::new()
        .text("")
        .bold("")
        .italic("")
        .code("")
        .link("", "https://example.com/empty")
        .span(Span::new("").bold().link("https://example.com/empty2"));
    assert_eq!(all_empty.plain_text(), "");
    cx.read(|cx| {
        assert!(all_empty.runs(cx).is_empty());
    });

    let mixed = RichText::new()
        .text("")
        .text("alpha")
        .bold("")
        .link("", "https://example.com/ghost")
        .italic("beta")
        .span(Span::new("").code())
        .text("");
    assert_eq!(mixed.plain_text(), "alphabeta");
    cx.read(|cx| {
        let runs = mixed.runs(cx);
        assert!(
            runs.iter().all(|run| run.len > 0),
            "no zero-length runs allowed: {runs:?}"
        );
        let slices = run_slices(mixed.plain_text(), &runs);
        assert_eq!(slices.len(), 2);
        assert_eq!(slices[0].0, "alpha");
        assert_eq!(slices[1].0, "beta");
    });

    // Empty links must not produce link hitboxes or layout link entries.
    let mut fixture = Fixture::open(cx, 360., |_, _| {
        RichText::new()
            .id("empty-links")
            .link("", "https://example.com/ghost")
            .text("plain")
            .into_any_element()
    });
    assert!(
        fixture.visual.debug_bounds("empty-links/link/0").is_none(),
        "empty link span must be dropped"
    );
}

#[gpui::test]
fn line_breaks_normalize_crlf_cr_and_unicode_breaks_to_lf(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);

    let rich = RichText::new()
        .text("one\r\ntwo\rthree\u{85}four\u{2028}five\u{2029}six")
        .bold("\r\nseven\reight");

    let expected = "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight";
    assert_eq!(rich.plain_text(), expected);

    // Split CRLF across adjacent spans does not leave a stray CR.
    let split = RichText::new().text("first\r").bold("\nsecond");
    assert!(!split.plain_text().contains('\r'));

    cx.read(|cx| {
        let runs = rich.runs(cx);
        let slices = run_slices(expected, &runs);
        assert_eq!(slices[0].0, "one\ntwo\nthree\nfour\nfive\nsix");
        assert_eq!(slices[1].0, "\nseven\neight");
        assert_eq!(slices[1].1.font.weight, FontWeight::BOLD);
    });
}

#[gpui::test]
fn code_span_draws_a_background_chip_from_the_theme(cx: &mut TestAppContext) {
    let mut fixture = Fixture::open(cx, 360., |_, _| {
        RichText::new()
            .id("code-chip")
            .text("Run ")
            .code("cargo test")
            .into_any_element()
    });

    let has_run_bg = fixture.visual.read(|cx| {
        let rt = RichText::new().text("Run ").code("cargo test");
        let text = rt.plain_text();
        let runs = rt.runs(cx);
        run_slices(text, &runs)
            .into_iter()
            .find(|(slice, _)| *slice == "cargo test")
            .is_some_and(|(_, run)| run.background_color.is_some())
    });
    let has_painted_chip = fixture.visual.update(|window, _| {
        window
            .painted_quads()
            .iter()
            .any(|quad| quad.background != gpui::Background::default())
    });
    assert!(
        has_run_bg || has_painted_chip,
        "inline code spans must draw a quiet chip background from the theme"
    );
}
