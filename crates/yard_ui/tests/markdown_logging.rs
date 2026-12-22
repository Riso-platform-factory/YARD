// Alone in this binary: captures tracing output and installs the process-wide
// diagnostic logger so no other test can race on tracing's callsite cache.
// Every test in this file takes `LOG_LOCK`. Run this target 20 times once the
// implementation exists to verify there is no flakiness.
//
// Note: `yard_ui` sits below `yard_test` in the workspace dependency graph, so
// this binary captures tracing and diagnostics directly with
// `tracing::subscriber::with_default` and a process-wide diagnostic logger,
// matching `text_area_grow_logging.rs` and `text_completion_logging.rs`.

#![cfg(feature = "dev")]

use gpui::{
    AppContext, Bounds, ClipboardItem, Context, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, KeyUpEvent, Keystroke, Modifiers, MouseButton, ParentElement, Pixels, Point,
    Render, Styled, TestAppContext, VisualTestContext, Window, accesskit::Role, div, px, size,
};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    rc::Rc,
    sync::{Arc, Mutex, MutexGuard, Once},
};
use tracing::{
    Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
    subscriber::Interest,
};
use tracing_subscriber::{Layer, layer::Context as LayerContext, prelude::*, registry::LookupSpan};
use yard_ui::{Markdown, Menu, bind_rich_text_keys, v_flex};

type FieldMap = BTreeMap<String, String>;
type CaptureArc = Arc<Mutex<Captured>>;
type StringLog = Rc<RefCell<Vec<String>>>;

#[cfg(target_os = "macos")]
const PRIMARY: &str = "cmd";
#[cfg(not(target_os = "macos"))]
const PRIMARY: &str = "ctrl";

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

static LOG_LOCK: Mutex<()> = Mutex::new(());
static LOGGER_INIT: Once = Once::new();
static DIAGNOSTICS: Mutex<Vec<DiagnosticEntry>> = Mutex::new(Vec::new());

fn lock_logging() -> MutexGuard<'static, ()> {
    let guard = LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    LOGGER_INIT.call_once(|| {
        log::set_logger(&DiagnosticLogger).expect("this logging binary owns the global logger");
        log::set_max_level(log::LevelFilter::Trace);
    });
    guard
}

#[derive(Clone, Debug)]
struct DiagnosticEntry {
    level: log::Level,
    target: String,
    message: String,
}

struct DiagnosticLogger;

impl log::Log for DiagnosticLogger {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        DIAGNOSTICS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(DiagnosticEntry {
                level: record.level(),
                target: record.target().to_owned(),
                message: record.args().to_string(),
            });
    }

    fn flush(&self) {}
}

fn clear_diagnostics() {
    DIAGNOSTICS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
}

fn diagnostics() -> Vec<DiagnosticEntry> {
    DIAGNOSTICS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

#[derive(Default, Debug)]
struct Values(FieldMap);

impl Visit for Values {
    fn record_u64(&mut self, field: &Field, value: u64) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }

    fn record_i64(&mut self, field: &Field, value: i64) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.0.insert(field.name().to_owned(), value.to_string());
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().to_owned(), format!("{value:?}"));
    }
}

#[derive(Clone, Debug)]
struct TraceEntry {
    id: u64,
    name: &'static str,
    target: &'static str,
    level: Level,
    fields: FieldMap,
    parents: Vec<u64>,
    parent: Option<u64>,
}

#[derive(Clone, Debug)]
enum TraceOp {
    NewSpan(u64),
    Enter(u64),
    Exit(u64),
    Record {
        id: u64,
        fields: FieldMap,
    },
    Event {
        target: &'static str,
        level: Level,
        entered: Vec<u64>,
    },
}

#[derive(Default, Debug)]
struct Captured {
    spans: BTreeMap<u64, TraceEntry>,
    entered: Vec<u64>,
    events: Vec<TraceEntry>,
    timeline: Vec<TraceOp>,
    next_id: u64,
}

fn unquote(value: &str) -> &str {
    value.trim_matches(|c| c == '"' || c == '\'')
}

fn parse_usize_field(fields: &FieldMap, keys: &[&str]) -> Option<usize> {
    keys.iter()
        .find_map(|key| fields.get(*key))
        .and_then(|value| unquote(value).parse::<usize>().ok())
}

fn parse_bool_field(fields: &FieldMap, keys: &[&str]) -> Option<bool> {
    keys.iter()
        .find_map(|key| fields.get(*key))
        .and_then(|value| unquote(value).parse::<bool>().ok())
        .or_else(|| {
            fields
                .iter()
                .filter(|(key, _)| *key != "message")
                .find_map(|(_, value)| unquote(value).parse::<bool>().ok())
        })
}

fn is_markdown_target(target: &str) -> bool {
    target.starts_with("yard_ui::") && target.contains("::markdown")
}

fn is_markdown_or_rich_text_target(target: &str) -> bool {
    is_markdown_target(target)
        || (target.starts_with("yard_ui::") && target.contains("::rich_text"))
}

impl Captured {
    fn clear(&mut self) {
        self.spans.clear();
        self.events.clear();
        self.timeline.clear();
    }

    fn ancestors(&self, span_id: u64) -> Vec<u64> {
        let mut out = Vec::new();
        let mut cursor = self.spans.get(&span_id).and_then(|span| span.parent);
        while let Some(parent_id) = cursor {
            if out.contains(&parent_id) {
                break;
            }
            out.push(parent_id);
            cursor = self.spans.get(&parent_id).and_then(|span| span.parent);
        }
        out
    }

    fn markdown_info_groups(&self) -> Vec<TraceEntry> {
        self.spans
            .values()
            .filter(|span| is_markdown_target(span.target) && span.level <= Level::INFO)
            .cloned()
            .collect()
    }

