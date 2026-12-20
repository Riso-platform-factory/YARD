// Alone in this binary: captures `tracing` output for `TextArea`'s
// `"text area layout"` trace event, which would race with any other test
// reaching the same callsite without a subscriber installed. Every test in
// this file takes `TRACE_LOCK` and runs inside
// `tracing::subscriber::with_default`.

#[allow(dead_code)]
#[path = "support/text_area_text_system.rs"]
mod text_system;

use gpui::{
    App, AppContext, Bounds, Context, Entity, Focusable, InteractiveElement, IntoElement,
    ParentElement, Pixels, Render, Styled, TestAppContext, VisualTestContext, Window, div,
    prelude::FluentBuilder, px, relative, size,
};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    ops::Range,
    rc::Rc,
    sync::{Arc, Mutex, MutexGuard},
};
use tracing::{
    Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
    subscriber::Interest,
};
use yard_ui::{Label, TextArea, bind_text_area_keys, h_flex, v_flex};

type FieldMap = BTreeMap<String, String>;
type LayoutTraceLog = Arc<Mutex<Vec<LayoutBuildEvent>>>;
type FrameLog = Rc<RefCell<Vec<FrameSample>>>;
type ShapedLog = Arc<Mutex<Vec<String>>>;
type LayoutFactory = fn(Option<f32>) -> DynamicLayout;

static TRACE_LOCK: Mutex<()> = Mutex::new(());

fn lock_trace() -> MutexGuard<'static, ()> {
    TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Default)]
struct Values(FieldMap);

impl Visit for Values {
    fn record_u64(&mut self, field: &Field, value: u64) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }

    fn record_f64(&mut self, field: &Field, value: f64) {
        self.0.insert(field.name().to_owned(), format!("{value}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().to_owned(), format!("{value:?}"));
    }
}

#[derive(Clone, Debug)]
struct LayoutBuildEvent {
    #[allow(dead_code)]
    level: Level,
    width: Option<String>,
    #[allow(dead_code)]
    text_len: Option<String>,
}

impl LayoutBuildEvent {
    fn width_px(&self) -> Option<f32> {
        self.width.as_deref()?.parse::<f32>().ok()
    }
}

#[derive(Clone, Default)]
struct LayoutTrace(LayoutTraceLog);

impl LayoutTrace {
    fn clear(&self) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    fn layout_builds(&self) -> Vec<LayoutBuildEvent> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl Subscriber for LayoutTrace {
    fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
        Interest::sometimes()
    }

    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        if !event.metadata().target().contains("text_area") {
            return;
        }
        let mut values = Values::default();
        event.record(&mut values);
        if values
            .0
            .get("message")
            .is_some_and(|message| message.trim_matches('"') == "text area layout")
        {
            self.0
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(LayoutBuildEvent {
                    level: *event.metadata().level(),
                    width: values.0.get("width").cloned(),
                    text_len: values.0.get("text_len").cloned(),
                });
        }
    }

    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}

#[derive(Clone, Copy, Debug)]
struct FrameSample {
    width: Pixels,
    height: Pixels,
    visual_rows: usize,
}

#[derive(Clone, Copy)]
enum WidthBound {
    Pixels(f32),
    Relative(f32),
}

#[derive(Clone, Copy)]
enum GridSizing {
    Fractional(u16),
    MinContent(u16),
    MaxContent { cols: u16, header_chars: usize },
}

#[derive(Clone, Copy)]
enum HostLayout {
    PercentageOfOddParent {
        parent_width: f32,
        fraction: f32,
    },
    FlexRowWithFixedSibling {
        row_width: f32,
        fixed_sibling: f32,
        trailing_flex_siblings: usize,
    },
    PercentageRowWithFixedSibling {
        parent_width: f32,
        row_fraction: f32,
        fixed_sibling: f32,
    },
    TrailingFlexColumnAfterFixedSibling {
        row_width: f32,
        fixed_sibling: f32,
    },
    FractionalOriginAndWidth {
        parent_width: f32,
        origin_fraction: f32,
        width_fraction: f32,
    },
    HFlexContentColumnWithMaxWidth {
        row_width: f32,
        origin_fraction: Option<f32>,
        header_chars: usize,
        max_width: WidthBound,
    },
    HFlexAutoWithMaxWidth {
        row_width: f32,
        origin_fraction: Option<f32>,
        max_width: WidthBound,
    },
    MinMaxBoundedParent {
        parent_width: f32,
        in_h_flex: bool,
        origin_fraction: Option<f32>,
        min_width: WidthBound,
        max_width: WidthBound,
    },
    GridCell {
        parent_width: f32,
        sizing: GridSizing,
    },
}

struct WidthHost {
    area: Entity<TextArea>,
    layout: HostLayout,
    frames: FrameLog,
}

impl Render for WidthHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let frames = self.frames.clone();
        let area_for_log = self.area.clone();
        let slot = div()
            .debug_selector(|| "width-test-slot".into())
            .w_full()
            .on_children_prepainted(move |children, _, cx| {
                if let Some(first) = children.first() {
                    frames.borrow_mut().push(FrameSample {
                        width: first.size.width,
                        height: first.size.height,
                        visual_rows: area_for_log.read(cx).visual_rows().len(),
                    });
                }
            })
            .child(self.area.clone());

        let container = match self.layout {
            HostLayout::PercentageOfOddParent {
                parent_width,
                fraction,
            } => div()
                .w(px(parent_width))
                .child(div().w(relative(fraction)).child(slot))
                .into_any_element(),
            HostLayout::FlexRowWithFixedSibling {
                row_width,
                fixed_sibling,
                trailing_flex_siblings,
            } => {
                let mut row = h_flex()
                    .items_start()
                    .w(px(row_width))
                    .child(div().w(px(fixed_sibling)).h(px(16.)).flex_none())
                    .child(div().flex_1().min_w_0().child(slot));
                for _ in 0..trailing_flex_siblings {
                    row = row.child(div().flex_1().min_w_0().h(px(16.)));
                }
                row.into_any_element()
            }
            HostLayout::PercentageRowWithFixedSibling {
                parent_width,
                row_fraction,
                fixed_sibling,
            } => div()
                .w(px(parent_width))
                .child(
                    h_flex()
                        .items_start()
                        .w(relative(row_fraction))
                        .child(div().w(px(fixed_sibling)).h(px(16.)).flex_none())
                        .child(div().flex_1().min_w_0().child(slot)),
                )
                .into_any_element(),
            HostLayout::TrailingFlexColumnAfterFixedSibling {
                row_width,
                fixed_sibling,
            } => h_flex()
                .items_start()
                .w(px(row_width))
                .child(div().w(px(fixed_sibling)).h(px(16.)).flex_none())
                .child(div().flex_1().min_w_0().h(px(16.)))
                .child(div().flex_1().min_w_0().child(slot))
                .into_any_element(),
            HostLayout::FractionalOriginAndWidth {
                parent_width,
                origin_fraction,
                width_fraction,
            } => h_flex()
                .items_start()
                .w(px(parent_width))
                .child(div().w(relative(origin_fraction)).h(px(16.)).flex_none())
                .child(div().w(relative(width_fraction)).flex_none().child(slot))
                .into_any_element(),
            HostLayout::HFlexContentColumnWithMaxWidth {
                row_width,
                origin_fraction,
                header_chars,
                max_width,
            } => {
                let mut row = h_flex().items_start().w(px(row_width));
                if let Some(fraction) = origin_fraction {
                    row = row.child(div().w(relative(fraction)).h(px(16.)).flex_none());
                }
                let column = v_flex()
                    .map(|el| match max_width {
                        WidthBound::Pixels(width) => el.max_w(px(width)),
                        WidthBound::Relative(fraction) => el.max_w(relative(fraction)),
                    })
                    .child(Label::new("m".repeat(header_chars)))
                    .child(slot);
                row.child(column).into_any_element()
            }
            HostLayout::HFlexAutoWithMaxWidth {
                row_width,
                origin_fraction,
                max_width,
            } => {
                let mut row = h_flex().items_start().w(px(row_width));
                if let Some(fraction) = origin_fraction {
                    row = row.child(div().w(relative(fraction)).h(px(16.)).flex_none());
                }
                let item = div()
                    .flex_auto()
                    .map(|el| match max_width {
                        WidthBound::Pixels(width) => el.max_w(px(width)),
                        WidthBound::Relative(fraction) => el.max_w(relative(fraction)),
                    })
                    .child(slot);
                row.child(item).into_any_element()
            }
            HostLayout::MinMaxBoundedParent {
                parent_width,
                in_h_flex,
                origin_fraction,
                min_width,
                max_width,
            } => {
                let bounded = div()
                    .map(|el| match min_width {
                        WidthBound::Pixels(width) => el.min_w(px(width)),
                        WidthBound::Relative(fraction) => el.min_w(relative(fraction)),
                    })
                    .map(|el| match max_width {
                        WidthBound::Pixels(width) => el.max_w(px(width)),
                        WidthBound::Relative(fraction) => el.max_w(relative(fraction)),
                    })
                    .child(slot);
                if in_h_flex {
                    let mut row = h_flex().items_start().w(px(parent_width));
                    if let Some(fraction) = origin_fraction {
                        row = row.child(div().w(relative(fraction)).h(px(16.)).flex_none());
                    }
                    row.child(bounded).into_any_element()
                } else {
                    div().w(px(parent_width)).child(bounded).into_any_element()
                }
            }
            HostLayout::GridCell {
                parent_width,
                sizing,
            } => match sizing {
                GridSizing::Fractional(cols) => div()
                    .w(px(parent_width))
                    .grid()
                    .grid_cols(cols)
                    .child(div().h(px(16.)))
                    .child(slot)
                    .child(div().h(px(16.)))
                    .into_any_element(),
                GridSizing::MinContent(cols) => div()
                    .w(px(parent_width))
                    .grid()
                    .grid_cols_min_content(cols)
                    .child(div().h(px(16.)))
                    .child(slot)
                    .child(div().h(px(16.)))
                    .into_any_element(),
                GridSizing::MaxContent { cols, header_chars } => div()
                    .w(px(parent_width))
                    .grid()
                    .grid_cols_max_content(cols)
                    .child(div().w(px(17.)).h(px(16.)))
                    .child(
                        v_flex()
                            .child(Label::new("m".repeat(header_chars)))
                            .child(slot),
                    )
                    .into_any_element(),
            },
        };

        div().size_full().child(container)
    }
}

