#[path = "support/picker.rs"]
mod support;

use gpui::{
    AppContext, Bounds, DevicePixels, Focusable, Font, FontId, FontMetrics, FontRun, GlyphId,
    LineLayout, NoopTextSystem, Pixels, PlatformTextSystem, RenderGlyphParams, Result, Size,
    TestAppContext, TestDispatcher, TextRenderingMode, VisualTestContext, px, size,
};
use std::{
    borrow::Cow,
    sync::{Arc, Mutex},
};
use support::{PickerHost, a11y, draw_settled, option_labels, selected_option, type_settled};
use yard_ui::{Picker, PickerItem};

#[derive(Clone, Debug)]
struct RecordedLine {
    text: String,
    runs: Vec<String>,
}

#[derive(Clone, Default)]
struct RunRecordingTextSystem {
    lines: Arc<Mutex<Vec<RecordedLine>>>,
}

impl RunRecordingTextSystem {
    fn clear(&self, visual: &VisualTestContext) {
        self.lines.lock().unwrap().clear();
        visual.read(|cx| cx.text_system().add_fonts(vec![]).unwrap());
    }

    fn runs_for(&self, expected_text: &str) -> Option<Vec<String>> {
        self.lines
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|line| line.text == expected_text)
            .map(|line| line.runs.clone())
    }
}

impl PlatformTextSystem for RunRecordingTextSystem {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> Result<()> {
        NoopTextSystem.add_fonts(fonts)
    }

    fn all_font_names(&self) -> Vec<String> {
        NoopTextSystem.all_font_names()
    }

    fn font_id(&self, font: &Font) -> Result<FontId> {
        NoopTextSystem.font_id(font)
    }

    fn font_metrics(&self, font_id: FontId) -> FontMetrics {
        NoopTextSystem.font_metrics(font_id)
    }

    fn typographic_bounds(&self, font_id: FontId, glyph_id: GlyphId) -> Result<Bounds<f32>> {
        NoopTextSystem.typographic_bounds(font_id, glyph_id)
    }

    fn advance(&self, font_id: FontId, glyph_id: GlyphId) -> Result<Size<f32>> {
        NoopTextSystem.advance(font_id, glyph_id)
    }

    fn glyph_for_char(&self, font_id: FontId, ch: char) -> Option<GlyphId> {
        NoopTextSystem.glyph_for_char(font_id, ch)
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
        let mut offset = 0usize;
        let mut slices = Vec::with_capacity(runs.len());
        for run in runs {
            let end = (offset + run.len).min(text.len());
            if end > offset && text.is_char_boundary(offset) && text.is_char_boundary(end) {
                slices.push(text[offset..end].to_owned());
            }
            offset = end;
        }
        self.lines.lock().unwrap().push(RecordedLine {
            text: text.to_owned(),
            runs: slices,
        });
        NoopTextSystem.layout_line(text, font_size, runs)
    }

    fn recommended_rendering_mode(&self, font_id: FontId, size: Pixels) -> TextRenderingMode {
        NoopTextSystem.recommended_rendering_mode(font_id, size)
    }
}

fn open_with_recorder(
    items: Vec<PickerItem>,
) -> (TestAppContext, VisualTestContext, RunRecordingTextSystem) {
    let recorder = RunRecordingTextSystem::default();
    let mut cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(recorder.clone()),
    );
    cx.update(|cx| {
        yard_ui::init(cx);
        yard_ui::bind_text_input_keys(cx);
    });
    let confirmed = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let window = cx.open_window(size(px(640.), px(480.)), move |window, cx| {
        let picker = cx.new(|cx| Picker::new(items, window, cx).label("Search"));
        let focus = picker.focus_handle(cx);
        window.focus(&focus, cx);
        PickerHost::new(picker, confirmed, cx)
    });
    let mut visual = VisualTestContext::from_window(window.into(), &cx);
    visual.simulate_accessibility_activation();
    (cx, visual, recorder)
}