    fn parse_groups(&self) -> Vec<TraceEntry> {
        self.spans
            .values()
            .filter(|span| span.name == "markdown-parse")
            .cloned()
            .collect()
    }

    fn debug_reasons_in_parse(&self) -> Vec<String> {
        let parse_ids: Vec<u64> = self
            .spans
            .values()
            .filter(|span| span.name == "markdown-parse")
            .map(|span| span.id)
            .collect();
        self.events
            .iter()
            .filter(|event| {
                event.level == Level::DEBUG && event.parents.iter().any(|id| parse_ids.contains(id))
            })
            .filter_map(|event| {
                if let Some(reason) = event.fields.get("reason") {
                    return Some(unquote(reason).to_owned());
                }
                let msg = event.fields.get("message").map(|m| unquote(m))?;
                if msg.contains("set-text") {
                    Some("set-text".to_owned())
                } else if msg.contains("append") {
                    Some("append".to_owned())
                } else if msg.contains("reference-definition") {
                    Some("reference-definition".to_owned())
                } else {
                    None
                }
            })
            .collect()
    }

    /// Collects `TRACE` events emitted by `append` that record the appended
    /// byte count and whether a parse was already running.
    fn append_trace_records(&self) -> Vec<(usize, bool)> {
        self.events
            .iter()
            .filter(|event| event.level == Level::TRACE && is_markdown_target(event.target))
            .filter_map(|event| {
                let bytes = parse_usize_field(&event.fields, &["bytes", "chunk_bytes", "len"])?;
                let running = parse_bool_field(
                    &event.fields,
                    &[
                        "running",
                        "already_running",
                        "pending",
                        "parsing",
                        "parse_running",
                        "in_flight",
                        "coalesced",
                        "queued",
                        "busy",
                    ],
                )?;
                Some((bytes, running))
            })
            .collect()
    }

    fn info_events(&self) -> Vec<TraceEntry> {
        self.events
            .iter()
            .filter(|event| {
                event.level == Level::INFO && is_markdown_or_rich_text_target(event.target)
            })
            .cloned()
            .collect()
    }

    fn error_events(&self) -> Vec<TraceEntry> {
        self.events
            .iter()
            .filter(|event| {
                event.level == Level::ERROR && is_markdown_or_rich_text_target(event.target)
            })
            .cloned()
            .collect()
    }
}

#[derive(Clone, Default)]
struct Trace(CaptureArc);

impl Trace {
    fn clear(&self) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    fn snapshot_dump(&self) -> String {
        let guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
        format!("{:#?}", *guard)
    }

    fn with<R>(&self, f: impl FnOnce(&Captured) -> R) -> R {
        let guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
        f(&guard)
    }
}

#[derive(Clone, Copy)]
struct TraceSpanId(u64);

fn trace_id<S: Subscriber + for<'a> LookupSpan<'a>>(
    id: &Id,
    cx: &LayerContext<'_, S>,
) -> Option<u64> {
    cx.span(id)?
        .extensions()
        .get::<TraceSpanId>()
        .map(|id| id.0)
}

impl<S: Subscriber + for<'a> LookupSpan<'a>> Layer<S> for Trace {
    fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
        Interest::sometimes()
    }

    fn enabled(&self, _: &Metadata<'_>, _: LayerContext<'_, S>) -> bool {
        true
    }

    fn on_new_span(&self, attributes: &Attributes<'_>, id: &Id, cx: LayerContext<'_, S>) {
        let mut values = Values::default();
        attributes.record(&mut values);
        let span = cx
            .span(id)
            .expect("registry span exists during on_new_span");
        let parent = span
            .parent()
            .and_then(|parent| parent.extensions().get::<TraceSpanId>().map(|id| id.0));
        let trace_id = {
            let mut data = self.0.lock().unwrap_or_else(|e| e.into_inner());
            data.next_id += 1;
            let trace_id = data.next_id;
            let parents = data.entered.clone();
            data.spans.insert(
                trace_id,
                TraceEntry {
                    id: trace_id,
                    name: attributes.metadata().name(),
                    target: attributes.metadata().target(),
                    level: *attributes.metadata().level(),
                    fields: values.0,
                    parents,
                    parent,
                },
            );
            data.timeline.push(TraceOp::NewSpan(trace_id));
            trace_id
        };
        span.extensions_mut().insert(TraceSpanId(trace_id));
    }

    fn on_record(&self, id: &Id, values: &Record<'_>, cx: LayerContext<'_, S>) {
        let Some(trace_id) = trace_id(id, &cx) else {
            return;
        };
        let mut fields = Values::default();
        values.record(&mut fields);
        let mut data = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(span) = data.spans.get_mut(&trace_id) {
            span.fields.extend(fields.0.clone());
        }
        data.timeline.push(TraceOp::Record {
            id: trace_id,
            fields: fields.0,
        });
    }

    fn on_event(&self, event: &Event<'_>, cx: LayerContext<'_, S>) {
        let mut values = Values::default();
        event.record(&mut values);
        let explicit_parent = event.parent().and_then(|parent| trace_id(parent, &cx));
        let mut data = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let mut parents = data.entered.clone();
        if let Some(parent) = explicit_parent {
            parents.push(parent);
        }
        let entered = data.entered.clone();
        data.timeline.push(TraceOp::Event {
            target: event.metadata().target(),
            level: *event.metadata().level(),
            entered,
        });
        data.events.push(TraceEntry {
            id: 0,
            name: event.metadata().name(),
            target: event.metadata().target(),
            level: *event.metadata().level(),
            fields: values.0,
            parents,
            parent: explicit_parent,
        });
    }

    fn on_enter(&self, id: &Id, cx: LayerContext<'_, S>) {
        let Some(trace_id) = trace_id(id, &cx) else {
            return;
        };
        let mut data = self.0.lock().unwrap_or_else(|e| e.into_inner());
        data.entered.push(trace_id);
        data.timeline.push(TraceOp::Enter(trace_id));
    }

    fn on_exit(&self, id: &Id, cx: LayerContext<'_, S>) {
        let Some(trace_id) = trace_id(id, &cx) else {
            return;
        };
        let mut data = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let popped = data.entered.pop();
        assert_eq!(popped, Some(trace_id), "span exit order mismatch");
        data.timeline.push(TraceOp::Exit(trace_id));
    }
}