struct WidthFixture {
    area: Entity<TextArea>,
    cx: VisualTestContext,
    frames: FrameLog,
    shaped: ShapedLog,
    min_rows: usize,
    max_rows: Option<usize>,
    line_height: Pixels,
    padding_y: Pixels,
}

impl WidthFixture {
    fn open(
        cx: &TestAppContext,
        scale_factor: f32,
        layout: HostLayout,
        min_rows: usize,
        max_rows: Option<usize>,
    ) -> Self {
        let shaped: ShapedLog = Arc::new(Mutex::new(Vec::new()));
        let backend = Arc::new(text_system::TestTextSystem::RecordShaping(shaped.clone()));
        let mut app = TestAppContext::build_with_text_system(cx.dispatcher.clone(), None, backend);
        app.update(|cx| {
            yard_ui::init(cx);
            bind_text_area_keys(cx);
        });
        let frames: FrameLog = Rc::default();
        let frames_for_host = frames.clone();
        let window = app.open_window(size(px(800.), px(600.)), move |window, cx| {
            let area = cx.new(|cx| {
                TextArea::new(window, cx)
                    .label("Message")
                    .auto_height(min_rows, max_rows)
            });
            WidthHost {
                area,
                layout,
                frames: frames_for_host,
            }
        });
        let host = window
            .root(&mut app)
            .expect("width fixture window has a root");
        let area = host.read_with(&app, |host, _| host.area.clone());
        let mut visual = VisualTestContext::from_window(window.into(), &app);
        visual.simulate_scale_factor_change(scale_factor);
        visual.update(|window, cx| {
            window.activate_window();
            area.focus_handle(cx).focus(window, cx);
        });
        let mut fixture = Self {
            area,
            cx: visual,
            frames,
            shaped,
            min_rows: min_rows.max(1),
            max_rows: max_rows.map(|max| max.max(min_rows.max(1))),
            line_height: Pixels::ZERO,
            padding_y: Pixels::ZERO,
        };
        fixture.draw();
        let actual_scale = fixture.scale_factor();
        assert!(
            (actual_scale - scale_factor).abs() < 1e-4,
            "expected scale_factor {scale_factor}, got {actual_scale}"
        );
        let (line_height, padding_y) = fixture.measure_line_height_and_padding();
        fixture.line_height = line_height;
        fixture.padding_y = padding_y;
        fixture
    }

    fn scale_factor(&mut self) -> f32 {
        self.cx.update(|window, _| window.scale_factor())
    }

    fn set_scale_factor(&mut self, scale_factor: f32) {
        self.cx.simulate_scale_factor_change(scale_factor);
        self.draw();
        let actual_scale = self.scale_factor();
        assert!(
            (actual_scale - scale_factor).abs() < 1e-4,
            "expected scale_factor {scale_factor}, got {actual_scale}"
        );
    }

    fn draw_once(&mut self) {
        self.cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }

    fn draw(&mut self) {
        self.draw_once();
        self.cx.run_until_parked();
    }

    fn clear_frames(&self) {
        self.frames.borrow_mut().clear();
    }

    fn recorded_frames(&self) -> Vec<FrameSample> {
        self.frames.borrow().clone()
    }

    fn clear_shaped(&self) {
        self.shaped.lock().unwrap().clear();
    }

    fn shaped_lines(&self) -> Vec<String> {
        self.shaped.lock().unwrap().clone()
    }

    fn set_text(&mut self, text: &str) {
        self.cx
            .update(|_, cx| self.area.update(cx, |area, cx| area.set_text(text, cx)));
        self.draw();
    }

    fn viewport(&mut self) -> Bounds<Pixels> {
        self.cx
            .debug_bounds("yard-text-area-viewport")
            .expect("the TextArea viewport was drawn")
    }

    fn root_bounds(&mut self) -> Bounds<Pixels> {
        self.cx
            .debug_bounds("yard-text-area")
            .expect("the TextArea root was drawn")
    }

    fn bounds_for_range(&mut self, range: Range<usize>) -> Bounds<Pixels> {
        use gpui::EntityInputHandler;
        let viewport = self.viewport();
        self.cx
            .update(|window, cx| {
                self.area.update(cx, |area, cx| {
                    area.bounds_for_range(range, viewport, window, cx)
                })
            })
            .expect("the TextArea reports bounds for the requested UTF-16 range")
    }

    fn measure_line_height_and_padding(&mut self) -> (Pixels, Pixels) {
        let viewport = self.viewport();
        let caret = self.bounds_for_range(0..0);
        let scroll_y = self.area.read_with(&self.cx, |area, _| area.scroll_y());
        let padding_y = caret.top() - viewport.top() + scroll_y;
        (caret.size.height, padding_y)
    }

    fn visual_rows_len(&mut self) -> usize {
        self.area
            .read_with(&self.cx, |area, _| area.visual_rows().len())
    }

    fn clamped_rows(&self, visual_rows: usize) -> usize {
        visual_rows
            .max(self.min_rows)
            .min(self.max_rows.unwrap_or(usize::MAX))
    }

