yard_log_capture::install_before_main!();

use gpui::{
    AppContext, ClipboardItem, Context, Entity, Focusable, IntoElement, ParentElement, Pixels,
    Render, ScrollDelta, ScrollEvent, Styled, TestAppContext, VisualTestContext, Window, div,
    point, px, size,
};
use tracing::Level;
use yard_log_capture::{DiagnosticRecord, Trace, TraceLine};
use yard_ui::{TextArea, bind_text_area_keys};

#[derive(Clone, Debug, PartialEq, Eq)]
struct HeightRecord {
    level: Level,
    rows: Option<usize>,
}

struct Cursor<'a> {
    trace: &'a Trace,
    groups: usize,
    lines: usize,
}

impl<'a> Cursor<'a> {
    fn new(trace: &'a Trace) -> Self {
        Self {
            trace,
            groups: trace.groups().len(),
            lines: trace.lines().len(),
        }
    }

    fn clear(&mut self) {
        self.groups = self.trace.groups().len();
        self.lines = self.trace.lines().len();
    }

    fn height_records(&self) -> Vec<HeightRecord> {
        let mut out = Vec::new();
        for group in self.trace.groups().into_iter().skip(self.groups) {
            if group.name == "text-area-height" {
                let rows = group
                    .fields
                    .get("rows")
                    .and_then(|value| value.trim_matches('"').parse::<usize>().ok());
                out.push(HeightRecord {
                    level: group.level,
                    rows,
                });
            }
        }
        for line in self.trace.lines().into_iter().skip(self.lines) {
            if line.message.trim_matches('"') == "text-area-height" {
                let rows = line
                    .fields
                    .get("rows")
                    .and_then(|value| value.trim_matches('"').parse::<usize>().ok());
                out.push(HeightRecord {
                    level: line.level,
                    rows,
                });
            }
        }
        out
    }
}

fn text_area_warns(trace: &Trace) -> Vec<TraceLine> {
    trace
        .lines()
        .into_iter()
        .filter(|entry| entry.level == Level::WARN && entry.target.contains("text_area"))
        .collect()
}

fn text_area_errors(trace: &Trace) -> Vec<TraceLine> {
    trace
        .lines()
        .into_iter()
        .filter(|entry| entry.level == Level::ERROR && entry.target.contains("text_area"))
        .collect()
}

fn text_area_diagnostic_warns(trace: &Trace) -> Vec<DiagnosticRecord> {
    trace
        .records()
        .into_iter()
        .filter(|entry| entry.level == log::Level::Warn && entry.target.contains("text_area"))
        .collect()
}

fn text_area_diagnostic_errors(trace: &Trace) -> Vec<DiagnosticRecord> {
    trace
        .records()
        .into_iter()
        .filter(|entry| entry.level == log::Level::Error && entry.target.contains("text_area"))
        .collect()
}

#[cfg(target_os = "macos")]
const PRIMARY: &str = "cmd";
#[cfg(not(target_os = "macos"))]
const PRIMARY: &str = "ctrl";

struct LogHost {
    area: Entity<TextArea>,
    width: Pixels,
}

impl Render for LogHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().w(self.width).child(self.area.clone())
    }
}

struct LogFixture {
    host: Entity<LogHost>,
    area: Entity<TextArea>,
    cx: VisualTestContext,
}

impl LogFixture {
    fn open(
        cx: &mut TestAppContext,
        width: f32,
        configure: impl FnOnce(TextArea) -> TextArea + 'static,
    ) -> Self {
        cx.update(|cx| {
            yard_ui::init(cx);
            bind_text_area_keys(cx);
        });
        let window = cx.open_window(size(px(640.), px(480.)), move |window, cx| {
            let area = cx.new(|cx| configure(TextArea::new(window, cx).label("Message")));
            LogHost {
                area,
                width: px(width),
            }
        });
        let host = window.root(cx).expect("log fixture root");
        let area = host.read_with(cx, |host, _| host.area.clone());
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        visual.update(|window, cx| {
            window.activate_window();
            area.focus_handle(cx).focus(window, cx);
        });
        let mut fixture = Self {
            host,
            area,
            cx: visual,
        };
        fixture.draw();
        fixture
    }

    fn draw(&mut self) {
        self.cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        self.cx.run_until_parked();
    }

    fn set_width(&mut self, width: f32) {
        self.host.update(&mut self.cx, |host, cx| {
            host.width = px(width);
            cx.notify();
        });
        self.draw();
    }