/// Pumps only frames GPUI scheduled itself without calling `window.refresh()`.
fn settle_scheduled(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    for _ in 0..16 {
        let ran = visual.update(|window, cx| window.simulate_next_frame(cx));
        visual.run_until_parked();
        if ran == 0 {
            break;
        }
    }
}

struct LogHost {
    root: FocusHandle,
    markdown: Entity<Markdown>,
}

impl Render for LogHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .relative()
            .p_4()
            .track_focus(&self.root)
            .child(div().w(px(520.)).child(self.markdown.clone()))
            .child(yard_ui::render_menu_overlay(&self.root, window, cx))
    }
}

struct LogFixture {
    visual: VisualTestContext,
    markdown: Entity<Markdown>,
}

impl LogFixture {
    fn open(
        cx: &mut TestAppContext,
        build: impl FnOnce(&mut Window, &mut Context<Markdown>) -> Markdown,
    ) -> Self {
        let window = cx.open_window(size(px(640.), px(900.)), move |window, cx| {
            let markdown = cx.new(|cx| build(window, cx));
            LogHost {
                root: cx.focus_handle(),
                markdown,
            }
        });
        let markdown = window
            .read_with(cx, |host, _| host.markdown.clone())
            .unwrap();
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        visual.update(|window, cx| {
            window.activate_window();
            markdown.focus_handle(cx).focus(window, cx);
        });
        settle_scheduled(&mut visual);
        Self { visual, markdown }
    }

    fn settle(&mut self) {
        settle_scheduled(&mut self.visual);
    }

    fn set_text(&mut self, text: &str) {
        self.visual
            .update(|_, cx| self.markdown.update(cx, |md, cx| md.set_text(text, cx)));
        self.settle();
    }

    fn append_unparked(&mut self, chunk: &str) {
        self.visual
            .update(|_, cx| self.markdown.update(cx, |md, cx| md.append(chunk, cx)));
    }

    fn append(&mut self, chunk: &str) {
        self.append_unparked(chunk);
        self.settle();
    }

    fn parses_run(&self) -> usize {
        self.markdown
            .read_with(&self.visual, |md, _| md.parses_run())
    }

    fn tick_background_only(&self) -> bool {
        self.visual.cx.dispatcher.tick(true)
    }

    fn tick_one(&self) -> bool {
        self.visual.cx.dispatcher.tick(false)
    }

    fn drive_background_parse_without_swap(&self, parses_before: usize) {
        if self.tick_background_only() {
            return;
        }
        for _ in 0..8 {
            if self.tick_background_only() {
                return;
            }
            if !self.tick_one() {
                return;
            }
            if self.parses_run() > parses_before {
                return;
            }
        }
    }

    fn bounds(&mut self, selector: &str) -> Bounds<Pixels> {
        let key: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        self.visual
            .debug_bounds(key)
            .unwrap_or_else(|| panic!("expected debug selector `{selector}` to be drawn"))
    }

    fn key(&mut self, key: &str) {
        let os = self.visual.read(|cx| cx.platform_info().os);
        let keystroke = Keystroke::parse_with_os(key, os)
            .unwrap()
            .with_simulated_ime();
        self.visual
            .update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
        self.visual.simulate_event(KeyUpEvent { keystroke });
        self.settle();
    }

    fn shortcut(&mut self, key: &str) {
        self.key(&format!("{PRIMARY}-{key}"));
    }

    fn click_at(&mut self, at: Point<Pixels>) {
        self.visual
            .simulate_mouse_move(at, None, Modifiers::default());
        self.visual
            .simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
        self.visual
            .simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
        self.settle();
    }

    fn right_click_at(&mut self, at: Point<Pixels>) {
        self.visual
            .simulate_mouse_move(at, None, Modifiers::default());
        self.visual
            .simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
        self.visual
            .simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
        self.settle();
    }

    fn click_menu_item(&mut self, label: &str) {
        let (_, root, rows) = self
            .visual
            .update(|window, cx| Menu::a11y_nodes(window, cx))
            .expect("expected context menu to be open");
        assert_eq!(root.role(), Role::Menu);
        let index = rows
            .into_iter()
            .enumerate()
            .find_map(|(i, (_, node))| {
                (node.role() == Role::MenuItem && node.label() == Some(label)).then_some(i)
            })
            .unwrap_or_else(|| panic!("menu item {label:?} not found"));
        let at = self.bounds(MENU_ROW_SELECTORS[index]).center();
        self.click_at(at);
    }
}

fn init_before_trace(cx: &mut TestAppContext) {
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_i18n::init(cx);
        yard_ui::init(cx);
        yard_ui::register_text_menu_provider(cx);
        bind_rich_text_keys(cx);
        yard_i18n::set_system_locale_for_tests(cx, Some("en"));
    });
}