    /// Asserts that every painted frame recorded in `self.frames` has a height whose
    /// row count equals `visual_rows().len()` (clamped) and matches the painted viewport.
    fn assert_every_frame_matches_visual_rows(&mut self, context: &str) {
        let frames = self.recorded_frames();
        assert!(
            !frames.is_empty(),
            "{context}: expected at least one painted frame"
        );
        let scale = self.scale_factor();
        // Measured layout height rounds up to device pixels (`ceil_to_device_pixel`),
        // so at 1.5x an odd logical height can sit up to 1/scale px above exact raw height.
        let height_tol = 1.0 / scale + 0.02;
        for (index, sample) in frames.iter().enumerate() {
            let clamped = self.clamped_rows(sample.visual_rows);
            let expected_height = self.line_height * clamped as f32 + self.padding_y * 2.;
            let implied_rows = ((f32::from(sample.height) - f32::from(self.padding_y) * 2.)
                / f32::from(self.line_height))
            .round() as usize;
            assert_eq!(
                implied_rows, clamped,
                "{context}: frame {index} height {:?} implies {implied_rows} rows, \
                 but visual_rows().len()={} (clamped={clamped}, expected height={expected_height:?}, \
                 snapped width={:?}, scale={scale})",
                sample.height, sample.visual_rows, sample.width,
            );
            assert!(
                (f32::from(sample.height) - f32::from(expected_height)).abs() <= height_tol,
                "{context}: frame {index} height {:?} does not match expected {expected_height:?} \
                 within {height_tol:.3} px (visual_rows={}, clamped={clamped}, scale={scale})",
                sample.height,
                sample.visual_rows,
            );
        }

        let latest = frames.last().copied().unwrap();
        let viewport = self.viewport();
        let root = self.root_bounds();
        assert!(
            (f32::from(viewport.size.height) - f32::from(latest.height)).abs() <= 0.5,
            "{context}: painted viewport height {:?} does not match frame height {:?}",
            viewport.size.height,
            latest.height,
        );
        assert!(
            (f32::from(root.size.height) - f32::from(viewport.size.height)).abs() <= 0.5,
            "{context}: TextArea root height {:?} does not match viewport height {:?}",
            root.size.height,
            viewport.size.height,
        );
        assert_eq!(
            self.visual_rows_len(),
            latest.visual_rows,
            "{context}: current visual_rows().len() disagrees with last painted frame"
        );
    }

    fn painted_content_width(&mut self) -> f32 {
        let viewport = self.viewport();
        let caret0 = self.bounds_for_range(0..0);
        let padding_x = caret0.left() - viewport.left();
        let caret_width = caret0.size.width;
        f32::from(viewport.size.width - padding_x * 2. - caret_width)
    }

    /// Asserts that the latest layout's wrap width is at most one device pixel
    /// narrower than the painted content width (bounds minus padding and caret
    /// width) and never wider than it.
    fn assert_wrap_width_within_one_device_pixel(&mut self, trace: &LayoutTrace, context: &str) {
        let viewport = self.viewport();
        assert!(
            viewport.size.width >= px(40.),
            "{context}: painted viewport width collapsed to {:?}",
            viewport.size.width
        );
        let scale = self.scale_factor();
        let one_dp = 1.0 / scale;
        let painted_content = self.painted_content_width();
        let builds = trace.layout_builds();
        let wrap_width = builds
            .iter()
            .rev()
            .find_map(LayoutBuildEvent::width_px)
            .unwrap_or_else(|| {
                panic!(
                    "{context}: expected at least one \"text area layout\" build event with width"
                )
            });
        let gap = painted_content - wrap_width;
        assert!(
            gap <= one_dp + 1e-3,
            "{context}: wrap width {wrap_width:.4} px is more than one device pixel ({one_dp:.4} px at {scale}x) \
             narrower than painted content width {painted_content:.4} px \
             (gap={gap:.4} px = {:.3} dp, painted viewport={viewport:?})",
            gap * scale,
        );
        assert!(
            wrap_width <= painted_content + 1e-3,
            "{context}: wrap width {wrap_width:.4} px exceeds painted content width {painted_content:.4} px \
             (overflow={:.4} px = {:.3} dp, painted viewport={viewport:?})",
            wrap_width - painted_content,
            (wrap_width - painted_content) * scale,
        );
    }

    /// Runs the three snapping checks (wrap width within 1 dp of painted content
    /// width, height row count matching `visual_rows().len()`, and unchanged
    /// redraws building no layout) across text at both sides of the wrap threshold.
    fn assert_snapping_checks_at_threshold(
        &mut self,
        trace: &LayoutTrace,
        threshold_text: &str,
        context: &str,
    ) {
        self.clear_frames();
        trace.clear();
        self.set_text(threshold_text);
        self.assert_wrap_width_within_one_device_pixel(trace, context);
        self.assert_every_frame_matches_visual_rows(context);
        self.assert_unchanged_redraws_skip_layout(trace, context);

        // One extra character crosses the wrap threshold; height, wrap width, and
        // unchanged redraws must all stay aligned.
        let plus_one = format!("{threshold_text}m");
        let plus_label = format!("{context} (+1 char)");
        self.clear_frames();
        trace.clear();
        self.set_text(&plus_one);
        self.assert_wrap_width_within_one_device_pixel(trace, &plus_label);
        self.assert_every_frame_matches_visual_rows(&plus_label);
        self.assert_unchanged_redraws_skip_layout(trace, &plus_label);
    }

    /// Redraws several unchanged frames and asserts that every frame keeps the matching
    /// height and nothing re-lays out or reshapes the text.
    fn assert_unchanged_redraws_skip_layout(&mut self, trace: &LayoutTrace, context: &str) {
        self.clear_frames();
        self.clear_shaped();
        trace.clear();

        for _ in 0..4 {
            self.draw_once();
        }
        self.cx.run_until_parked();

        self.assert_every_frame_matches_visual_rows(&format!("{context} (unchanged redraws)"));
        assert!(
            self.shaped_lines().is_empty(),
            "{context}: unchanged redraws unexpectedly reshaped lines: {:?}",
            self.shaped_lines()
        );
        let builds = trace.layout_builds();
        assert!(
            builds.is_empty(),
            "{context}: unchanged redraws rebuilt TextArea layout {} time(s): {builds:?}",
            builds.len()
        );
    }
}

