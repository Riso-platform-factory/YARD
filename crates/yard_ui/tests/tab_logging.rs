// Alone in this binary: captures tracing output, which would race with any
// other test reaching the same log lines.
//! YARD#165 Item 4: a `tab-click` debug group wraps a tab's Click, like `button-click`.

use gpui::{IntoElement, ParentElement, Styled, TestAppContext, px, size};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use yard_ui::{Tab, TabBar, v_flex};

type SpanMap = BTreeMap<u64, String>;

struct Page;

impl gpui::Render for Page {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .items_start()
            .child(TabBar::new("bar").tabs(vec![
                Tab::new("notes", "Notes").on_click(|_, _| {
                    tracing::debug!("handled notes");
                }),
                Tab::new("plain", "Plain"),
            ]))
    }
}

#[derive(Default)]
struct Captured {
    spans: SpanMap,
    entered: Vec<u64>,
    lines: Vec<String>,
}

#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Captured>>);

#[derive(Default)]
struct Fields(String);

impl tracing::field::Visit for Fields {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        use std::fmt::Write;
        write!(self.0, " {}={value}", field.name()).unwrap();
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        use std::fmt::Write;
        write!(self.0, " {}={value:?}", field.name()).unwrap();
    }
}

impl tracing::Subscriber for Trace {
    fn register_callsite(
        &self,
        _: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        tracing::subscriber::Interest::sometimes()
    }

    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attributes: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let mut captured = self.0.lock().unwrap();
        let id = captured.spans.len() as u64 + 1;
        let mut fields = Fields::default();
        attributes.record(&mut fields);
        captured.spans.insert(
            id,
            format!(
                "{} {}{}",
                attributes.metadata().level(),
                attributes.metadata().name(),
                fields.0
            ),
        );
        tracing::span::Id::from_u64(id)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        let mut captured = self.0.lock().unwrap();
        let group = captured
            .entered
            .last()
            .and_then(|id| captured.spans.get(id))
            .map_or_else(|| "none".to_string(), String::clone);
        captured.lines.push(format!(
            "{group}: {} {}{}",
            event.metadata().level(),
            event.metadata().target(),
            fields.0
        ));
    }

    fn enter(&self, id: &tracing::span::Id) {
        self.0.lock().unwrap().entered.push(id.into_u64());
    }

    fn exit(&self, id: &tracing::span::Id) {
        assert_eq!(self.0.lock().unwrap().entered.pop(), Some(id.into_u64()));
    }
}

#[gpui::test]
fn clicking_a_tab_groups_the_owners_line_in_tab_click(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let window = cx.open_window(size(px(400.), px(200.)), |_, _| Page);
    let mut cx = gpui::VisualTestContext::from_window(window.into(), cx);
    cx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });

    let notes = cx
        .debug_bounds("TAB-notes")
        .expect("notes tab bounds")
        .center();
    let plain = cx
        .debug_bounds("TAB-plain")
        .expect("plain tab bounds")
        .center();
    let trace = Trace::default();

    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();
        cx.simulate_click(notes, gpui::Modifiers::default());
        cx.simulate_click(plain, gpui::Modifiers::default());
    });

    let captured = trace.0.lock().unwrap();
    let clicks: Vec<&String> = captured
        .spans
        .values()
        .filter(|span| span.starts_with("DEBUG tab-click"))
        .collect();
    assert_eq!(
        clicks.len(),
        1,
        "only the clickable tab opens a tab-click group: {:?}",
        captured.spans
    );
    assert!(
        clicks[0].contains("id=") && clicks[0].contains("notes"),
        "the tab-click group carries the tab's id: {clicks:?}"
    );
    assert!(
        captured
            .lines
            .iter()
            .any(|line| line.starts_with("DEBUG tab-click") && line.contains("handled notes")),
        "the owner's line is inside the tab-click group: {:?}",
        captured.lines
    );
}