#[test]
fn marks_cover_composed_and_decomposed_accents_emoji_offsets_middle_words_and_skip_alias_matches() {
    let composed = "a caf\u{00e9} b";
    let decomposed = "a cafe\u{0301} b";
    let emoji = "a \u{1f600} bcd z";
    let middle = "alpha middle omega";
    let subsequence = "alpha bequest beta";
    let alias_label = "l\u{1ec7}nh m\u{1ed9}t";
    let items = vec![
        PickerItem::new(composed),
        PickerItem::new(decomposed),
        PickerItem::new(emoji),
        PickerItem::new(middle),
        PickerItem::new(subsequence),
        PickerItem::new(alias_label).alias("yard: toggle zoom"),
    ];
    let (_cx, mut visual, recorder) = open_with_recorder(items);

    let cases: [(&str, &str, &[&str]); 6] = [
        ("e", composed, &["a caf", "\u{00e9}", " b"]),
        ("e", decomposed, &["a caf", "e\u{0301}", " b"]),
        ("cd", emoji, &["a \u{1f600} b", "cd", " z"]),
        ("mid", middle, &["alpha ", "mid", "dle omega"]),
        ("qe", subsequence, &["alpha be", "q", "u", "e", "st beta"]),
        ("toggle", alias_label, &[alias_label]),
    ];

    for (query, label, expected_runs) in cases {
        visual.simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-a"
        } else {
            "ctrl-a"
        });
        visual.simulate_keystrokes("backspace");
        type_settled(&mut visual, query);
        recorder.clear(&visual);
        let tree = draw_settled(&mut visual);
        let options = option_labels(&tree);
        assert!(
            options.iter().any(|candidate| candidate == label),
            "query {query:?} must list plain accessible label {label:?}: {options:?}"
        );
        let actual_runs = recorder
            .runs_for(label)
            .unwrap_or_else(|| panic!("label {label:?} was not drawn for query {query:?}"));
        let expected: Vec<String> = expected_runs.iter().map(|s| (*s).to_owned()).collect();
        assert_eq!(
            actual_runs, expected,
            "query {query:?} on {label:?} drew unexpected mark runs"
        );
    }

    // Accessible name stays the plain label even on a marked selected row.
    visual.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    });
    visual.simulate_keystrokes("backspace");
    type_settled(&mut visual, "mid");
    let tree = a11y::draw_active_tree(&mut visual);
    assert_eq!(selected_option(&tree), Some((0, middle.to_owned())));
}

#[test]
fn marks_highlight_matching_label_and_never_mark_detail() {
    let items = vec![
        PickerItem::new("alpha report.note").detail("alpha report/sub"),
        PickerItem::new("other.note").detail("alpha detail"),
        PickerItem::new("plain.note"),
        PickerItem::new("l\u{1ec7}nh m\u{1ed9}t")
            .detail("toggle zoom")
            .alias("yard: toggle zoom"),
    ];
    let (_cx, mut visual, recorder) = open_with_recorder(items);

    let select_all = if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    };

    let cases: [(&str, &str, &[&str], Option<&str>); 4] = [
        (
            "rep",
            "alpha report.note",
            &["alpha ", "rep", "ort.note"],
            Some("alpha report/sub"),
        ),
        (
            "alpha",
            "alpha report.note",
            &["alpha", " report.note"],
            Some("alpha report/sub"),
        ),
        (
            "toggle",
            "l\u{1ec7}nh m\u{1ed9}t",
            &["l\u{1ec7}nh m\u{1ed9}t"],
            Some("toggle zoom"),
        ),
        ("plain", "plain.note", &["plain", ".note"], None),
    ];

    for (query, label, expected_label_runs, detail) in cases {
        visual.simulate_keystrokes(select_all);
        visual.simulate_keystrokes("backspace");
        type_settled(&mut visual, query);
        recorder.clear(&visual);
        let tree = draw_settled(&mut visual);
        let expected_name = match detail {
            Some(detail) => format!("{label}, {detail}"),
            None => label.to_owned(),
        };
        assert_eq!(
            option_labels(&tree),
            [expected_name],
            "query {query:?} must match only {label:?}"
        );
        let actual_label_runs = recorder
            .runs_for(label)
            .unwrap_or_else(|| panic!("label {label:?} was not drawn for query {query:?}"));
        let expected_runs: Vec<String> = expected_label_runs
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        assert_eq!(
            actual_label_runs, expected_runs,
            "query {query:?} on {label:?} drew unexpected label runs"
        );
        if let Some(detail) = detail {
            let actual_detail_runs = recorder
                .runs_for(detail)
                .unwrap_or_else(|| panic!("detail {detail:?} was not drawn for query {query:?}"));
            assert_eq!(
                actual_detail_runs,
                vec![detail.to_owned()],
                "query {query:?} must never mark detail {detail:?}"
            );
        }
    }
}