#[gpui::test]
fn percentage_of_odd_parent_matches_snapped_height_and_skips_redraw_layout(
    cx: &mut TestAppContext,
) {
    let _lock = lock_trace();
    let trace = LayoutTrace::default();

    tracing::subscriber::with_default(trace.clone(), || {
        // With NoopTextSystem at 14px font (8.4px/char), unframed padding 2*8 + caret 2 = 18px:
        // - 14 "m"s need 117.6 + 18 = 135.6 px.
        // - 16 "m"s need 134.4 + 18 = 152.4 px.
        // - 18 "m"s need 151.2 + 18 = 169.2 px.
        // Each case below puts a wrap boundary strictly between Taffy's raw fractional width
        // and its device-pixel-snapped width.
        let cases = [
            (
                "2x snap-down (1/3 of odd 407px: raw 135.67 vs snapped 135.5)",
                2.0_f32,
                HostLayout::PercentageOfOddParent {
                    parent_width: 407.,
                    fraction: 1. / 3.,
                },
                "m".repeat(14),
            ),
            (
                "2x snap-up (1/3 of odd 457px: raw 152.33 vs snapped 152.5)",
                2.0_f32,
                HostLayout::PercentageOfOddParent {
                    parent_width: 457.,
                    fraction: 1. / 3.,
                },
                "m".repeat(16),
            ),
            (
                "1.5x snap-down (25% of odd 543px: raw 135.67 vs snapped 135.33)",
                1.5_f32,
                HostLayout::PercentageOfOddParent {
                    parent_width: 543.,
                    fraction: 0.25,
                },
                "m".repeat(14),
            ),
            (
                "1.5x snap-up (40% of odd 423px: raw 169.07 vs snapped 169.33)",
                1.5_f32,
                HostLayout::PercentageOfOddParent {
                    parent_width: 423.,
                    fraction: 0.4,
                },
                "m".repeat(18),
            ),
        ];

        for (label, scale, layout, boundary_line) in cases {
            let mut f = WidthFixture::open(cx, scale, layout, 1, Some(6));
            f.clear_frames();
            f.set_text(&boundary_line);
            f.assert_every_frame_matches_visual_rows(label);
            f.assert_unchanged_redraws_skip_layout(&trace, label);

            // Two boundary lines clamped by max_rows=3 also stay aligned with clamped visual rows.
            let mut clamped = WidthFixture::open(cx, scale, layout, 1, Some(3));
            let two_lines = format!("{boundary_line}\n{boundary_line}");
            clamped.clear_frames();
            clamped.set_text(&two_lines);
            clamped.assert_every_frame_matches_visual_rows(&format!("{label} (clamped max=3)"));
            clamped
                .assert_unchanged_redraws_skip_layout(&trace, &format!("{label} (clamped max=3)"));
        }

        // Switching scale factor live (2x -> 1.5x -> 2x) on 25% of odd 543px keeps height
        // and paint aligned on every frame and builds no layout on unchanged redraws.
        let mut live = WidthFixture::open(
            cx,
            2.0,
            HostLayout::PercentageOfOddParent {
                parent_width: 543.,
                fraction: 0.25,
            },
            1,
            Some(6),
        );
        live.clear_frames();
        live.set_text(&"m".repeat(14));
        live.assert_every_frame_matches_visual_rows("live scale 2x initial");
        live.assert_unchanged_redraws_skip_layout(&trace, "live scale 2x");

        live.clear_frames();
        live.set_scale_factor(1.5);
        live.assert_every_frame_matches_visual_rows("live scale 2x -> 1.5x");
        live.assert_unchanged_redraws_skip_layout(&trace, "live scale 1.5x");

        live.clear_frames();
        live.set_scale_factor(2.0);
        live.assert_every_frame_matches_visual_rows("live scale 1.5x -> 2x");
        live.assert_unchanged_redraws_skip_layout(&trace, "live scale back to 2x");
    });
}

#[gpui::test]
fn flex_child_with_fixed_sibling_matches_snapped_height_and_skips_redraw_layout(
    cx: &mut TestAppContext,
) {
    let _lock = lock_trace();
    let trace = LayoutTrace::default();

    tracing::subscriber::with_default(trace.clone(), || {
        let cases = [
            (
                "1.5x flex row with fixed sibling (300px row, 29px fixed + 2 flex_1)",
                1.5_f32,
                HostLayout::FlexRowWithFixedSibling {
                    row_width: 300.,
                    fixed_sibling: 29.,
                    trailing_flex_siblings: 1,
                },
                "m".repeat(14),
            ),
            (
                "2x flex row with fixed sibling (457px row, 50px fixed + 3 flex_1)",
                2.0_f32,
                HostLayout::FlexRowWithFixedSibling {
                    row_width: 457.,
                    fixed_sibling: 50.,
                    trailing_flex_siblings: 2,
                },
                "m".repeat(14),
            ),
            (
                "1.5x single flex_1 with fixed sibling inside 50% of odd 353px parent",
                1.5_f32,
                HostLayout::PercentageRowWithFixedSibling {
                    parent_width: 353.,
                    row_fraction: 0.5,
                    fixed_sibling: 41.,
                },
                "m".repeat(14),
            ),
        ];

        for (label, scale, layout, boundary_line) in cases {
            let mut f = WidthFixture::open(cx, scale, layout, 1, Some(6));
            f.clear_frames();
            f.set_text(&boundary_line);
            f.assert_every_frame_matches_visual_rows(label);
            f.assert_unchanged_redraws_skip_layout(&trace, label);

            // Crossing the wrap boundary by typing and deleting stays consistent on every frame.
            f.clear_frames();
            f.cx.simulate_input("m");
            f.draw();
            f.assert_every_frame_matches_visual_rows(&format!("{label} (+1 char)"));
            f.assert_unchanged_redraws_skip_layout(&trace, &format!("{label} (+1 char)"));

            f.clear_frames();
            f.cx.simulate_keystrokes("backspace backspace");
            f.draw();
            f.assert_every_frame_matches_visual_rows(&format!("{label} (-2 chars)"));
            f.assert_unchanged_redraws_skip_layout(&trace, &format!("{label} (-2 chars)"));
        }
    });
}

#[gpui::test]
fn trailing_flex_column_with_fractional_origin_matches_snapped_height_and_skips_redraw_layout(
    cx: &mut TestAppContext,
) {
    let _lock = lock_trace();
    let trace = LayoutTrace::default();

    tracing::subscriber::with_default(trace.clone(), || {
        // At 1.5x: 360px row = 540 dp, 22px fixed sibling = 33 dp, remaining 507 dp split
        // equally gives 253.5 dp per flex_1 column. The second flex_1 column starts at
        // x = 286.5 dp and ends at 540 dp, so GPUI snaps its bounds to [286, 540] = 254 dp
        // (169.33 px), whereas raw 253.5 dp is 169.0 px and pixel_snap(253.5 dp) is 253 dp
        // (168.67 px). 18 "m"s wrap at 169.2 px, sitting strictly between 169.0 and 169.33.
        let mut f = WidthFixture::open(
            cx,
            1.5,
            HostLayout::TrailingFlexColumnAfterFixedSibling {
                row_width: 360.,
                fixed_sibling: 22.,
            },
            1,
            Some(6),
        );
        f.clear_frames();
        f.set_text(&"m".repeat(18));
        f.assert_every_frame_matches_visual_rows("1.5x trailing flex column (fractional origin)");
        f.assert_unchanged_redraws_skip_layout(
            &trace,
            "1.5x trailing flex column (fractional origin)",
        );
    });
}