#[gpui::test]
fn markdown_parse_groups_full_parse_reasons_append_trace_and_never_leaks_content(
    cx: &mut TestAppContext,
) {
    const SECRET_HEADING: &str = "SecretHeadingSentinel7x";
    const SECRET_PARA: &str = "ClassifiedParaBody9k";
    const SECRET_LIST: &str = "PrivateListToken4m";
    const SECRET_QUOTE: &str = "ConfidentialQuote2z";
    const SECRET_CODE: &str = "SecretCodeSnippet8p";
    const SECRET_LANG: &str = "secretlang";
    const SECRET_CELL: &str = "RestrictedCellValue3q";
    const SECRET_LINK_LABEL: &str = "HiddenLinkLabel5v";
    const SECRET_LINK_HOST: &str = "private-md.internal";
    const SECRET_LINK_PATH: &str = "confidential/secret-path-667";
    const SECRET_LINK_URL: &str =
        "https://private-md.internal/confidential/secret-path-667?token=topsecret42";
    const SECRET_BARE_URL: &str = "https://bare-secret.internal/leak-check-889";
    const SECRET_REF_ID: &str = "secretrefid";
    const SECRET_REF_URL: &str = "https://ref-secret.internal/resolved-991";
    const SECRET_APPEND: &str = "StreamedTailSecret6n";
    const SECRET_HTML_TAG: &str = "secret-raw-tag";
    const SECRET_COMMENT: &str = "secret-html-comment";
    const SECRET_IMAGE_ALT: &str = "SecretImageAlt1w";
    const SECRET_IMAGE_URL: &str = "https://img-secret.internal/pic.png";
    const SECRET_REL_LINK: &str = "secret-relative-doc.md";
    const SECRET_ANCHOR: &str = "#secret-anchor-target";
    const SECRET_CLIPBOARD: &str = "PreexistingClipboardSecret0r";

    let _lock = lock_logging();
    let trace = Trace::default();
    let mut all_dumps = Vec::new();
    clear_diagnostics();

    init_before_trace(cx);

    let initial_doc = format!(
        "# {SECRET_HEADING}\n\n\
         {SECRET_PARA} [{SECRET_LINK_LABEL}]({SECRET_LINK_URL}) and {SECRET_BARE_URL} and [ref][{SECRET_REF_ID}].\n\n\
         - {SECRET_LIST}\n\n\
         > {SECRET_QUOTE}\n\n\
         ```{SECRET_LANG}\n{SECRET_CODE}\n```\n\n\
         | Col |\n| --- |\n| {SECRET_CELL} |\n\n\
         <{SECRET_HTML_TAG}>body</{SECRET_HTML_TAG}> <!-- {SECRET_COMMENT} --> ![{SECRET_IMAGE_ALT}]({SECRET_IMAGE_URL})\n\n\
         Tail start"
    );

    let opened: StringLog = Rc::default();
    let opened_cb = opened.clone();

    tracing::subscriber::with_default(tracing_subscriber::registry().with(trace.clone()), || {
        let mut fixture = LogFixture::open(cx, move |window, cx| {
            let opened = opened_cb.clone();
            Markdown::new("", window, cx)
                .label("Logged markdown")
                .on_link(move |url, _, _| opened.borrow_mut().push(url.to_owned()))
        });
        all_dumps.push(trace.snapshot_dump());
        trace.clear();

        // 1. set_text -> markdown-parse INFO span with `blocks` and `bytes`, and DEBUG reason "set-text".
        fixture.set_text(&initial_doc);
        trace.with(|captured| {
            assert!(captured.entered.is_empty(), "all spans must be exited");
            let groups = captured.parse_groups();
            assert!(
                !groups.is_empty(),
                "set_text must open a `markdown-parse` group"
            );
            let group = groups.last().unwrap();
            assert_eq!(group.level, Level::INFO);
            let blocks = parse_usize_field(&group.fields, &["blocks"]).unwrap_or_else(|| {
                panic!("markdown-parse missing numeric `blocks` field: {group:#?}")
            });
            let bytes = parse_usize_field(&group.fields, &["bytes"]).unwrap_or_else(|| {
                panic!("markdown-parse missing numeric `bytes` field: {group:#?}")
            });
            assert!(
                blocks >= 8,
                "expected at least 8 parsed top-level blocks on set_text, got {blocks}"
            );
            assert_eq!(
                bytes,
                initial_doc.len(),
                "markdown-parse `bytes` on set_text must equal source byte length"
            );
            let reasons = captured.debug_reasons_in_parse();
            assert!(
                reasons.iter().any(|r| r == "set-text"),
                "set_text must log a DEBUG reason `set-text` inside markdown-parse; saw {reasons:?} in {captured:#?}"
            );
        });
        all_dumps.push(trace.snapshot_dump());
        trace.clear();

        // 2. Tail append -> TRACE append line with byte count and running=false,
        //    and full background `markdown-parse` group with DEBUG reason "append".
        let tail_chunk = format!(" {SECRET_APPEND}");
        let len_after_tail = initial_doc.len() + tail_chunk.len();
        fixture.append(&tail_chunk);
        trace.with(|captured| {
            assert!(captured.entered.is_empty(), "all spans must be exited");
            let groups = captured.parse_groups();
            assert!(
                !groups.is_empty(),
                "append must open a `markdown-parse` group"
            );
            let group = groups.last().unwrap();
            assert_eq!(group.level, Level::INFO);
            let blocks = parse_usize_field(&group.fields, &["blocks"]).unwrap_or_else(|| {
                panic!("markdown-parse on append missing `blocks`: {group:#?}")
            });
            let bytes = parse_usize_field(&group.fields, &["bytes"]).unwrap_or_else(|| {
                panic!("markdown-parse on append missing `bytes`: {group:#?}")
            });
            assert!(
                blocks >= 8,
                "append must run a full parse of all blocks (>= 8), got {blocks}"
            );
            assert_eq!(
                bytes, len_after_tail,
                "markdown-parse `bytes` on append must equal full source byte length"
            );
            let reasons = captured.debug_reasons_in_parse();
            assert!(
                reasons.iter().any(|r| r == "append"),
                "append must log DEBUG reason `append` inside markdown-parse; saw {reasons:?} in {captured:#?}"
            );
            assert!(
                !reasons
                    .iter()
                    .any(|r| r == "set-text" || r == "reference-definition"),
                "append must not log `set-text` or legacy `reference-definition` reason: {reasons:?}"
            );
            let append_traces = captured.append_trace_records();
            assert!(
                append_traces.contains(&(tail_chunk.len(), false)),
                "append while idle must log a TRACE line with chunk byte count ({}) and already-running = false; saw {append_traces:?} in {captured:#?}",
                tail_chunk.len()
            );
        });
        all_dumps.push(trace.snapshot_dump());
        trace.clear();

        // 3. Appending a link reference definition followed immediately (without
        //    parking) by another chunk -> first TRACE logs already-running = false,
        //    second logs already-running = true, and settled parses log DEBUG
        //    reason "append" (never legacy "reference-definition").
        let ref_chunk = format!("\n\n[{SECRET_REF_ID}]: {SECRET_REF_URL}");
        let overlap_chunk = "\n";
        let full_len = len_after_tail + ref_chunk.len() + overlap_chunk.len();
        fixture.append_unparked(&ref_chunk);
        fixture.append_unparked(overlap_chunk);
        fixture.settle();
        trace.with(|captured| {
            assert!(captured.entered.is_empty(), "all spans must be exited");
            let groups = captured.parse_groups();
            assert!(
                !groups.is_empty(),
                "appending a reference definition must open a `markdown-parse` group"
            );
            let group = groups.last().unwrap();
            assert_eq!(group.level, Level::INFO);
            let blocks = parse_usize_field(&group.fields, &["blocks"]).unwrap_or_else(|| {
                panic!("markdown-parse missing `blocks` on append: {group:#?}")
            });
            let bytes = parse_usize_field(&group.fields, &["bytes"]).unwrap_or_else(|| {
                panic!("markdown-parse missing `bytes` on append: {group:#?}")
            });
            assert!(
                blocks >= 8,
                "reference-definition append must parse all blocks (>= 8), got {blocks}"
            );
            assert_eq!(
                bytes, full_len,
                "final markdown-parse `bytes` after overlapping appends must equal full source length"
            );
            let reasons = captured.debug_reasons_in_parse();
            assert!(
                reasons.iter().any(|r| r == "append"),
                "appending a link reference definition must log DEBUG `append` inside markdown-parse; saw {reasons:?}"
            );
            assert!(
                !reasons.iter().any(|r| r == "reference-definition"),
                "legacy `reference-definition` parse reason must no longer be logged; saw {reasons:?}"
            );
            let append_traces = captured.append_trace_records();
            assert!(
                append_traces.contains(&(ref_chunk.len(), false)),
                "first append must log TRACE with chunk bytes ({}) and already-running = false; saw {append_traces:?}",
                ref_chunk.len()
            );
            assert!(
                append_traces.contains(&(overlap_chunk.len(), true)),
                "append while a parse is already running must log TRACE with chunk bytes ({}) and already-running = true; saw {append_traces:?}",
                overlap_chunk.len()
            );
        });
        all_dumps.push(trace.snapshot_dump());
        trace.clear();

        // 4. Exercise selection copy, code copy button, context menu Copy / Copy Link / Copy Code, and link click.
        fixture
            .visual
            .write_to_clipboard(ClipboardItem::new_string(SECRET_CLIPBOARD.into()));
        fixture.shortcut("a");
        fixture.shortcut("c");

        let link0 = fixture.bounds("markdown-link-0").center();
        fixture.click_at(link0);
        fixture.right_click_at(link0);
        fixture.click_menu_item("Copy Link");

        let code0 = fixture.bounds("markdown-code-0");
        fixture
            .visual
            .simulate_mouse_move(code0.center(), None, Modifiers::default());
        fixture.settle();
        let copy_btn = fixture.bounds("markdown-code-copy-0").center();
        fixture.click_at(copy_btn);
        fixture.right_click_at(code0.center());
        fixture.click_menu_item("Copy Code");

        trace.with(|captured| {
            assert!(captured.entered.is_empty(), "all spans must be exited");
            assert!(
                captured.error_events().is_empty(),
                "normal Markdown operations must not log ERROR: {:?}",
                captured.error_events()
            );
        });
        all_dumps.push(trace.snapshot_dump());
        trace.clear();

        // 5. Relative link and anchor without .on_link -> refused with INFO line, no ERROR.
        let mut rel_app = cx.new_app();
        init_before_trace(&mut rel_app);
        let default_opened: StringLog = Rc::default();
        let default_cb = default_opened.clone();
        let rel_doc = format!("[Rel]({SECRET_REL_LINK}) and [Anc]({SECRET_ANCHOR})");
        let mut rel_fixture = LogFixture::open(&mut rel_app, move |window, cx| {
            Markdown::new(rel_doc.as_str(), window, cx).label("Relative links")
        });
        rel_fixture.visual.update(|_, cx| {
            yard_ui::set_link_opener(cx, move |url, _| {
                default_cb.borrow_mut().push(url.to_owned());
                Ok(())
            });
        });
        trace.clear();

        let rel_link = rel_fixture.bounds("markdown-link-0").center();
        let anc_link = rel_fixture.bounds("markdown-link-1").center();
        rel_fixture.click_at(rel_link);
        rel_fixture.click_at(anc_link);

        assert!(
            default_opened.borrow().is_empty(),
            "relative/anchor links without .on_link must not reach default opener"
        );
        trace.with(|captured| {
            assert!(captured.entered.is_empty());
            assert!(
                captured.error_events().is_empty(),
                "relative/anchor link refusal must not log ERROR: {:?}",
                captured.error_events()
            );
            let infos = captured.info_events();
            assert!(
                infos.len() >= 2,
                "each refused relative/anchor link without .on_link must emit an INFO line; saw {infos:#?}"
            );
        });
        all_dumps.push(trace.snapshot_dump());
    });

    // No diagnostic errors or warnings from markdown or rich_text.
    let diags = diagnostics();
    let md_diags: Vec<&DiagnosticEntry> = diags
        .iter()
        .filter(|entry| is_markdown_or_rich_text_target(&entry.target))
        .collect();
    assert!(
        md_diags.is_empty(),
        "Markdown operations and expected link refusals must emit no diagnostic logs: {md_diags:?}"
    );

    // No document text, URL, or clipboard content may appear in ANY trace or diagnostic line.
    let full_trace = all_dumps.join("\n");
    let full_diag = diags
        .iter()
        .map(|entry| format!("{} {} {}", entry.level, entry.target, entry.message))
        .collect::<Vec<_>>()
        .join("\n");
    let combined = format!("{full_trace}\n{full_diag}");
    for secret in [
        SECRET_HEADING,
        SECRET_PARA,
        SECRET_LIST,
        SECRET_QUOTE,
        SECRET_CODE,
        SECRET_LANG,
        SECRET_CELL,
        SECRET_LINK_LABEL,
        SECRET_LINK_HOST,
        SECRET_LINK_PATH,
        SECRET_LINK_URL,
        "topsecret42",
        SECRET_BARE_URL,
        "bare-secret.internal",
        SECRET_REF_ID,
        SECRET_REF_URL,
        "ref-secret.internal",
        SECRET_APPEND,
        SECRET_HTML_TAG,
        SECRET_COMMENT,
        SECRET_IMAGE_ALT,
        SECRET_IMAGE_URL,
        SECRET_REL_LINK,
        SECRET_ANCHOR,
        SECRET_CLIPBOARD,
    ] {
        assert!(
            !combined.contains(secret),
            "Markdown logs leaked sensitive content `{secret}`!\n--- trace ---\n{full_trace}\n--- diagnostics ---\n{full_diag}"
        );
    }
}

