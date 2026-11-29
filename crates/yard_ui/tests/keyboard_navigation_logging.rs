// Alone in this binary: every captured callsite runs under one scoped subscriber,
// preventing tracing's per-callsite interest cache from racing across tests.
use gpui::{
    FocusHandle, InteractiveElement, IntoElement, KeyBinding, ParentElement, Styled,
    TestAppContext, VisualTestContext, div, px, size,
};
use std::{
    cell::Cell,
    collections::BTreeMap,
    rc::Rc,
    sync::{Arc, Mutex},
};
use yard_ui::{Button, Label, List, ListItem, StatusBar, Tab, TabBar, Toolbar, v_flex};

gpui::actions!(keyboard_nav_logging_test, [FocusNext, FocusPrevious]);

#[allow(dead_code)]
#[derive(Clone, Debug)]
struct SpanRecord {
    id: u64,
    name: String,
    level: tracing::Level,
}

#[derive(Clone, Debug)]
struct EventRecord {
    group: Option<u64>,
    level: tracing::Level,
    message: String,
    fields: BTreeMap<String, String>,
}

#[derive(Default)]
struct Captured {
    spans: Vec<SpanRecord>,
    entered: Vec<u64>,
    events: Vec<EventRecord>,
}

#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Captured>>);

#[derive(Default)]
struct FieldMap(BTreeMap<String, String>);

impl tracing::field::Visit for FieldMap {
    fn record_u64(&mut self, field: &tracing::field::Field, value: u64) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }

    fn record_i64(&mut self, field: &tracing::field::Field, value: i64) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }

    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.insert(
            field.name().to_owned(),
            format!("{value:?}").trim_matches('"').to_owned(),
        );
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
        captured.spans.push(SpanRecord {
            id,
            name: attributes.metadata().name().to_owned(),
            level: *attributes.metadata().level(),
        });
        tracing::span::Id::from_u64(id)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let mut fields = FieldMap::default();
        event.record(&mut fields);
        let message = fields.0.remove("message").unwrap_or_default();
        let mut captured = self.0.lock().unwrap();
        let group = captured.entered.last().copied();
        captured.events.push(EventRecord {
            group,
            level: *event.metadata().level(),
            message,
            fields: fields.0,
        });
    }

    fn enter(&self, id: &tracing::span::Id) {
        self.0.lock().unwrap().entered.push(id.into_u64());
    }

    fn exit(&self, id: &tracing::span::Id) {
        assert_eq!(self.0.lock().unwrap().entered.pop(), Some(id.into_u64()));
    }
}