#[gpui::test]
fn unchanged_redraws_on_fractional_widths_build_no_layout(cx: &mut TestAppContext) {
    let _lock = lock_trace();
    let trace = LayoutTrace::default();

    tracing::subscriber::with_default(trace.clone(), || {
        // Control: integer-dp hosts (both percentage and flex-with-fixed-sibling) build
        // zero TextArea layouts on unchanged redraws, verifying the trace observer itself
        // has no false positives from Taffy probes or GPUI redraws.
        let controls = [
            (
                "control 2x exact percentage (50% of 400px = 200px)",
                2.0_f32,
                HostLayout::PercentageOfOddParent {
                    parent_width: 400.,
                    fraction: 0.5,
                },
            ),
            (
                "control 2x exact flex row (300px row, 60px fixed + 2 flex_1 = 120px)",
                2.0_f32,
                HostLayout::FlexRowWithFixedSibling {
                    row_width: 300.,
                    fixed_sibling: 60.,
                    trailing_flex_siblings: 1,
                },
            ),
            (
                "control 1.5x exact-dp flex row (300px row, 29px fixed + 1 flex_1 = 407dp)",
                1.5_f32,
                HostLayout::FlexRowWithFixedSibling {
                    row_width: 300.,
                    fixed_sibling: 29.,
                    trailing_flex_siblings: 0,
                },
            ),
        ];
        for (label, scale, layout) in controls {
            let mut f = WidthFixture::open(cx, scale, layout, 1, Some(6));
            f.set_text("short control line");
            f.assert_unchanged_redraws_skip_layout(&trace, label);
        }

        // Fractional widths away from a wrap boundary still ping-pong between Taffy's
        // unsnapped measure width and GPUI's snapped prepaint bounds unless both wrap
        // at the same snapped width. GPUI's LineLayoutCache hides this from the platform
        // shaping log, so the `"text area layout"` trace event catches the rebuilds.
        let fractional_cases = [
            (
                "2x percentage of odd parent (1/3 of 407px)",
                2.0_f32,
                HostLayout::PercentageOfOddParent {
                    parent_width: 407.,
                    fraction: 1. / 3.,
                },
            ),
            (
                "1.5x percentage of odd parent (25% of 543px)",
                1.5_f32,
                HostLayout::PercentageOfOddParent {
                    parent_width: 543.,
                    fraction: 0.25,
                },
            ),
            (
                "1.5x flex child with fixed sibling (300px row, 29px fixed + 2 flex_1)",
                1.5_f32,
                HostLayout::FlexRowWithFixedSibling {
                    row_width: 300.,
                    fixed_sibling: 29.,
                    trailing_flex_siblings: 1,
                },
            ),
            (
                "2x flex child with fixed sibling (457px row, 50px fixed + 3 flex_1)",
                2.0_f32,
                HostLayout::FlexRowWithFixedSibling {
                    row_width: 457.,
                    fixed_sibling: 50.,
                    trailing_flex_siblings: 2,
                },
            ),
            (
                "1.5x trailing flex column (360px row, 22px fixed + 2 flex_1)",
                1.5_f32,
                HostLayout::TrailingFlexColumnAfterFixedSibling {
                    row_width: 360.,
                    fixed_sibling: 22.,
                },
            ),
        ];
        for (label, scale, layout) in fractional_cases {
            let mut f = WidthFixture::open(cx, scale, layout, 1, Some(6));
            f.set_text("short");
            f.assert_unchanged_redraws_skip_layout(&trace, label);
        }
    });
}

#[gpui::test]
fn scale_1_25_fractional_origins_stay_within_one_device_pixel_and_skip_redraw_layout(
    cx: &mut TestAppContext,
) {
    let _lock = lock_trace();
    let trace = LayoutTrace::default();

    tracing::subscriber::with_default(trace.clone(), || {
        // At 1.25x, parent_width = 800px equals an exact 1000 device pixels, so
        // `relative(dp / 1000.0)` gives Taffy exact unsnapped fractional device-pixel
        // origins and widths. With unframed padding (2 * 8px) + caret (2px) = 18px
        // (22.5 dp, a half device pixel at 1.25x), flooring `(width - 18) * 1.25`
        // shifts the wrap width by 0.5 dp compared to flooring `width * 1.25` first.
        let cases = [
            (
                "1.25x review case (origin 0.392px = 0.49dp, width 80.016px = 100.02dp -> 80.8px)",
                0.49 / 1000.,
                100.02 / 1000.,
                80.8_f32,
                "m".repeat(7),
            ),
            (
                "1.25x snap-down mirror (origin 0.408px = 0.51dp, width 79.984px = 99.98dp -> 79.2px)",
                0.51 / 1000.,
                99.98 / 1000.,
                79.2_f32,
                "m".repeat(7),
            ),
            (
                "1.25x exact 7-char threshold (origin 0.392px, width 76.816px -> painted content 59.6px vs 58.8px)",
                0.49 / 1000.,
                96.02 / 1000.,
                77.6_f32,
                "m".repeat(7),
            ),
            (
                "1.25x 8-char threshold between floor and painted (origin 0.392px, width 84.816px -> 85.6px)",
                0.49 / 1000.,
                106.02 / 1000.,
                85.6_f32,
                "m".repeat(8),
            ),
            (
                "1.25x snap-down 7-char threshold mirror (origin 0.408px, width 76.784px -> 76.0px)",
                0.51 / 1000.,
                95.98 / 1000.,
                76.0_f32,
                "m".repeat(7),
            ),
        ];

        for (label, origin_fraction, width_fraction, expected_painted_width, threshold_text) in
            cases
        {
            let mut f = WidthFixture::open(
                cx,
                1.25,
                HostLayout::FractionalOriginAndWidth {
                    parent_width: 800.,
                    origin_fraction,
                    width_fraction,
                },
                1,
                Some(6),
            );
            let painted_width = f32::from(f.viewport().size.width);
            assert!(
                (painted_width - expected_painted_width).abs() < 1e-3,
                "{label}: expected GPUI-snapped viewport width {expected_painted_width}px, got {painted_width}px"
            );
            f.assert_snapping_checks_at_threshold(&trace, &threshold_text, label);
        }
    });
}

fn threshold_line_for(f: &mut WidthFixture) -> String {
    // NoopTextSystem advances each ASCII character by 0.6 * 14px = 8.4px.
    let chars = ((f.painted_content_width() / 8.4).floor() as usize).max(1);
    "m".repeat(chars)
}

#[gpui::test]
fn h_flex_content_sized_row_with_max_w_keeps_wrap_height_and_redraw_aligned(
    cx: &mut TestAppContext,
) {
    let _lock = lock_trace();
    let trace = LayoutTrace::default();

    tracing::subscriber::with_default(trace.clone(), || {
        let cases = [
            (
                "1.25x h_flex content-sized column under max_w (no definite width)",
                1.25_f32,
                HostLayout::HFlexContentColumnWithMaxWidth {
                    row_width: 400.,
                    origin_fraction: Some(0.49 / 500.),
                    header_chars: 16,
                    max_width: WidthBound::Pixels(200.),
                },
            ),
            (
                "1.25x h_flex content-sized column clamped by fractional max_w",
                1.25_f32,
                HostLayout::HFlexContentColumnWithMaxWidth {
                    row_width: 407.,
                    origin_fraction: Some(0.49 / 509.),
                    header_chars: 28,
                    max_width: WidthBound::Relative(1. / 3.),
                },
            ),
            (
                "1.5x h_flex content-sized column clamped by fractional max_w",
                1.5_f32,
                HostLayout::HFlexContentColumnWithMaxWidth {
                    row_width: 407.,
                    origin_fraction: None,
                    header_chars: 28,
                    max_width: WidthBound::Relative(1. / 3.),
                },
            ),
            (
                "1.25x h_flex flex_auto item with fractional max_w and fractional origin",
                1.25_f32,
                HostLayout::HFlexAutoWithMaxWidth {
                    row_width: 800.,
                    origin_fraction: Some(0.49 / 1000.),
                    max_width: WidthBound::Relative(100.02 / 1000.),
                },
            ),
            (
                "1.5x h_flex flex_auto item with max_w",
                1.5_f32,
                HostLayout::HFlexAutoWithMaxWidth {
                    row_width: 407.,
                    origin_fraction: None,
                    max_width: WidthBound::Relative(1. / 3.),
                },
            ),
        ];

        for (label, scale, layout) in cases {
            let mut f = WidthFixture::open(cx, scale, layout, 1, Some(6));
            let threshold = threshold_line_for(&mut f);
            f.assert_snapping_checks_at_threshold(&trace, &threshold, label);
        }
    });
}

