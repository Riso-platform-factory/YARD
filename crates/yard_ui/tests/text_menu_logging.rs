#![cfg(feature = "dev")]
// Alone in this binary: captures tracing output and diagnostic logs under one
// shared lock so tests never race on tracing's callsite interest cache.

use gpui::{
    AppContext, Bounds, ClipboardItem, Context, Entity, EntityInputHandler, FocusHandle, Focusable,
    InteractiveElement, IntoElement, Keystroke, Modifiers, MouseButton, ParentElement, Pixels,
    Point, Render, Styled, TestAppContext, VisualTestContext, Window, accesskit::Role, div, point,
    px, size,
};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, Once},
};
use tracing::{
    Level, Metadata, Subscriber,
    field::{Field, Visit},
    span,
    subscriber::Interest,
};
use yard_ui::{
    Menu, NumberField, TextArea, TextField, TextInput, bind_number_field_keys, bind_text_area_keys,
    bind_text_input_keys,
};

static TRACE_LOCK: Mutex<()> = Mutex::new(());
static DIAGNOSTICS_INIT: Once = Once::new();
static DIAGNOSTICS: Mutex<Vec<String>> = Mutex::new(Vec::new());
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

struct Diagnostics;

impl log::Log for Diagnostics {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        DIAGNOSTICS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(record.args().to_string());
    }

    fn flush(&self) {}
}

fn init_diagnostics() {
    DIAGNOSTICS_INIT.call_once(|| {
        log::set_logger(&Diagnostics).expect("single diagnostic logger per test binary");
        log::set_max_level(log::LevelFilter::Trace);
    });
    DIAGNOSTICS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
}

#[derive(Default)]
struct Fields(BTreeMap<String, String>);

impl Visit for Fields {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().into(), value.into());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().into(), format!("{value:?}"));
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.0.insert(field.name().into(), value.to_string());
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.0.insert(field.name().into(), value.to_string());
    }
}

#[derive(Debug)]
struct Record {
    name: &'static str,
    level: Level,
    fields: BTreeMap<String, String>,
    spans: Vec<&'static str>,
}

impl Record {
    fn new(metadata: &Metadata<'static>, fields: Fields, spans: Vec<&'static str>) -> Self {
        Self {
            name: metadata.name(),
            level: *metadata.level(),
            fields: fields.0,
            spans,
        }
    }

    fn field(&self, key: &str) -> Option<&str> {
        self.fields.get(key).map(|value| value.trim_matches('"'))
    }
}

#[derive(Default)]
struct Capture {
    spans: Vec<Record>,
    events: Vec<Record>,
    entered: Vec<span::Id>,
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

    fn new_span(&self, attributes: &span::Attributes<'_>) -> span::Id {
        let mut fields = Fields::default();
        attributes.record(&mut fields);
        let mut capture = self.0.lock().unwrap();
        let active: Vec<_> = capture
            .entered
            .iter()
            .map(|id| capture.spans[id.into_u64() as usize - 1].name)
            .collect();
        capture
            .spans
            .push(Record::new(attributes.metadata(), fields, active));
        span::Id::from_u64(capture.spans.len() as u64)
    }

    fn record(&self, span: &span::Id, record: &span::Record<'_>) {
        let mut fields = Fields::default();
        record.record(&mut fields);
        self.0.lock().unwrap().spans[span.into_u64() as usize - 1]
            .fields
            .extend(fields.0);
    }

    fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}

    fn enter(&self, span: &span::Id) {
        self.0.lock().unwrap().entered.push(span.clone());
    }

    fn exit(&self, span: &span::Id) {
        let mut capture = self.0.lock().unwrap();
        if let Some(pos) = capture.entered.iter().rposition(|id| id == span) {
            capture.entered.remove(pos);
        }
    }

    fn event(&self, event: &tracing::Event<'_>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        let mut capture = self.0.lock().unwrap();
        let active: Vec<_> = capture
            .entered
            .iter()
            .map(|id| capture.spans[id.into_u64() as usize - 1].name)
            .collect();
        capture
            .events
            .push(Record::new(event.metadata(), fields, active));
    }
}

struct AppInitialized;
impl gpui::Global for AppInitialized {}

struct Host<E> {
    root: FocusHandle,
    editor: Entity<E>,
}