    fn set_text(&mut self, text: &str) {
        self.cx
            .update(|_, cx| self.area.update(cx, |area, cx| area.set_text(text, cx)));
        self.draw();
    }

    fn paste(&mut self, text: &str) {
        self.cx
            .write_to_clipboard(ClipboardItem::new_string(text.into()));
        self.cx.simulate_keystrokes(&format!("{PRIMARY}-v"));
        self.draw();
    }

    fn wheel(&mut self, delta_y: f32) {
        let pos = self
            .cx
            .debug_bounds("yard-text-area-viewport")
            .expect("viewport bounds")
            .center();
        self.cx.simulate_event(ScrollEvent {
            position: pos,
            delta: ScrollDelta::Pixels(point(px(0.), px(delta_y))),
            ..ScrollEvent::default()
        });
        self.draw();
    }
}

#[gpui::test]
fn text_area_height_traces_only_on_shown_row_changes_and_never_leaks_text(cx: &mut TestAppContext) {
    const SECRET_ONE: &str = "secretGrowOne7q";
    const SECRET_TWO: &str = "secretGrowTwo4m";
    const SECRET_PASTE: &str = "secretGrowPaste9v";
    const SECRET_OVER: &str = "secretGrowOver2k";
    const SECRET_WRAP: &str = "secretGrowWrap6x";

    yard_log_capture::capture_logs(|trace| {
        let mut cursor = Cursor::new(trace);
        let mut f = LogFixture::open(cx, 480., |area| area.auto_height(1, Some(4)));
        cursor.clear();

        // 1. Typing on row 1 without changing shown rows (still 1): no height trace.
        f.cx.simulate_input(SECRET_ONE);
        f.draw();
        assert!(
            cursor.height_records().is_empty(),
            "typing that keeps shown rows at 1 must not emit text-area-height: {:?}",
            cursor.height_records()
        );
        cursor.clear();

        // 2. Enter grows shown rows 1 -> 2: trace text-area-height{rows=2}.
        f.cx.simulate_keystrokes("enter");
        f.draw();
        let records = cursor.height_records();
        assert_eq!(
            records.len(),
            1,
            "growing from 1 to 2 rows must emit one text-area-height record: {records:?}"
        );
        assert_eq!(records[0].level, Level::TRACE);
        assert_eq!(records[0].rows, Some(2));
        cursor.clear();

        // 3. Typing on row 2 without changing shown rows: no height trace.
        f.cx.simulate_input(SECRET_TWO);
        f.draw();
        assert!(
            cursor.height_records().is_empty(),
            "typing on row 2 must not emit text-area-height: {:?}",
            cursor.height_records()
        );
        cursor.clear();

        // 4. Pasting two more lines grows shown rows 2 -> 4: trace text-area-height{rows=4}.
        f.paste(&format!("\n{SECRET_PASTE}\nline4"));
        let records = cursor.height_records();
        assert!(
            !records.is_empty(),
            "pasting from 2 to 4 rows must emit text-area-height"
        );
        assert!(
            records.iter().all(|r| r.level == Level::TRACE),
            "every text-area-height record must be TRACE: {records:?}"
        );
        assert_eq!(records.last().unwrap().rows, Some(4));
        cursor.clear();

        // 5. Adding lines above max_rows=4 keeps shown rows at 4: no height trace.
        f.cx.simulate_keystrokes("enter");
        f.cx.simulate_input(SECRET_OVER);
        f.draw();
        assert!(
            cursor.height_records().is_empty(),
            "edits above max_rows that keep shown rows at 4 must not emit text-area-height: {:?}",
            cursor.height_records()
        );
        cursor.clear();

        // 6. Redrawing and scrolling without changing shown rows: no height trace.
        f.draw();
        f.wheel(40.);
        assert!(
            cursor.height_records().is_empty(),
            "redraw and wheel scroll must not emit text-area-height: {:?}",
            cursor.height_records()
        );
        cursor.clear();

        // 7. Clearing back to empty shrinks shown rows 4 -> 1: trace text-area-height{rows=1}.
        f.set_text("");
        let records = cursor.height_records();
        assert_eq!(
            records.len(),
            1,
            "clearing from 4 rows back to 1 must emit text-area-height: {records:?}"
        );
        assert_eq!(records[0].level, Level::TRACE);
        assert_eq!(records[0].rows, Some(1));
        cursor.clear();

        // 8. Width reflow that changes shown rows emits text-area-height; keeping rows does not.
        let wrapping = format!("{SECRET_WRAP} ").repeat(3);
        f.set_text(&wrapping);
        assert_eq!(
            f.area.read_with(&f.cx, |area, _| area.visual_rows().len()),
            1
        );
        cursor.clear();

        f.set_width(110.);
        let narrow_shown = f
            .area
            .read_with(&f.cx, |area, _| area.visual_rows().len())
            .clamp(1, 4);
        assert!(
            narrow_shown >= 2,
            "narrow width must increase shown rows, got {narrow_shown}"
        );
        let records = cursor.height_records();
        assert_eq!(
            records.len(),
            1,
            "narrowing reflow must emit one text-area-height: {records:?}"
        );
        assert_eq!(records[0].level, Level::TRACE);
        assert_eq!(records[0].rows, Some(narrow_shown));
        cursor.clear();

        f.set_width(480.);
        let records = cursor.height_records();
        assert_eq!(
            records.len(),
            1,
            "widening back to 1 row must emit one text-area-height: {records:?}"
        );
        assert_eq!(records[0].level, Level::TRACE);
        assert_eq!(records[0].rows, Some(1));
        cursor.clear();

        // Width change on an empty text area keeps shown rows at 1: no height trace.
        f.set_text("");
        cursor.clear();
        f.set_width(200.);
        assert!(
            cursor.height_records().is_empty(),
            "width change keeping shown rows at 1 must not emit text-area-height: {:?}",
            cursor.height_records()
        );
        cursor.clear();

        // 9. Fixed .rows(4) editing across lines does not change shown rows or emit height trace.
        let mut fixed_app = cx.new_app();
        let mut fixed = LogFixture::open(&mut fixed_app, 320., |area| area.rows(4));
        cursor.clear();
        fixed.set_text("a\nb\nc\nd\ne");
        assert!(
            cursor.height_records().is_empty(),
            "fixed .rows(4) text area must not emit text-area-height: {:?}",
            cursor.height_records()
        );

        assert!(
            text_area_warns(trace).is_empty(),
            "valid auto_height usage must not warn in trace: {:?}",
            text_area_warns(trace)
        );
        assert!(
            text_area_errors(trace).is_empty(),
            "valid auto_height usage must not error in trace: {:?}",
            text_area_errors(trace)
        );
        assert!(
            text_area_diagnostic_warns(trace).is_empty(),
            "valid auto_height usage must not emit diagnostic WARN: {:?}",
            text_area_diagnostic_warns(trace)
        );
        assert!(
            text_area_diagnostic_errors(trace).is_empty(),
            "valid auto_height usage must not emit diagnostic ERROR: {:?}",
            text_area_diagnostic_errors(trace)
        );

        trace.assert_absent(
            &[
                SECRET_ONE,
                SECRET_TWO,
                SECRET_PASTE,
                SECRET_OVER,
                SECRET_WRAP,
            ],
            "text area auto_height",
        );
    });
}