#[gpui::test]
fn min_w_max_w_bounded_parent_keeps_wrap_height_and_redraw_aligned(cx: &mut TestAppContext) {
    let _lock = lock_trace();
    let trace = LayoutTrace::default();

    tracing::subscriber::with_default(trace.clone(), || {
        let cases = [
            (
                "1.25x h_flex min_w/max_w bounded parent (px bounds)",
                1.25_f32,
                HostLayout::MinMaxBoundedParent {
                    parent_width: 400.,
                    in_h_flex: true,
                    origin_fraction: Some(0.49 / 500.),
                    min_width: WidthBound::Pixels(120.),
                    max_width: WidthBound::Pixels(200.),
                },
            ),
            (
                "1.25x h_flex min_w/max_w bounded parent (fractional relative bounds & origin)",
                1.25_f32,
                HostLayout::MinMaxBoundedParent {
                    parent_width: 800.,
                    in_h_flex: true,
                    origin_fraction: Some(0.49 / 1000.),
                    min_width: WidthBound::Relative(100.02 / 1000.),
                    max_width: WidthBound::Relative(0.4),
                },
            ),
            (
                "1.5x h_flex min_w/max_w bounded parent (fractional relative min_w)",
                1.5_f32,
                HostLayout::MinMaxBoundedParent {
                    parent_width: 407.,
                    in_h_flex: true,
                    origin_fraction: None,
                    min_width: WidthBound::Relative(1. / 3.),
                    max_width: WidthBound::Relative(0.5),
                },
            ),
            (
                "1.25x block min_w/max_w bounded parent (clamped by fractional max_w)",
                1.25_f32,
                HostLayout::MinMaxBoundedParent {
                    parent_width: 407.,
                    in_h_flex: false,
                    origin_fraction: None,
                    min_width: WidthBound::Pixels(80.),
                    max_width: WidthBound::Relative(1. / 3.),
                },
            ),
        ];

        for (label, scale, layout) in cases {
            let mut f = WidthFixture::open(cx, scale, layout, 1, Some(6));
            let threshold = threshold_line_for(&mut f);
            f.assert_snapping_checks_at_threshold(&trace, &threshold, label);
        }
    });
}

#[gpui::test]
fn grid_cell_keeps_wrap_height_and_redraw_aligned(cx: &mut TestAppContext) {
    let _lock = lock_trace();
    let trace = LayoutTrace::default();

    tracing::subscriber::with_default(trace.clone(), || {
        let cases = [
            (
                "1.25x grid 3x 1fr middle cell (fractional origin & width)",
                1.25_f32,
                HostLayout::GridCell {
                    parent_width: 407.,
                    sizing: GridSizing::Fractional(3),
                },
            ),
            (
                "1.5x grid 3x 1fr middle cell (fractional origin & width)",
                1.5_f32,
                HostLayout::GridCell {
                    parent_width: 407.,
                    sizing: GridSizing::Fractional(3),
                },
            ),
            (
                "1.25x grid 3x min-content..1fr middle cell (MinContent probe + fractional origin)",
                1.25_f32,
                HostLayout::GridCell {
                    parent_width: 407.,
                    sizing: GridSizing::MinContent(3),
                },
            ),
            (
                "1.5x grid 3x min-content..1fr middle cell (MinContent probe + fractional origin)",
                1.5_f32,
                HostLayout::GridCell {
                    parent_width: 407.,
                    sizing: GridSizing::MinContent(3),
                },
            ),
            (
                "1.25x grid max-content track cell (MaxContent probe)",
                1.25_f32,
                HostLayout::GridCell {
                    parent_width: 400.,
                    sizing: GridSizing::MaxContent {
                        cols: 2,
                        header_chars: 16,
                    },
                },
            ),
        ];

        for (label, scale, layout) in cases {
            let mut f = WidthFixture::open(cx, scale, layout, 1, Some(6));
            let threshold = threshold_line_for(&mut f);
            f.assert_snapping_checks_at_threshold(&trace, &threshold, label);
        }
    });
}

#[derive(Clone, Copy)]
enum AreaSizing {
    Fixed(usize),
    Auto {
        min_rows: usize,
        max_rows: Option<usize>,
    },
}

#[derive(Clone, Copy)]
enum DynamicLayout {
    Definite {
        width: f32,
    },
    HFlexMaxContent {
        row_width: f32,
        min_width: Option<f32>,
    },
    GridMaxContent {
        row_width: f32,
        min_width: Option<f32>,
    },
}

struct DynamicWidthHost {
    area: Entity<TextArea>,
    layout: DynamicLayout,
    frames: FrameLog,
}

impl Render for DynamicWidthHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let frames = self.frames.clone();
        let area_for_log = self.area.clone();
        let record_child = move |children: Vec<Bounds<Pixels>>, _: &mut Window, cx: &mut App| {
            if let Some(first) = children.first() {
                frames.borrow_mut().push(FrameSample {
                    width: first.size.width,
                    height: first.size.height,
                    visual_rows: area_for_log.read(cx).visual_rows().len(),
                });
            }
        };

        let container = match self.layout {
            DynamicLayout::Definite { width } => div()
                .debug_selector(|| "dynamic-width-parent".into())
                .w(px(width))
                .on_children_prepainted(record_child)
                .child(self.area.clone())
                .into_any_element(),
            DynamicLayout::HFlexMaxContent {
                row_width,
                min_width,
            } => h_flex()
                .items_start()
                .w(px(row_width))
                .child(
                    div()
                        .debug_selector(|| "dynamic-width-parent".into())
                        .when_some(min_width, |el, min_w| el.min_w(px(min_w)))
                        .on_children_prepainted(record_child)
                        .child(self.area.clone()),
                )
                .into_any_element(),
            DynamicLayout::GridMaxContent {
                row_width,
                min_width,
            } => div()
                .w(px(row_width))
                .grid()
                .grid_cols_max_content(2)
                .child(div().w(px(20.)).h(px(16.)))
                .child(
                    div()
                        .debug_selector(|| "dynamic-width-parent".into())
                        .when_some(min_width, |el, min_w| el.min_w(px(min_w)))
                        .on_children_prepainted(record_child)
                        .child(self.area.clone()),
                )
                .into_any_element(),
        };

        div().size_full().child(container)
    }
}

struct DynamicWidthFixture {
    host: Entity<DynamicWidthHost>,
    area: Entity<TextArea>,
    cx: VisualTestContext,
    frames: FrameLog,
    shaped: ShapedLog,
    sizing: AreaSizing,
    line_height: Pixels,
    padding_y: Pixels,
}

impl DynamicWidthFixture {
    fn open(
        cx: &TestAppContext,
        scale_factor: f32,
        layout: DynamicLayout,
        sizing: AreaSizing,
    ) -> Self {
        let shaped: ShapedLog = Arc::new(Mutex::new(Vec::new()));
        let backend = Arc::new(text_system::TestTextSystem::RecordShaping(shaped.clone()));
        let mut app = TestAppContext::build_with_text_system(cx.dispatcher.clone(), None, backend);
        app.update(|cx| {
            yard_ui::init(cx);
            bind_text_area_keys(cx);
        });
        let frames: FrameLog = Rc::default();
        let frames_for_host = frames.clone();
        let window = app.open_window(size(px(800.), px(600.)), move |window, cx| {
            let area = cx.new(|cx| {
                let area = TextArea::new(window, cx).label("Message");
                match sizing {
                    AreaSizing::Fixed(rows) => area.rows(rows),
                    AreaSizing::Auto { min_rows, max_rows } => area.auto_height(min_rows, max_rows),
                }
            });
            DynamicWidthHost {
                area,
                layout,
                frames: frames_for_host,
            }
        });
        let host = window
            .root(&mut app)
            .expect("dynamic width fixture window has a root");
        let area = host.read_with(&app, |host, _| host.area.clone());
        let mut visual = VisualTestContext::from_window(window.into(), &app);
        visual.simulate_scale_factor_change(scale_factor);
        visual.update(|window, cx| {
            window.activate_window();
            area.focus_handle(cx).focus(window, cx);
        });
        let mut fixture = Self {
            host,
            area,
            cx: visual,
            frames,
            shaped,
            sizing,
            line_height: Pixels::ZERO,
            padding_y: Pixels::ZERO,
        };
        fixture.draw();
        let (line_height, padding_y) = fixture.measure_line_height_and_padding();
        fixture.line_height = line_height;
        fixture.padding_y = padding_y;
        fixture
    }

    fn scale_factor(&mut self) -> f32 {
        self.cx.update(|window, _| window.scale_factor())
    }

    fn draw_once(&mut self) {
        self.cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }

