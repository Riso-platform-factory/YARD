// Alone in this binary: captures tracing output and installs a diagnostic
// logger, which would race with any other test reaching the same log lines.
use gpui::{
    InteractiveElement, ParentElement, ScrollDelta, ScrollEvent, ScrollHandle, Styled,
    TestAppContext, TouchPhase, VisualTestContext, div, point, px, size,
};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use tracing::{
    Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
    subscriber::Interest,
};
use yard_ui::{ScrollArea, ScrollAxes, v_flex};

#[derive(Debug, Default)]
struct Fields(BTreeMap<String, String>);

impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.record_str(field, &format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }
}

#[allow(dead_code)]
#[derive(Debug)]
struct Group {
    name: &'static str,
    target: &'static str,
    level: Level,
    fields: Fields,
}

#[allow(dead_code)]
#[derive(Debug)]
struct Line {
    group: Option<u64>,
    level: Level,
    target: &'static str,
    fields: Fields,
}

#[derive(Default, Debug)]
struct Capture {
    groups: Vec<Group>,
    entered: Vec<u64>,
    lines: Vec<Line>,
}

#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Capture>>);

impl Subscriber for Trace {
    fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
        Interest::sometimes()
    }

    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &Attributes<'_>) -> Id {
        let mut capture = self.0.lock().unwrap();
        let mut fields = Fields::default();
        attributes.record(&mut fields);
        capture.groups.push(Group {
            name: attributes.metadata().name(),
            target: attributes.metadata().target(),
            level: *attributes.metadata().level(),
            fields,
        });
        Id::from_u64(capture.groups.len() as u64)
    }

    fn record(&self, span: &Id, values: &Record<'_>) {
        values.record(&mut self.0.lock().unwrap().groups[span.into_u64() as usize - 1].fields);
    }

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut capture = self.0.lock().unwrap();
        let mut fields = Fields::default();
        event.record(&mut fields);
        let group = event
            .parent()
            .map(Id::into_u64)
            .or_else(|| capture.entered.last().copied());
        capture.lines.push(Line {
            group,
            level: *event.metadata().level(),
            target: event.metadata().target(),
            fields,
        });
    }

    fn enter(&self, span: &Id) {
        self.0.lock().unwrap().entered.push(span.into_u64());
    }

    fn exit(&self, span: &Id) {
        assert_eq!(self.0.lock().unwrap().entered.pop(), Some(span.into_u64()));
    }
}

static DIAGNOSTICS: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[ctor::ctor(unsafe)]
fn install_logger() {
    if log::set_logger(&DiagnosticLogger).is_ok() {
        log::set_max_level(log::LevelFilter::Trace);
    }
}

struct DiagnosticLogger;

impl log::Log for DiagnosticLogger {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        DIAGNOSTICS.lock().unwrap().push(format!(
            "{} {} {}",
            record.level(),
            record.target(),
            record.args()
        ));
    }

    fn flush(&self) {}
}

struct BothArea {
    id: &'static str,
    handle: ScrollHandle,
}

impl gpui::Render for BothArea {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        v_flex().size_full().items_start().child(
            div()
                .debug_selector(|| "AREA".into())
                .w(px(150.))
                .h(px(100.))
                .child(
                    ScrollArea::new(self.id, &self.handle)
                        .axes(ScrollAxes::Both)
                        .w(px(150.))
                        .h(px(100.))
                        .child(div().w(px(500.)).h(px(500.)).flex_none()),
                ),
        )
    }
}