impl<E: Render> Render for Host<E> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .relative()
            .track_focus(&self.root)
            .p_4()
            .child(
                div()
                    .w(px(280.))
                    .debug_selector(|| "editor-host".into())
                    .child(self.editor.clone()),
            )
            .child(yard_ui::render_menu_overlay(&self.root, window, cx))
    }
}

struct Harness<E> {
    visual: VisualTestContext,
    entity: Entity<E>,
}

impl<E: Render + Focusable> Harness<E> {
    fn open(
        cx: &mut TestAppContext,
        build: impl FnOnce(&mut Window, &mut Context<E>) -> E,
    ) -> Self {
        cx.update(|cx| {
            if !cx.has_global::<AppInitialized>() {
                cx.set_global(AppInitialized);
                yard_settings::init(cx);
                yard_i18n::init(cx);
                yard_ui::init(cx);
                yard_ui::register_text_menu_provider(cx);
                bind_text_input_keys(cx);
                bind_text_area_keys(cx);
                bind_number_field_keys(cx);
            }
            yard_i18n::set_system_locale_for_tests(cx, Some("en"));
        });
        let window = cx.open_window(size(px(640.), px(420.)), |window, cx| Host {
            root: cx.focus_handle(),
            editor: cx.new(|cx| build(window, cx)),
        });
        let entity = window.read_with(cx, |host, _| host.editor.clone()).unwrap();
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        visual.update(|window, _| window.activate_window());
        let mut harness = Self { visual, entity };
        harness.draw();
        harness
    }

    fn draw(&mut self) {
        self.visual.run_until_parked();
        self.visual.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        self.visual.run_until_parked();
    }

    fn focus_editor(&mut self) {
        let focus = self.editor_focus();
        self.visual.update(|window, cx| focus.focus(window, cx));
        self.draw();
    }

    fn editor_focus(&self) -> FocusHandle {
        self.visual.read(|cx| self.entity.focus_handle(cx))
    }

    fn update<T>(&mut self, update: impl FnOnce(&mut E, &mut Window, &mut Context<E>) -> T) -> T {
        self.visual.update(|window, cx| {
            self.entity
                .update(cx, |editor, cx| update(editor, window, cx))
        })
    }

    fn read<T>(&self, read: impl FnOnce(&E) -> T) -> T {
        self.entity
            .read_with(&self.visual, |editor, _| read(editor))
    }

    fn key(&mut self, key: &str) {
        let os = self.visual.read(|cx| cx.platform_info().os);
        let keystroke = Keystroke::parse_with_os(key, os)
            .unwrap()
            .with_simulated_ime();
        self.visual
            .update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
        self.visual.simulate_event(gpui::KeyUpEvent { keystroke });
        self.draw();
    }

    fn bounds(&mut self, selector: &'static str) -> Bounds<Pixels> {
        self.visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} was not drawn"))
    }

    fn right_click(&mut self, at: Point<Pixels>) {
        self.visual
            .simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
        self.visual
            .simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
        self.draw();
    }

    fn hover(&mut self, selector: &'static str) {
        let at = self.bounds(selector).center();
        self.visual
            .simulate_mouse_move(at, None, Modifiers::default());
        self.draw();
    }

    fn write_clipboard(&self, text: &str) {
        self.visual
            .write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
    }

    /// Finds the menu row matching `label`, clicks it, and returns its row index.
    fn click_menu_item(&mut self, label: &str) -> usize {
        let (_, _, rows) = self
            .visual
            .update(|window, cx| Menu::a11y_nodes(window, cx))
            .unwrap_or_else(|| panic!("expected open menu before clicking {label:?}"));
        let index = rows
            .into_iter()
            .enumerate()
            .find_map(|(idx, (_, node))| {
                (node.role() == Role::MenuItem && node.label() == Some(label)).then_some(idx)
            })
            .unwrap_or_else(|| panic!("menu item {label:?} not found"));
        let at = self.bounds(MENU_ROW_SELECTORS[index]).center();
        self.visual.simulate_click(at, Modifiers::default());
        self.draw();
        index
    }
}