    fn draw(&mut self) {
        self.draw_once();
        self.cx.run_until_parked();
    }

    fn set_layout(&mut self, layout: DynamicLayout) {
        self.host.update(&mut self.cx, |host, cx| {
            host.layout = layout;
            cx.notify();
        });
        self.draw();
    }

    fn set_text(&mut self, text: &str) {
        self.cx
            .update(|_, cx| self.area.update(cx, |area, cx| area.set_text(text, cx)));
        self.draw();
    }

    fn clear_frames(&self) {
        self.frames.borrow_mut().clear();
    }

    fn recorded_frames(&self) -> Vec<FrameSample> {
        self.frames.borrow().clone()
    }

    fn clear_shaped(&self) {
        self.shaped.lock().unwrap().clear();
    }

    fn shaped_lines(&self) -> Vec<String> {
        self.shaped.lock().unwrap().clone()
    }

    fn parent_bounds(&mut self) -> Bounds<Pixels> {
        self.cx
            .debug_bounds("dynamic-width-parent")
            .expect("dynamic width parent drawn")
    }

    fn viewport(&mut self) -> Bounds<Pixels> {
        self.cx
            .debug_bounds("yard-text-area-viewport")
            .expect("TextArea viewport drawn")
    }

    fn root_bounds(&mut self) -> Bounds<Pixels> {
        self.cx
            .debug_bounds("yard-text-area")
            .expect("TextArea root drawn")
    }

    fn bounds_for_range(&mut self, range: Range<usize>) -> Bounds<Pixels> {
        use gpui::EntityInputHandler;
        let viewport = self.viewport();
        self.cx
            .update(|window, cx| {
                self.area.update(cx, |area, cx| {
                    area.bounds_for_range(range, viewport, window, cx)
                })
            })
            .expect("TextArea reports bounds for UTF-16 range")
    }

    fn measure_line_height_and_padding(&mut self) -> (Pixels, Pixels) {
        let viewport = self.viewport();
        let caret = self.bounds_for_range(0..0);
        let scroll_y = self.area.read_with(&self.cx, |area, _| area.scroll_y());
        let padding_y = caret.top() - viewport.top() + scroll_y;
        (caret.size.height, padding_y)
    }

    fn padding_x_and_caret_width(&mut self) -> (Pixels, Pixels) {
        let viewport = self.viewport();
        let caret = self.bounds_for_range(0..0);
        (caret.left() - viewport.left(), caret.size.width)
    }

    fn visual_rows(&mut self) -> Vec<Range<usize>> {
        self.area.read_with(&self.cx, |area, _| area.visual_rows())
    }

    fn visual_row_count(&mut self) -> usize {
        self.area
            .read_with(&self.cx, |area, _| area.visual_row_count())
    }

    fn clamped_rows(&self, visual_rows: usize) -> usize {
        match self.sizing {
            AreaSizing::Fixed(rows) => rows.max(1),
            AreaSizing::Auto { min_rows, max_rows } => {
                let min = min_rows.max(1);
                visual_rows
                    .max(min)
                    .min(max_rows.map_or(usize::MAX, |max| max.max(min)))
            }
        }
    }

    fn assert_every_frame_matches_visual_rows(&mut self, context: &str) {
        let frames = self.recorded_frames();
        assert!(
            !frames.is_empty(),
            "{context}: expected at least one painted frame"
        );
        let scale = self.scale_factor();
        let height_tol = 1.0 / scale + 0.02;
        for (index, sample) in frames.iter().enumerate() {
            let clamped = self.clamped_rows(sample.visual_rows);
            let expected_height = self.line_height * clamped as f32 + self.padding_y * 2.;
            let implied_rows = ((f32::from(sample.height) - f32::from(self.padding_y) * 2.)
                / f32::from(self.line_height))
            .round() as usize;
            assert_eq!(
                implied_rows, clamped,
                "{context}: frame {index} height {:?} implies {implied_rows} rows, \
                 but visual_rows().len()={} (clamped={clamped}, expected height={expected_height:?}, \
                 snapped width={:?}, scale={scale})",
                sample.height, sample.visual_rows, sample.width,
            );
            assert!(
                (f32::from(sample.height) - f32::from(expected_height)).abs() <= height_tol,
                "{context}: frame {index} height {:?} does not match expected {expected_height:?} \
                 within {height_tol:.3} px (visual_rows={}, clamped={clamped}, scale={scale})",
                sample.height,
                sample.visual_rows,
            );
        }

        let latest = frames.last().copied().unwrap();
        let viewport = self.viewport();
        let root = self.root_bounds();
        assert!(
            (f32::from(viewport.size.height) - f32::from(latest.height)).abs() <= 0.5,
            "{context}: painted viewport height {:?} does not match frame height {:?}",
            viewport.size.height,
            latest.height,
        );
        assert!(
            (f32::from(root.size.height) - f32::from(viewport.size.height)).abs() <= 0.5,
            "{context}: TextArea root height {:?} does not match viewport height {:?}",
            root.size.height,
            viewport.size.height,
        );
        assert_eq!(
            self.visual_rows().len(),
            latest.visual_rows,
            "{context}: current visual_rows().len() disagrees with last painted frame"
        );
    }

    fn assert_unchanged_redraws_skip_layout(&mut self, trace: &LayoutTrace, context: &str) {
        self.clear_frames();
        self.clear_shaped();
        trace.clear();

        for _ in 0..4 {
            self.draw_once();
        }
        self.cx.run_until_parked();

        assert!(
            self.shaped_lines().is_empty(),
            "{context}: unchanged redraws unexpectedly reshaped lines: {:?}",
            self.shaped_lines()
        );
        let builds = trace.layout_builds();
        assert!(
            builds.is_empty(),
            "{context}: unchanged redraws rebuilt TextArea layout {} time(s): {builds:?}",
            builds.len()
        );
    }
}