#[gpui::test]
fn append_reference_like_line_inside_code_block_reuses_earlier_blocks_and_logs_append(
    cx: &mut TestAppContext,
) {
    let _lock = lock_logging();
    let trace = Trace::default();
    clear_diagnostics();
    init_before_trace(cx);

    let prefix = (0..10)
        .map(|i| format!("Paragraph {i} referencing [k]."))
        .collect::<Vec<_>>()
        .join("\n\n");

    tracing::subscriber::with_default(tracing_subscriber::registry().with(trace.clone()), || {
        // 1. `[k]: v` appended inside an open fenced code block must NOT re-lay out earlier blocks,
        //    and its full background parse logs DEBUG reason `append` (never `reference-definition`).
        let fenced_doc = format!("{prefix}\n\n```text\nline1");
        let mut fixture = LogFixture::open(cx, move |window, cx| {
            Markdown::new(fenced_doc.as_str(), window, cx).label("Code ref check")
        });
        trace.clear();
        let before = fixture
            .markdown
            .read_with(&fixture.visual, |md, _| md.blocks_laid_out());

        let chunk = "\n[k]: https://example.com\n```";
        fixture.append(chunk);
        let after = fixture
            .markdown
            .read_with(&fixture.visual, |md, _| md.blocks_laid_out());
        let delta = after - before;
        assert!(
            delta <= 2,
            "`[k]: v` inside a fenced code block must not re-lay out earlier blocks (blocks_laid_out delta={delta})"
        );
        trace.with(|captured| {
            assert!(captured.entered.is_empty(), "all spans must be exited");
            let reasons = captured.debug_reasons_in_parse();
            assert!(
                reasons.iter().any(|r| r == "append"),
                "`[k]: v` inside a fenced code block must log DEBUG `append`: {reasons:?}"
            );
            assert!(
                !reasons.iter().any(|r| r == "reference-definition"),
                "`[k]: v` inside a fenced code block must not log legacy DEBUG `reference-definition`: {reasons:?}"
            );
            let groups = captured.parse_groups();
            assert!(!groups.is_empty(), "append must open a markdown-parse group");
            let blocks = parse_usize_field(&groups.last().unwrap().fields, &["blocks"])
                .expect("markdown-parse `blocks` field");
            assert!(
                blocks >= 11,
                "full background parse on append must parse all blocks (>= 11), got {blocks}"
            );
            let append_traces = captured.append_trace_records();
            assert!(
                append_traces.contains(&(chunk.len(), false)),
                "append must log TRACE with chunk bytes ({}) and already-running = false; saw {append_traces:?}",
                chunk.len()
            );
        });

        // 2. `[k]: v` appended inside an indented code block must NOT re-lay out earlier blocks,
        //    and its full background parse logs DEBUG reason `append`.
        let mut indent_app = cx.new_app();
        init_before_trace(&mut indent_app);
        let indent_doc = format!("{prefix}\n\n    line1");
        let mut indent_fixture = LogFixture::open(&mut indent_app, move |window, cx| {
            Markdown::new(indent_doc.as_str(), window, cx).label("Indented code ref check")
        });
        trace.clear();
        let before_indent = indent_fixture
            .markdown
            .read_with(&indent_fixture.visual, |md, _| md.blocks_laid_out());

        let indent_chunk = "\n    [k]: https://example.com\n";
        indent_fixture.append(indent_chunk);
        let after_indent = indent_fixture
            .markdown
            .read_with(&indent_fixture.visual, |md, _| md.blocks_laid_out());
        let indent_delta = after_indent - before_indent;
        assert!(
            indent_delta <= 2,
            "`[k]: v` inside an indented code block must not re-lay out earlier blocks (blocks_laid_out delta={indent_delta})"
        );
        trace.with(|captured| {
            let reasons = captured.debug_reasons_in_parse();
            assert!(
                reasons.iter().any(|r| r == "append"),
                "`[k]: v` inside an indented code block must log DEBUG `append`: {reasons:?}"
            );
            assert!(
                !reasons.iter().any(|r| r == "reference-definition"),
                "`[k]: v` inside an indented code block must not log legacy DEBUG `reference-definition`: {reasons:?}"
            );
            let append_traces = captured.append_trace_records();
            assert!(
                append_traces.contains(&(indent_chunk.len(), false)),
                "indented code append must log TRACE with chunk bytes ({}) and already-running = false; saw {append_traces:?}",
                indent_chunk.len()
            );
        });
    });
}