#[gpui::test]
fn text_inputs_log_menu_open_via_and_menu_run_by_index_with_action_logs(cx: &mut TestAppContext) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    init_diagnostics();

    // 1. TextInput: pointer, keyboard, accessibility open + Copy/Cut/Paste run by index
    {
        let mut h = Harness::open(cx, TextInput::new);
        let focus = h.editor_focus();
        h.focus_editor();
        h.update(|input, _, cx| input.set_text("hello", cx));
        h.update(|input, window, cx| input.set_selected_text_range(0..5, window, cx));
        h.draw();
        let wrapper = h.bounds("editor-host");
        let inside = h
            .update(|input, window, cx| input.bounds_for_range(0..5, wrapper, window, cx))
            .expect("selection bounds")
            .center();

        let trace = Trace::default();
        let (copy_index, cut_index, paste_index) =
            tracing::subscriber::with_default(trace.clone(), || {
                h.right_click(inside);
                let copy_index = h.click_menu_item("Copy");

                h.focus_editor();
                h.update(|input, window, cx| input.set_selected_text_range(0..5, window, cx));
                h.draw();
                h.key("shift-f10");
                let cut_index = h.click_menu_item("Cut");

                h.write_clipboard("world");
                h.visual.update(|window, cx| {
                    yard_ui::show_context_menu_for_element(&focus, window, cx);
                });
                h.draw();
                let paste_index = h.click_menu_item("Paste");
                (copy_index, cut_index, paste_index)
            });

        let capture = trace.0.lock().unwrap();
        let opens: Vec<_> = capture
            .spans
            .iter()
            .filter(|span| span.name == "menu-open")
            .collect();
        for via in ["pointer", "keyboard", "accessibility"] {
            assert!(
                opens.iter().any(|span| {
                    span.level == Level::INFO
                        && span.field("via") == Some(via)
                        && span.field("id").is_some_and(|id| !id.is_empty())
                }),
                "TextInput missing INFO menu-open{{id, via={via:?}}} in {opens:?}"
            );
        }
        let open_id = opens[0].field("id").expect("menu-open carries id");

        let runs: Vec<_> = capture
            .spans
            .iter()
            .filter(|span| span.name == "menu-run")
            .collect();
        for index in [copy_index, cut_index, paste_index] {
            let expected = index.to_string();
            assert!(
                runs.iter().any(|span| {
                    span.level == Level::INFO
                        && span.field("id") == Some(open_id)
                        && span.field("item") == Some(expected.as_str())
                }),
                "TextInput missing INFO menu-run{{id={open_id:?}, item={index}}} in {runs:?}"
            );
        }
        // The input's own action handlers run and log inside `menu-run`.
        for action_msg in ["copied", "cut", "pasted"] {
            assert!(
                capture.events.iter().any(|event| {
                    event.field("message") == Some(action_msg) && event.spans.contains(&"menu-run")
                }),
                "expected TextInput action log {action_msg:?} inside menu-run"
            );
        }
    }

    // 2. TextArea: pointer + keyboard open, Cut runs inside menu-run with text-area-edit
    {
        let mut h = Harness::open(cx, TextArea::new);
        h.focus_editor();
        h.update(|area, _, cx| area.set_text("alpha\nbeta", cx));
        h.update(|area, window, cx| area.set_selected_text_range(0..5, window, cx));
        h.draw();
        let center = h.bounds("yard-text-area-viewport").center();

        let trace = Trace::default();
        let cut_index = tracing::subscriber::with_default(trace.clone(), || {
            h.right_click(center);
            h.key("escape");
            h.focus_editor();
            h.update(|area, window, cx| area.set_selected_text_range(0..5, window, cx));
            h.draw();
            h.key("shift-f10");
            h.click_menu_item("Cut")
        });

        let capture = trace.0.lock().unwrap();
        let opens: Vec<_> = capture
            .spans
            .iter()
            .filter(|span| span.name == "menu-open")
            .collect();
        for via in ["pointer", "keyboard"] {
            assert!(
                opens.iter().any(|span| {
                    span.level == Level::INFO
                        && span.field("via") == Some(via)
                        && span.field("id").is_some_and(|id| !id.is_empty())
                }),
                "TextArea missing menu-open via {via:?} in {opens:?}"
            );
        }
        let open_id = opens[0].field("id").expect("TextArea menu-open id");
        let expected = cut_index.to_string();
        assert!(
            capture.spans.iter().any(|span| {
                span.name == "menu-run"
                    && span.level == Level::INFO
                    && span.field("id") == Some(open_id)
                    && span.field("item") == Some(expected.as_str())
            }),
            "TextArea missing menu-run by index {cut_index}"
        );
        assert!(
            capture.spans.iter().any(|span| {
                span.name == "text-area-edit"
                    && span.field("kind") == Some("cut")
                    && span.spans.contains(&"menu-run")
            }),
            "expected TextArea text-area-edit(kind=cut) inside menu-run"
        );
    }

    // 3. TextField (padding right-click) & NumberField
    {
        let mut h = Harness::open(cx, |window, cx| TextField::new(window, cx).label("Name"));
        h.focus_editor();
        h.update(|field, _, cx| field.set_text("ada", cx));
        h.draw();
        let box_bounds = h.bounds("text-field-box");
        let padding = point(box_bounds.left() + px(3.), box_bounds.center().y);

        let trace = Trace::default();
        let select_all_index = tracing::subscriber::with_default(trace.clone(), || {
            h.right_click(padding);
            h.click_menu_item("Select All")
        });
        let capture = trace.0.lock().unwrap();
        let open = capture
            .spans
            .iter()
            .find(|span| span.name == "menu-open" && span.field("via") == Some("pointer"))
            .expect("TextField padding right-click opens with menu-open{via=pointer}");
        let open_id = open.field("id").expect("TextField menu-open id");
        let expected = select_all_index.to_string();
        assert!(
            capture.spans.iter().any(|span| {
                span.name == "menu-run"
                    && span.field("id") == Some(open_id)
                    && span.field("item") == Some(expected.as_str())
            }),
            "TextField missing menu-run for Select All at index {select_all_index}"
        );
    }

    {
        let mut h = Harness::open(cx, |window, cx| NumberField::new(window, cx).value(42.));
        h.focus_editor();
        let trace = Trace::default();
        let select_all_index = tracing::subscriber::with_default(trace.clone(), || {
            h.key("shift-f10");
            h.click_menu_item("Select All")
        });
        let capture = trace.0.lock().unwrap();
        let open = capture
            .spans
            .iter()
            .find(|span| span.name == "menu-open" && span.field("via") == Some("keyboard"))
            .expect("NumberField shift-f10 opens with menu-open{via=keyboard}");
        let open_id = open.field("id").expect("NumberField menu-open id");
        let expected = select_all_index.to_string();
        assert!(
            capture.spans.iter().any(|span| {
                span.name == "menu-run"
                    && span.field("id") == Some(open_id)
                    && span.field("item") == Some(expected.as_str())
            }),
            "NumberField missing menu-run for Select All at index {select_all_index}"
        );
    }
}