fn draw_a_frame(cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

#[gpui::test]
fn scroll_area_wheel_steps_log_trace_only_without_opening_groups(cx: &mut TestAppContext) {
    const SECRET_AREA_ID: &str = "secret-scroll-area-id";

    let trace = Trace::default();

    cx.update(yard_ui::init);
    let handle = ScrollHandle::new();
    let window = cx.open_window(size(px(400.), px(400.)), |_, _| BothArea {
        id: SECRET_AREA_ID,
        handle: handle.clone(),
    });
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    draw_a_frame(&mut cx);
    let area = cx.debug_bounds("AREA").expect("area draws");

    // Clear anything logged during initial setup before exercising wheel steps.
    {
        let mut capture = trace.0.lock().unwrap();
        capture.groups.clear();
        capture.entered.clear();
        capture.lines.clear();
    }
    DIAGNOSTICS.lock().unwrap().clear();

    tracing::subscriber::with_default(trace.clone(), || {
        // Horizontal-dominant wheel step.
        cx.simulate_event(ScrollEvent {
            position: area.center(),
            delta: ScrollDelta::Pixels(point(px(-48.), px(-12.))),
            touch_phase: TouchPhase::Moved,
            ..Default::default()
        });
        draw_a_frame(&mut cx);
        assert_eq!(handle.offset(), point(px(-48.), px(0.)));

        // Vertical-dominant wheel step.
        cx.simulate_event(ScrollEvent {
            position: area.center(),
            delta: ScrollDelta::Pixels(point(px(-12.), px(-48.))),
            touch_phase: TouchPhase::Moved,
            ..Default::default()
        });
        draw_a_frame(&mut cx);
        assert_eq!(handle.offset(), point(px(-48.), px(-48.)));

        // Wheel step clamping back to the horizontal start edge.
        cx.simulate_event(ScrollEvent {
            position: area.center(),
            delta: ScrollDelta::Pixels(point(px(10_000.), px(0.))),
            touch_phase: TouchPhase::Moved,
            ..Default::default()
        });
        draw_a_frame(&mut cx);
        assert_eq!(handle.offset(), point(px(0.), px(-48.)));

        // Unconsumed wheel event at the horizontal start edge.
        cx.simulate_event(ScrollEvent {
            position: area.center(),
            delta: ScrollDelta::Pixels(point(px(40.), px(0.))),
            touch_phase: TouchPhase::Moved,
            ..Default::default()
        });
        draw_a_frame(&mut cx);
        assert_eq!(handle.offset(), point(px(0.), px(-48.)));
    });

    let capture = trace.0.lock().unwrap();
    let yard_groups: Vec<&Group> = capture
        .groups
        .iter()
        .filter(|group| group.target.starts_with("yard_ui"))
        .collect();
    assert!(
        yard_groups.is_empty(),
        "wheel events must not open any lifecycle group: {yard_groups:?}"
    );

    let scroll_lines: Vec<&Line> = capture
        .lines
        .iter()
        .filter(|line| line.target.starts_with("yard_ui::scroll"))
        .collect();
    assert!(
        scroll_lines.len() >= 3,
        "each moving wheel step must log at trace (expected >= 3 lines): {scroll_lines:?}"
    );
    assert!(
        scroll_lines
            .iter()
            .all(|line| line.level == Level::TRACE && line.group.is_none()),
        "scroll area wheel lines must be TRACE with no active group: {scroll_lines:?}"
    );

    let non_trace_yard: Vec<&Line> = capture
        .lines
        .iter()
        .filter(|line| line.target.starts_with("yard_ui") && line.level != Level::TRACE)
        .collect();
    assert!(
        non_trace_yard.is_empty(),
        "wheel events must not log debug, info, warn, or error from yard_ui: {non_trace_yard:?}"
    );

    let diagnostics = DIAGNOSTICS.lock().unwrap();
    let yard_diagnostics: Vec<&String> = diagnostics
        .iter()
        .filter(|record| record.contains("yard_ui"))
        .collect();
    assert!(
        yard_diagnostics.is_empty(),
        "wheel events must not write diagnostic log records: {yard_diagnostics:?}"
    );

    let serialized = format!("{scroll_lines:?}\n{yard_groups:?}\n{yard_diagnostics:?}");
    assert!(
        !serialized.contains(SECRET_AREA_ID),
        "scroll area wheel logs must not leak the application's element id: {serialized}"
    );
}