#[gpui::test]
fn clicking_code_copy_button_logs_via_click(cx: &mut TestAppContext) {
    let _lock = lock_logging();
    let trace = Trace::default();
    clear_diagnostics();
    init_before_trace(cx);

    tracing::subscriber::with_default(tracing_subscriber::registry().with(trace.clone()), || {
        let mut fixture = LogFixture::open(cx, |window, cx| {
            Markdown::new("```rust\nlet x = 1;\n```", window, cx).label("Copy log check")
        });
        let code0 = fixture.bounds("markdown-code-0");
        fixture
            .visual
            .simulate_mouse_move(code0.center(), None, Modifiers::default());
        fixture.settle();
        let copy_btn = fixture.bounds("markdown-code-copy-0").center();

        trace.clear();
        fixture.click_at(copy_btn);

        trace.with(|captured| {
            assert!(captured.entered.is_empty(), "all spans must be exited");
            let copy_spans: Vec<&TraceEntry> = captured
                .spans
                .values()
                .filter(|span| span.name == "rich-text-copy")
                .collect();
            assert!(
                !copy_spans.is_empty(),
                "clicking code copy button must open a `rich-text-copy` span: {captured:#?}"
            );
            let has_via_click = copy_spans.iter().any(|span| {
                span.fields.get("kind").map(|v| unquote(v)) == Some("code")
                    && span.fields.get("via").map(|v| unquote(v)) == Some("click")
            });
            assert!(
                has_via_click,
                "clicking code copy button must log `rich-text-copy` with kind = \"code\" and via = \"click\", saw {copy_spans:#?}"
            );
        });
    });
}