#[gpui::test]
fn text_input_menus_never_log_plain_or_masked_values_or_clipboard(cx: &mut TestAppContext) {
    let _serial = TRACE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    init_diagnostics();

    const PLAIN_INPUT_SECRET: &str = "secretPlainInput849201";
    const MASKED_INPUT_SECRET: &str = "secretPassword918273";
    const AREA_LINE1_SECRET: &str = "secretAreaLineOne736152";
    const AREA_LINE2_SECRET: &str = "secretAreaLineTwo645231";
    const FIELD_SECRET: &str = "secretFieldValue554321";
    const MASKED_FIELD_SECRET: &str = "secretFieldPass443210";
    const NUMBER_DRAFT_SECRET: &str = "987654321";
    const CLIPBOARD_SECRET: &str = "secretClipboard332109";

    let secrets = [
        PLAIN_INPUT_SECRET,
        MASKED_INPUT_SECRET,
        AREA_LINE1_SECRET,
        AREA_LINE2_SECRET,
        FIELD_SECRET,
        MASKED_FIELD_SECRET,
        NUMBER_DRAFT_SECRET,
        CLIPBOARD_SECRET,
    ];

    let trace = Trace::default();
    tracing::subscriber::with_default(trace.clone(), || {
        // Plain TextInput
        {
            let mut h = Harness::open(cx, TextInput::new);
            h.focus_editor();
            h.update(|input, _, cx| input.set_text(PLAIN_INPUT_SECRET, cx));
            h.update(|input, window, cx| {
                input.set_selected_text_range(0..PLAIN_INPUT_SECRET.len(), window, cx);
            });
            h.draw();
            let wrapper = h.bounds("editor-host");
            let inside = h
                .update(|input, window, cx| {
                    input.bounds_for_range(0..PLAIN_INPUT_SECRET.len(), wrapper, window, cx)
                })
                .expect("selection bounds")
                .center();
            h.right_click(inside);
            h.hover("menu-row-0");
            h.click_menu_item("Copy");

            h.focus_editor();
            h.key("shift-f10");
            h.click_menu_item("Cut");

            h.key("shift-f10");
            h.click_menu_item("Undo");

            h.key("shift-f10");
            h.click_menu_item("Redo");

            h.write_clipboard(CLIPBOARD_SECRET);
            h.key("shift-f10");
            h.click_menu_item("Paste");
        }

        // Masked TextInput
        {
            let mut h = Harness::open(cx, |window, cx| TextInput::new(window, cx).masked(true));
            h.focus_editor();
            h.update(|input, _, cx| input.set_text(MASKED_INPUT_SECRET, cx));
            h.draw();
            let center = h.bounds("editor-host").center();
            h.right_click(center);
            h.click_menu_item("Select All");

            h.write_clipboard(CLIPBOARD_SECRET);
            h.key("shift-f10");
            h.click_menu_item("Paste");

            h.key("shift-f10");
            h.click_menu_item("Undo");
        }

        // TextArea
        {
            let mut h = Harness::open(cx, TextArea::new);
            h.focus_editor();
            h.update(|area, _, cx| {
                area.set_text(format!("{AREA_LINE1_SECRET}\n{AREA_LINE2_SECRET}"), cx);
            });
            h.draw();
            let center = h.bounds("yard-text-area-viewport").center();
            h.right_click(center);
            h.click_menu_item("Select All");

            h.key("shift-f10");
            h.click_menu_item("Copy");

            h.key("shift-f10");
            h.click_menu_item("Cut");

            h.key("shift-f10");
            h.click_menu_item("Undo");
        }

        // Plain TextField
        {
            let mut h = Harness::open(cx, |window, cx| TextField::new(window, cx).label("Plain"));
            h.focus_editor();
            h.update(|field, _, cx| field.set_text(FIELD_SECRET, cx));
            h.draw();
            let box_bounds = h.bounds("text-field-box");
            h.right_click(point(box_bounds.left() + px(3.), box_bounds.center().y));
            h.click_menu_item("Select All");

            h.key("shift-f10");
            h.click_menu_item("Copy");
        }

        // Masked TextField
        {
            let mut h = Harness::open(cx, |window, cx| {
                TextField::new(window, cx).label("Secret").masked(true)
            });
            h.focus_editor();
            h.update(|field, _, cx| field.set_text(MASKED_FIELD_SECRET, cx));
            h.draw();
            h.key("shift-f10");
            h.click_menu_item("Select All");

            h.key("shift-f10");
            h.key("escape");
        }

        // NumberField
        {
            let mut h = Harness::open(cx, |window, cx| NumberField::new(window, cx).value(1.));
            let input = h.read(|field| field.input().clone());
            h.focus_editor();
            h.visual.update(|_, cx| {
                input.update(cx, |input, cx| input.set_text(NUMBER_DRAFT_SECRET, cx))
            });
            h.draw();
            h.key("shift-f10");
            h.click_menu_item("Select All");

            h.key("shift-f10");
            h.click_menu_item("Copy");
        }
    });

    let capture = trace.0.lock().unwrap();
    assert!(
        capture.spans.iter().any(|span| span.name == "menu-open"),
        "expected menu-open spans to be recorded"
    );
    assert!(
        capture.spans.iter().any(|span| span.name == "menu-run"),
        "expected menu-run spans to be recorded"
    );

    // Every menu-run item field must be an integer index, never a label or text value.
    for span in capture.spans.iter().filter(|span| span.name == "menu-run") {
        let item = span
            .field("item")
            .expect("menu-run must record an item field");
        assert!(
            item.parse::<usize>().is_ok(),
            "menu-run item must be a numeric index, got {item:?}"
        );
    }

    for secret in secrets {
        for record in capture.spans.iter().chain(&capture.events) {
            assert!(
                !record.name.contains(secret),
                "secret {secret:?} leaked in record name {:?}",
                record.name
            );
            for (key, value) in &record.fields {
                assert!(
                    !key.contains(secret) && !value.contains(secret),
                    "secret {secret:?} leaked in tracing field {key}={value:?} of {:?}",
                    record.name
                );
            }
        }
        for line in DIAGNOSTICS.lock().unwrap().iter() {
            assert!(
                !line.contains(secret),
                "secret {secret:?} leaked in diagnostic log {line:?}"
            );
        }
    }
}