#[gpui::test]
fn max_rows_below_min_rows_warns_once_per_area_in_diagnostics_and_every_time_in_trace(
    cx: &mut TestAppContext,
) {
    yard_log_capture::capture_logs(|trace| {
        // 1. Valid limits never warn (including equal min == max and max == None).
        {
            let mut app = cx.new_app();
            let mut valid = LogFixture::open(&mut app, 240., |area| area.auto_height(3, Some(3)));
            valid.cx.update(|_, cx| {
                valid.area.update(cx, |area, cx| {
                    area.set_auto_height(2, None, cx);
                    area.set_auto_height(1, Some(6), cx);
                });
            });
            valid.draw();
            assert!(
                text_area_warns(trace).is_empty(),
                "valid limits must not emit trace WARN: {:?}",
                text_area_warns(trace)
            );
            assert!(
                text_area_diagnostic_warns(trace).is_empty(),
                "valid limits must not emit diagnostic WARN: {:?}",
                text_area_diagnostic_warns(trace)
            );
        }

        // 2. area_a: bad limit in builder emits 1 diagnostic WARN and 1 trace WARN.
        let mut app_a = cx.new_app();
        let mut area_a = LogFixture::open(&mut app_a, 240., |area| area.auto_height(4, Some(2)));
        assert_eq!(
            text_area_diagnostic_warns(trace).len(),
            1,
            "first bad limit on area_a must emit one diagnostic WARN: {:?}",
            text_area_diagnostic_warns(trace)
        );
        assert_eq!(
            text_area_warns(trace).len(),
            1,
            "first bad limit on area_a must emit one trace WARN: {:?}",
            text_area_warns(trace)
        );

        // Redrawing without changing limits must not emit extra WARNs.
        area_a.draw();
        area_a.draw();
        assert_eq!(text_area_diagnostic_warns(trace).len(), 1);
        assert_eq!(text_area_warns(trace).len(), 1);

        // Setting another bad limit on area_a: still 1 diagnostic WARN, trace WARN becomes 2.
        area_a.cx.update(|_, cx| {
            area_a
                .area
                .update(cx, |area, cx| area.set_auto_height(5, Some(1), cx));
        });
        area_a.draw();
        assert_eq!(
            text_area_diagnostic_warns(trace).len(),
            1,
            "repeated bad limits on the same TextArea must keep one diagnostic WARN"
        );
        assert_eq!(
            text_area_warns(trace).len(),
            2,
            "second bad limit on area_a must emit a second trace WARN"
        );

        // Third bad limit (max = Some(0) < min = 3): still 1 diagnostic WARN, trace WARN becomes 3.
        area_a.cx.update(|_, cx| {
            area_a
                .area
                .update(cx, |area, cx| area.set_auto_height(3, Some(0), cx));
        });
        area_a.draw();
        assert_eq!(text_area_diagnostic_warns(trace).len(), 1);
        assert_eq!(text_area_warns(trace).len(), 3);

        // Valid limit in between emits no new WARN.
        area_a.cx.update(|_, cx| {
            area_a
                .area
                .update(cx, |area, cx| area.set_auto_height(2, Some(6), cx));
        });
        area_a.draw();
        assert_eq!(text_area_diagnostic_warns(trace).len(), 1);
        assert_eq!(text_area_warns(trace).len(), 3);

        // Fourth bad limit on area_a after a valid one: still 1 diagnostic WARN per text area,
        // trace WARN becomes 4.
        area_a.cx.update(|_, cx| {
            area_a
                .area
                .update(cx, |area, cx| area.set_auto_height(6, Some(2), cx));
        });
        area_a.draw();
        assert_eq!(text_area_diagnostic_warns(trace).len(), 1);
        assert_eq!(text_area_warns(trace).len(), 4);

        // 3. Second independent TextArea (area_b) gets its own diagnostic WARN (2 total).
        let mut app_b = cx.new_app();
        let mut area_b = LogFixture::open(&mut app_b, 240., |area| area.auto_height(3, Some(1)));
        assert_eq!(
            text_area_diagnostic_warns(trace).len(),
            2,
            "a second TextArea with max_rows < min_rows must emit its own diagnostic WARN"
        );
        assert_eq!(text_area_warns(trace).len(), 5);

        area_b.cx.update(|_, cx| {
            area_b
                .area
                .update(cx, |area, cx| area.set_auto_height(4, Some(2), cx));
        });
        area_b.draw();
        assert_eq!(
            text_area_diagnostic_warns(trace).len(),
            2,
            "second bad limit on area_b must not add another diagnostic WARN"
        );
        assert_eq!(text_area_warns(trace).len(), 6);

        // 4. Third TextArea (area_c) starts valid and hits bad limit via set_auto_height.
        let mut app_c = cx.new_app();
        let mut area_c = LogFixture::open(&mut app_c, 240., |area| area.auto_height(1, Some(4)));
        assert_eq!(text_area_diagnostic_warns(trace).len(), 2);
        assert_eq!(text_area_warns(trace).len(), 6);

        area_c.cx.update(|_, cx| {
            area_c
                .area
                .update(cx, |area, cx| area.set_auto_height(4, Some(2), cx));
        });
        area_c.draw();
        assert_eq!(text_area_diagnostic_warns(trace).len(), 3);
        assert_eq!(text_area_warns(trace).len(), 7);

        area_c.cx.update(|_, cx| {
            area_c
                .area
                .update(cx, |area, cx| area.set_auto_height(5, Some(1), cx));
        });
        area_c.draw();
        assert_eq!(text_area_diagnostic_warns(trace).len(), 3);
        assert_eq!(text_area_warns(trace).len(), 8);

        assert!(
            text_area_errors(trace).is_empty(),
            "bad limits must WARN, never ERROR in trace: {:?}",
            text_area_errors(trace)
        );
        assert!(
            text_area_diagnostic_errors(trace).is_empty(),
            "bad limits must WARN, never ERROR in diagnostics: {:?}",
            text_area_diagnostic_errors(trace)
        );
    });
}