#[gpui::test]
fn append_emits_only_markdown_parse_group_inside_caller_span(cx: &mut TestAppContext) {
    let _lock = lock_logging();
    let trace = Trace::default();
    clear_diagnostics();
    init_before_trace(cx);

    tracing::subscriber::with_default(tracing_subscriber::registry().with(trace.clone()), || {
        let mut fixture = LogFixture::open(cx, |window, cx| {
            Markdown::new("Initial paragraph.", window, cx).label("Single append groups")
        });
        trace.clear();
        let p0 = fixture.parses_run();

        let caller = tracing::info_span!("append-caller");
        caller.in_scope(|| fixture.append_unparked(" appended text"));
        fixture.settle();
        assert_eq!(fixture.parses_run(), p0 + 1);

        trace.with(|captured| {
            assert!(captured.entered.is_empty(), "all spans must be exited");
            let caller_id = captured
                .spans
                .values()
                .find(|span| span.name == "append-caller")
                .map(|span| span.id)
                .expect("expected `append-caller` span");

            let md_groups = captured.markdown_info_groups();
            let names: Vec<&'static str> = md_groups.iter().map(|span| span.name).collect();
            assert_eq!(
                names,
                vec!["markdown-parse"],
                "a single append must emit exactly one `markdown-parse` group and no other markdown group; saw {md_groups:#?}"
            );
            let parse_group = &md_groups[0];
            assert_eq!(
                parse_group.parent,
                Some(caller_id),
                "`markdown-parse` must run directly inside the caller's span (`append-caller` #{caller_id}), saw parent {:?} in {md_groups:#?}",
                parse_group.parent
            );
        });
    });
}

#[gpui::test]
fn five_coalesced_append_parses_do_not_nest_groups(cx: &mut TestAppContext) {
    let _lock = lock_logging();
    let trace = Trace::default();
    clear_diagnostics();
    init_before_trace(cx);

    tracing::subscriber::with_default(tracing_subscriber::registry().with(trace.clone()), || {
        let mut fixture = LogFixture::open(cx, |window, cx| {
            Markdown::new("Start.", window, cx).label("Coalesced chain")
        });
        trace.clear();
        let p0 = fixture.parses_run();

        let caller = tracing::info_span!("coalesced-caller");
        caller.in_scope(|| fixture.append_unparked(" chunk-1"));
        for step in 2..=5 {
            fixture.drive_background_parse_without_swap(p0 + step - 2);
            assert_eq!(
                fixture.parses_run(),
                p0 + step - 2,
                "setup: background parse #{} must not swap in before late append",
                step - 1
            );
            caller.in_scope(|| fixture.append_unparked(&format!(" chunk-{step}")));
            while fixture.parses_run() < p0 + step - 1 {
                assert!(
                    fixture.tick_one(),
                    "expected parse #{} UI swap-in to land",
                    step - 1
                );
            }
        }
        fixture.settle();
        assert_eq!(
            fixture.parses_run(),
            p0 + 5,
            "expected exactly 5 chained coalesced parses to run"
        );

        trace.with(|captured| {
            assert!(captured.entered.is_empty(), "all spans must be exited");
            let caller_id = captured
                .spans
                .values()
                .find(|span| span.name == "coalesced-caller")
                .map(|span| span.id)
                .expect("expected `coalesced-caller` span");

            let md_groups = captured.markdown_info_groups();
            let md_ids: Vec<u64> = md_groups.iter().map(|span| span.id).collect();

            // Check nesting first so chained recursive groups are reported directly.
            for group in &md_groups {
                let ancestors = captured.ancestors(group.id);
                let nested_md: Vec<&'static str> = ancestors
                    .iter()
                    .filter(|id| md_ids.contains(id))
                    .filter_map(|id| captured.spans.get(id).map(|span| span.name))
                    .collect();
                assert!(
                    nested_md.is_empty(),
                    "coalesced parse group `{}` (#{}) must not nest inside other markdown groups: ancestors={nested_md:?}",
                    group.name,
                    group.id
                );
            }

            let names: Vec<&'static str> = md_groups.iter().map(|span| span.name).collect();
            assert_eq!(
                names,
                vec!["markdown-parse"; 5],
                "five coalesced parses must emit exactly five `markdown-parse` groups and no other markdown group; saw {names:?}"
            );
            for group in &md_groups {
                assert_eq!(
                    group.parent,
                    Some(caller_id),
                    "each coalesced `markdown-parse` (#{}) must run directly inside `coalesced-caller` (#{caller_id}), got parent {:?}",
                    group.id,
                    group.parent
                );
            }
        });
    });
}