fn step_frames(visual: &mut VisualTestContext, frames: usize) {
    for _ in 0..frames {
        visual.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
}

fn capture_slice(trace: &Trace, f: impl FnOnce()) -> (Vec<SpanRecord>, Vec<EventRecord>) {
    let (spans_before, events_before) = {
        let captured = trace.0.lock().unwrap();
        (captured.spans.len(), captured.events.len())
    };
    f();
    let captured = trace.0.lock().unwrap();
    (
        captured.spans[spans_before..].to_vec(),
        captured.events[events_before..].to_vec(),
    )
}

fn assert_roving_keystroke_trace(
    trace: &Trace,
    visual: &mut VisualTestContext,
    composite: &str,
    key: &str,
    expected_index: usize,
) {
    let (spans, events) = capture_slice(trace, || {
        visual.simulate_keystrokes(key);
    });
    step_frames(visual, 1);

    assert!(
        spans.is_empty(),
        "{composite} `{key}` must not open a lifecycle group per keystroke: {spans:#?}"
    );
    let roving: Vec<&EventRecord> = events
        .iter()
        .filter(|event| event.message == "roving focus")
        .collect();
    assert_eq!(
        roving.len(),
        1,
        "{composite} `{key}` must log one `roving focus` trace event: {events:#?}"
    );
    let event = roving[0];
    assert_eq!(
        event.level,
        tracing::Level::TRACE,
        "{composite} `{key}` `roving focus` must log at TRACE only: {event:#?}"
    );
    assert_eq!(
        event.group, None,
        "{composite} `{key}` `roving focus` must not sit inside a per-keystroke group: {event:#?}"
    );
    let expected_fields = BTreeMap::from([("index".to_owned(), expected_index.to_string())]);
    assert_eq!(
        event.fields, expected_fields,
        "{composite} `{key}` `roving focus` fields must be exactly {{index={expected_index}}}: {event:#?}"
    );
    assert!(
        events
            .iter()
            .all(|event| event.level == tracing::Level::TRACE),
        "{composite} `{key}` must log at TRACE only: {events:#?}"
    );
}

struct CompositesLogView {
    host_focus: FocusHandle,
    selected_tab: Rc<Cell<usize>>,
    row_handles: [FocusHandle; 3],
}

impl CompositesLogView {
    fn new(cx: &mut gpui::Context<Self>, selected_tab: Rc<Cell<usize>>) -> Self {
        Self {
            host_focus: cx.focus_handle(),
            selected_tab,
            row_handles: [cx.focus_handle(), cx.focus_handle(), cx.focus_handle()],
        }
    }
}

fn tab_region(index: isize, region: gpui::Div) -> gpui::Div {
    region.tab_index(index).tab_stop(false).tab_group()
}

impl gpui::Render for CompositesLogView {
    fn render(&mut self, _: &mut gpui::Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let current = self.selected_tab.get();
        let tabs = [("t0", "First"), ("t1", "Second"), ("t2", "Third")]
            .into_iter()
            .enumerate()
            .map(|(index, (id, label))| {
                let selected = self.selected_tab.clone();
                let view = cx.weak_entity();
                Tab::new(id, label)
                    .selected(index == current)
                    .on_click(move |_, cx| {
                        selected.set(index);
                        let _ = view.update(cx, |_, cx| cx.notify());
                    })
            })
            .collect();

        let mut list = List::new().id("log-list");
        for (index, (id, label)) in [("r0", "Row 0"), ("r1", "Row 1"), ("r2", "Row 2")]
            .into_iter()
            .enumerate()
        {
            list = list.child(
                ListItem::new(id)
                    .track_focus(&self.row_handles[index])
                    .child(Label::new(label))
                    .on_click(|_, _| {}),
            );
        }

        v_flex()
            .id("host")
            .key_context("Host")
            .track_focus(&self.host_focus)
            .on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
            .on_action(|_: &FocusPrevious, window, cx| window.focus_prev(cx))
            .size_full()
            .p_4()
            .gap_4()
            .items_start()
            .child(tab_region(0, div().w_full()).child(TabBar::new("log-tabs").tabs(tabs)))
            .child(tab_region(1, div().w(px(240.))).child(list))
            .child(
                tab_region(2, div().w_full()).child(
                    StatusBar::new("log-status")
                        .left(Button::new("s0", "One").on_click(|_, _| {}))
                        .left(Button::new("s1", "Two").on_click(|_, _| {}))
                        .right(Button::new("s2", "Three").on_click(|_, _| {})),
                ),
            )
            .child(
                tab_region(3, div().w_full()).child(
                    Toolbar::new("log-toolbar")
                        .aria_label("Actions")
                        .child(Button::new("tb0", "Alpha").on_click(|_, _| {}))
                        .child(Button::new("tb1", "Beta").on_click(|_, _| {}))
                        .child(Button::new("tb2", "Gamma").on_click(|_, _| {})),
                ),
            )
    }
}

#[gpui::test]
fn roving_focus_logs_trace_only_with_index_and_no_group_per_keystroke(cx: &mut TestAppContext) {
    let trace = Trace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        tracing::callsite::rebuild_interest_cache();
        cx.update(|cx| {
            yard_ui::init(cx);
            cx.bind_keys([
                KeyBinding::new("tab", FocusNext, Some("Host")),
                KeyBinding::new("shift-tab", FocusPrevious, Some("Host")),
            ]);
        });
        let selected_tab = Rc::new(Cell::new(0));
        let selected_for_view = selected_tab.clone();
        let window = cx.open_window(size(px(640.), px(480.)), move |_, cx| {
            CompositesLogView::new(cx, selected_for_view)
        });
        let host_focus = window
            .read_with(cx, |view, _| view.host_focus.clone())
            .unwrap();
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        step_frames(&mut visual, 2);

        visual.update(|window, cx| window.focus(&host_focus, cx));
        step_frames(&mut visual, 1);

        // 1. TabBar: Tab enters tab 0; Right -> 1, End -> 2, Home -> 0.
        visual.simulate_keystrokes("tab");
        step_frames(&mut visual, 1);
        assert_roving_keystroke_trace(&trace, &mut visual, "TabBar", "right", 1);
        assert_roving_keystroke_trace(&trace, &mut visual, "TabBar", "end", 2);
        assert_roving_keystroke_trace(&trace, &mut visual, "TabBar", "home", 0);

        // 2. List: Tab leaves TabBar and enters List row 0; Down -> 1, End -> 2, Up -> 1, Home -> 0.
        visual.simulate_keystrokes("tab");
        step_frames(&mut visual, 1);
        assert_roving_keystroke_trace(&trace, &mut visual, "List", "down", 1);
        assert_roving_keystroke_trace(&trace, &mut visual, "List", "end", 2);
        assert_roving_keystroke_trace(&trace, &mut visual, "List", "up", 1);
        assert_roving_keystroke_trace(&trace, &mut visual, "List", "home", 0);

        // 3. StatusBar: Tab leaves List and enters StatusBar control 0; Right -> 1, Right -> 2, Left -> 1.
        visual.simulate_keystrokes("tab");
        step_frames(&mut visual, 1);
        assert_roving_keystroke_trace(&trace, &mut visual, "StatusBar", "right", 1);
        assert_roving_keystroke_trace(&trace, &mut visual, "StatusBar", "right", 2);
        assert_roving_keystroke_trace(&trace, &mut visual, "StatusBar", "left", 1);

        // 4. Toolbar: each StatusBar control is its own Tab stop (s0, s1, s2), so from s1 two Tabs
        // reach Toolbar control 0 (s1 -> s2 -> tb0); Right -> 1, Right -> 2, Left -> 1, Left -> 0.
        let tab_before_toolbar = selected_tab.get();
        visual.simulate_keystrokes("tab");
        step_frames(&mut visual, 1);
        visual.simulate_keystrokes("tab");
        step_frames(&mut visual, 1);
        assert_roving_keystroke_trace(&trace, &mut visual, "Toolbar", "right", 1);
        assert_eq!(
            selected_tab.get(),
            tab_before_toolbar,
            "two Tabs from StatusBar s1 must land in Toolbar, not wrap back to TabBar"
        );
        assert_roving_keystroke_trace(&trace, &mut visual, "Toolbar", "right", 2);
        assert_roving_keystroke_trace(&trace, &mut visual, "Toolbar", "left", 1);
        assert_roving_keystroke_trace(&trace, &mut visual, "Toolbar", "left", 0);
    });

    let captured = trace.0.lock().unwrap();
    assert!(captured.entered.is_empty(), "every span must exit cleanly");
    assert!(
        captured
            .events
            .iter()
            .all(|event| event.level != tracing::Level::ERROR),
        "no ERROR events expected: {:#?}",
        captured.events
    );
}