#[gpui::test]
fn narrow_definite_width_wraps_at_smallest_width_and_recovers_when_widened(
    cx: &mut TestAppContext,
) {
    let _lock = lock_trace();
    let trace = LayoutTrace::default();

    tracing::subscriber::with_default(trace.clone(), || {
        let text = "alpha beta\ngamma delta\nepsilon";
        let modes = [
            (
                "unlimited auto_height(1, None)",
                AreaSizing::Auto {
                    min_rows: 1,
                    max_rows: None,
                },
            ),
            (
                "bounded auto_height(1, Some(6))",
                AreaSizing::Auto {
                    min_rows: 1,
                    max_rows: Some(6),
                },
            ),
        ];

        for (mode_label, sizing) in modes {
            let mut auto =
                DynamicWidthFixture::open(cx, 1.0, DynamicLayout::Definite { width: 300. }, sizing);
            let mut fixed = DynamicWidthFixture::open(
                cx,
                1.0,
                DynamicLayout::Definite { width: 300. },
                AreaSizing::Fixed(3),
            );
            let (padding_x, caret_width) = auto.padding_x_and_caret_width();
            let threshold = f32::from(padding_x * 2. + caret_width);
            assert!(
                threshold >= 4.,
                "{mode_label}: expected positive padding*2 + caret_width threshold, got {threshold}"
            );

            auto.clear_frames();
            auto.set_text(text);
            fixed.set_text(text);
            let wide_rows = fixed.visual_rows();
            assert_eq!(
                wide_rows.len(),
                3,
                "{mode_label}: wide text must start as 3 rows"
            );
            assert_eq!(auto.visual_rows(), wide_rows);
            assert_eq!(auto.visual_row_count(), wide_rows.len());
            auto.assert_every_frame_matches_visual_rows(&format!("{mode_label} wide 300px"));
            auto.assert_unchanged_redraws_skip_layout(&trace, &format!("{mode_label} wide 300px"));

            let narrow_widths = [
                ("at padding + caret", threshold),
                ("below padding + caret", (threshold - 8.).max(2.)),
                ("zero width", 0.),
            ];

            for (width_label, narrow_width) in narrow_widths {
                let ctx = format!("{mode_label} narrowed {width_label} ({narrow_width}px)");
                fixed.set_layout(DynamicLayout::Definite {
                    width: narrow_width,
                });
                let expected_narrow_rows = fixed.visual_rows();
                assert!(
                    expected_narrow_rows.len() > wide_rows.len() * 3,
                    "{ctx}: fixed reference at smallest wrap width must wrap into many rows, \
                     wide={}, narrow={}",
                    wide_rows.len(),
                    expected_narrow_rows.len(),
                );

                auto.clear_frames();
                trace.clear();
                auto.set_layout(DynamicLayout::Definite {
                    width: narrow_width,
                });

                assert_eq!(
                    auto.visual_rows(),
                    expected_narrow_rows,
                    "{ctx}: auto area must wrap at the smallest wrap width like a fixed area, \
                     with no stale wide wrap remaining"
                );
                assert_eq!(auto.visual_row_count(), expected_narrow_rows.len());
                auto.assert_every_frame_matches_visual_rows(&ctx);
                auto.assert_unchanged_redraws_skip_layout(&trace, &ctx);

                // Widening back must follow with wide rows and wide height in the same draw.
                let widen_ctx = format!("{mode_label} widened back from {width_label}");
                fixed.set_layout(DynamicLayout::Definite { width: 300. });
                auto.clear_frames();
                trace.clear();
                auto.set_layout(DynamicLayout::Definite { width: 300. });

                assert_eq!(
                    auto.visual_rows(),
                    wide_rows,
                    "{widen_ctx}: widening back must restore wide wrapped rows"
                );
                assert_eq!(auto.visual_row_count(), wide_rows.len());
                auto.assert_every_frame_matches_visual_rows(&widen_ctx);
                auto.assert_unchanged_redraws_skip_layout(&trace, &widen_ctx);
            }
        }
    });
}

#[gpui::test]
fn max_content_parent_without_width_sibling_matches_fixed_and_uses_min_w(cx: &mut TestAppContext) {
    let _lock = lock_trace();
    let trace = LayoutTrace::default();

    tracing::subscriber::with_default(trace.clone(), || {
        let long_text = "word ".repeat(20);
        let parents: [(&str, LayoutFactory); 2] = [
            ("h_flex item with no width", |min_width| {
                DynamicLayout::HFlexMaxContent {
                    row_width: 400.,
                    min_width,
                }
            }),
            ("grid max-content track", |min_width| {
                DynamicLayout::GridMaxContent {
                    row_width: 400.,
                    min_width,
                }
            }),
        ];
        let modes = [
            (
                "bounded auto_height(1, Some(6))",
                AreaSizing::Auto {
                    min_rows: 1,
                    max_rows: Some(6),
                },
            ),
            (
                "unlimited auto_height(1, None)",
                AreaSizing::Auto {
                    min_rows: 1,
                    max_rows: None,
                },
            ),
        ];

        for (parent_label, make_layout) in parents {
            for (mode_label, sizing) in modes {
                let ctx = format!("{parent_label} / {mode_label}");
                let mut auto = DynamicWidthFixture::open(cx, 1.0, make_layout(None), sizing);
                let mut fixed =
                    DynamicWidthFixture::open(cx, 1.0, make_layout(None), AreaSizing::Fixed(3));

                auto.set_text(&long_text);
                fixed.set_text(&long_text);

                // Alone in a max-content parent: adds no width of its own, matching a fixed TextArea.
                assert_eq!(
                    auto.parent_bounds().size.width,
                    fixed.parent_bounds().size.width,
                    "{ctx}: auto area parent width must match fixed TextArea in max-content parent"
                );
                assert_eq!(
                    auto.viewport().size.width,
                    fixed.viewport().size.width,
                    "{ctx}: auto area viewport width must match fixed TextArea in max-content parent"
                );
                assert_eq!(
                    auto.viewport().size.width,
                    Pixels::ZERO,
                    "{ctx}: auto area must add no width of its own in a max-content parent"
                );

                // Typing must not widen the content-sized parent or loop.
                auto.cx.simulate_input("more words");
                auto.draw();
                fixed.cx.simulate_input("more words");
                fixed.draw();
                assert_eq!(
                    auto.viewport().size.width,
                    fixed.viewport().size.width,
                    "{ctx}: typing in max-content parent must keep width equal to fixed TextArea"
                );
                assert_eq!(auto.viewport().size.width, Pixels::ZERO);
                auto.assert_unchanged_redraws_skip_layout(
                    &trace,
                    &format!("{ctx} (no min_w unchanged redraws)"),
                );

                // Adding min_w on the parent lets both lay out and wrap at that width.
                let min_ctx = format!("{ctx} (with min_w=140px)");
                auto.set_text(&long_text);
                fixed.set_text(&long_text);
                fixed.set_layout(make_layout(Some(140.)));
                auto.clear_frames();
                trace.clear();
                auto.set_layout(make_layout(Some(140.)));

                assert_eq!(
                    auto.parent_bounds().size.width,
                    fixed.parent_bounds().size.width,
                    "{min_ctx}: parent width must match fixed TextArea"
                );
                assert_eq!(
                    auto.viewport().size.width,
                    fixed.viewport().size.width,
                    "{min_ctx}: viewport width must match fixed TextArea"
                );
                assert!(
                    (f32::from(auto.viewport().size.width) - 140.).abs() <= 0.5,
                    "{min_ctx}: expected viewport width 140px, got {:?}",
                    auto.viewport().size.width,
                );
                let expected_rows = fixed.visual_rows();
                assert!(
                    expected_rows.len() >= 5,
                    "{min_ctx}: long text must wrap into >= 5 rows at 140px, got {}",
                    expected_rows.len()
                );
                assert_eq!(
                    auto.visual_rows(),
                    expected_rows,
                    "{min_ctx}: auto area must wrap at min_w=140px like a fixed TextArea"
                );
                assert_eq!(auto.visual_row_count(), expected_rows.len());
                auto.assert_every_frame_matches_visual_rows(&min_ctx);
                auto.assert_unchanged_redraws_skip_layout(&trace, &min_ctx);

                // Fresh open directly with min_w=140px must also match fixed width, rows, and height.
                let fresh_ctx = format!("{ctx} (fresh open with min_w=140px)");
                let mut fresh_auto =
                    DynamicWidthFixture::open(cx, 1.0, make_layout(Some(140.)), sizing);
                let mut fresh_fixed = DynamicWidthFixture::open(
                    cx,
                    1.0,
                    make_layout(Some(140.)),
                    AreaSizing::Fixed(3),
                );
                fresh_fixed.set_text(&long_text);
                fresh_auto.clear_frames();
                trace.clear();
                fresh_auto.set_text(&long_text);

                assert_eq!(
                    fresh_auto.viewport().size.width,
                    fresh_fixed.viewport().size.width,
                    "{fresh_ctx}: viewport width must match fixed TextArea"
                );
                assert!(
                    (f32::from(fresh_auto.viewport().size.width) - 140.).abs() <= 0.5,
                    "{fresh_ctx}: expected viewport width 140px, got {:?}",
                    fresh_auto.viewport().size.width,
                );
                assert_eq!(
                    fresh_auto.visual_rows(),
                    fresh_fixed.visual_rows(),
                    "{fresh_ctx}: wrapped rows must match fixed TextArea at min_w=140px"
                );
                fresh_auto.assert_every_frame_matches_visual_rows(&fresh_ctx);
                fresh_auto.assert_unchanged_redraws_skip_layout(&trace, &fresh_ctx);
            }
        }
    });
}