#[gpui::test]
fn append_never_enters_a_lifecycle_group_after_its_work_has_run(cx: &mut TestAppContext) {
    let _lock = lock_logging();
    let trace = Trace::default();
    clear_diagnostics();
    init_before_trace(cx);

    tracing::subscriber::with_default(tracing_subscriber::registry().with(trace.clone()), || {
        let mut fixture = LogFixture::open(cx, |window, cx| {
            Markdown::new("Start.", window, cx).label("Post-work group check")
        });
        trace.clear();
        let p0 = fixture.parses_run();

        let caller = tracing::info_span!("post-work-caller");
        caller.in_scope(|| fixture.append_unparked(" first"));
        fixture.drive_background_parse_without_swap(p0);
        caller.in_scope(|| fixture.append_unparked(" second"));
        fixture.settle();
        assert_eq!(fixture.parses_run(), p0 + 2);

        trace.with(|captured| {
            assert!(captured.entered.is_empty(), "all spans must be exited");
            let md_groups = captured.markdown_info_groups();
            assert!(
                !md_groups.is_empty(),
                "expected markdown lifecycle groups during append"
            );

            let intervals_of = |span_id: u64| -> Vec<(usize, usize)> {
                let mut open = None;
                let mut intervals = Vec::new();
                for (idx, op) in captured.timeline.iter().enumerate() {
                    match *op {
                        TraceOp::Enter(id) if id == span_id => {
                            open = Some(idx);
                        }
                        TraceOp::Exit(id) if id == span_id => {
                            let start = open.take().expect("matching Enter before Exit");
                            intervals.push((start, idx));
                        }
                        _ => {}
                    }
                }
                assert!(open.is_none(), "unclosed span #{span_id}");
                intervals
            };

            for group in &md_groups {
                let intervals = intervals_of(group.id);
                assert!(
                    !intervals.is_empty(),
                    "markdown group `{}` (#{}) was created but never entered",
                    group.name,
                    group.id
                );

                // A parent group must enter BEFORE any child markdown group finishes.
                for child in &md_groups {
                    if child.id != group.id && captured.ancestors(child.id).contains(&group.id) {
                        let child_intervals = intervals_of(child.id);
                        if let Some(&(_, child_last_exit)) = child_intervals.last() {
                            assert!(
                                intervals[0].0 < child_last_exit,
                                "markdown group `{}` (#{}) was first entered at step {} AFTER its child `{}` (#{}) already exited at step {}",
                                group.name,
                                group.id,
                                intervals[0].0,
                                child.name,
                                child.id,
                                child_last_exit
                            );
                        }
                    }
                }

                // Every Enter..Exit interval must surround work, not an empty post-hoc entry.
                for &(start, end) in &intervals {
                    let has_work = captured.timeline[start + 1..end].iter().any(|op| match op {
                        TraceOp::Event { target, .. } => is_markdown_target(target),
                        TraceOp::Record { id, .. } => *id == group.id,
                        TraceOp::NewSpan(id) | TraceOp::Enter(id) => {
                            captured.ancestors(*id).contains(&group.id)
                        }
                        TraceOp::Exit(_) => false,
                    });
                    assert!(
                        has_work,
                        "markdown group `{}` (#{}) was entered at step {start}..{end} with no work inside it (entered after work ran)",
                        group.name,
                        group.id
                    );
                }

                // A `markdown-parse` group's DEBUG step and `blocks` record happen inside its
                // Enter..Exit interval, and it is never re-entered after that interval exits.
                if group.name == "markdown-parse" {
                    let debug_idx = captured.timeline.iter().position(|op| {
                        matches!(
                            op,
                            TraceOp::Event { target, level, entered, .. }
                                if is_markdown_target(target)
                                    && *level == Level::DEBUG
                                    && entered.contains(&group.id)
                        )
                    });
                    let blocks_record_idx = captured.timeline.iter().position(|op| {
                        matches!(
                            op,
                            TraceOp::Record { id, fields }
                                if *id == group.id && fields.contains_key("blocks")
                        )
                    });
                    let debug_idx = debug_idx.unwrap_or_else(|| {
                        panic!(
                            "`markdown-parse` (#{}) missing DEBUG event while entered",
                            group.id
                        )
                    });
                    let blocks_idx = blocks_record_idx.unwrap_or_else(|| {
                        panic!(
                            "`markdown-parse` (#{}) missing `blocks` field record",
                            group.id
                        )
                    });
                    let work_interval = intervals
                        .iter()
                        .copied()
                        .find(|&(start, end)| {
                            start < debug_idx
                                && debug_idx < end
                                && start < blocks_idx
                                && blocks_idx < end
                        })
                        .unwrap_or_else(|| {
                            panic!(
                                "`markdown-parse` (#{}) DEBUG ({debug_idx}) and `blocks` record ({blocks_idx}) must both occur while entered: intervals={intervals:?}",
                                group.id
                            )
                        });
                    assert!(
                        intervals.iter().all(|&(start, _)| start <= work_interval.1),
                        "`markdown-parse` (#{}) was re-entered after its work already finished at step {}: intervals={intervals:?}",
                        group.id,
                        work_interval.1
                    );
                }
            }
        });
    });
}
