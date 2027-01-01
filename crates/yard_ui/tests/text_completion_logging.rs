yard_log_capture::install_before_main!();

use futures::channel::oneshot;
use gpui::{
    AnyElement, App, AppContext, Context, Entity, EntityInputHandler, FocusHandle, Focusable,
    ForegroundExecutor, InteractiveElement, IntoElement, KeyUpEvent, Keystroke, ParentElement,
    Render, Styled, Task, TestAppContext, TestDispatcher, VisualTestContext, Window, div, px, size,
};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
    sync::Arc,
};
use tracing::Level;
use yard_log_capture::{DiagnosticRecord, Trace as RawTrace, TraceGroup, TraceLine};
use yard_ui::{
    CompletionItem, CompletionProvider, CompletionQuery, CompletionResult, TextArea, TextInput,
    bind_text_area_keys, bind_text_input_keys, v_flex,
};

type FieldMap = BTreeMap<String, String>;
type PendingRequest = (String, oneshot::Sender<Vec<CompletionItem>>);
type PendingSenderList = Rc<RefCell<Vec<PendingRequest>>>;
type ProviderFn = Rc<dyn Fn(&CompletionQuery, &mut App) -> CompletionResult>;
type CloseAction = Box<dyn FnOnce(&mut LogFixture)>;

#[cfg(target_os = "macos")]
const SELECT_ALL_KEY: &str = "cmd-a";
#[cfg(not(target_os = "macos"))]
const SELECT_ALL_KEY: &str = "ctrl-a";

#[derive(Clone, Debug)]
struct TraceEntry {
    #[allow(dead_code, reason = "printed via Debug on assertion failure")]
    name: String,
    #[allow(dead_code, reason = "printed via Debug on assertion failure")]
    target: String,
    level: Level,
    fields: FieldMap,
    parent: Option<u64>,
}

#[derive(Clone, Debug)]
struct StepRecord {
    level: Level,
    fields: FieldMap,
    in_completion_group: bool,
    group_trigger: Option<String>,
}

fn unquote(value: &str) -> &str {
    value.trim_matches(|c| c == '"' || c == '\'')
}

fn is_completion_target(target: &str) -> bool {
    target.contains("text_input") || target.contains("text_area") || target.contains("completion")
}

struct Trace<'a> {
    raw: &'a RawTrace,
    groups_start: Cell<usize>,
    lines_start: Cell<usize>,
    records_start: Cell<usize>,
}

impl<'a> Trace<'a> {
    fn new(raw: &'a RawTrace) -> Self {
        Self {
            raw,
            groups_start: Cell::new(raw.groups().len()),
            lines_start: Cell::new(raw.lines().len()),
            records_start: Cell::new(raw.records().len()),
        }
    }

    fn clear(&self) {
        self.groups_start.set(self.raw.groups().len());
        self.lines_start.set(self.raw.lines().len());
    }

    fn clear_diagnostics(&self) {
        self.records_start.set(self.raw.records().len());
    }

    fn all_groups(&self) -> Vec<TraceGroup> {
        self.raw.groups()
    }

    fn groups_since(&self) -> Vec<TraceGroup> {
        let all = self.raw.groups();
        let start = self.groups_start.get().min(all.len());
        all[start..].to_vec()
    }

    fn lines_since(&self) -> Vec<TraceLine> {
        let all = self.raw.lines();
        let start = self.lines_start.get().min(all.len());
        all[start..].to_vec()
    }

    fn diagnostics(&self) -> Vec<DiagnosticRecord> {
        let all = self.raw.records();
        let start = self.records_start.get().min(all.len());
        all[start..].to_vec()
    }

    fn completion_diagnostic_warns(&self) -> Vec<DiagnosticRecord> {
        self.diagnostics()
            .into_iter()
            .filter(|entry| entry.level == log::Level::Warn && is_completion_target(&entry.target))
            .collect()
    }

    fn completion_diagnostic_errors(&self) -> Vec<DiagnosticRecord> {
        self.diagnostics()
            .into_iter()
            .filter(|entry| entry.level == log::Level::Error && is_completion_target(&entry.target))
            .collect()
    }

    fn enclosing_completion_span(
        all_groups: &[TraceGroup],
        mut current: Option<u64>,
    ) -> Option<&TraceGroup> {
        while let Some(id) = current {
            let span = all_groups.iter().find(|group| group.id == id)?;
            if span.name == "text-completion" {
                return Some(span);
            }
            current = span.parent;
        }
        None
    }

    fn completion_groups(&self) -> Vec<TraceEntry> {
        self.groups_since()
            .into_iter()
            .filter(|span| span.name == "text-completion")
            .map(|span| TraceEntry {
                name: span.name,
                target: span.target,
                level: span.level,
                fields: span.fields,
                parent: span.parent,
            })
            .collect()
    }

    fn steps(&self, step_name: &str) -> Vec<StepRecord> {
        let all_groups = self.all_groups();
        let mut out = Vec::new();
        for span in self.groups_since() {
            if span.name == step_name {
                let group = Self::enclosing_completion_span(&all_groups, span.parent);
                out.push(StepRecord {
                    level: span.level,
                    fields: span.fields,
                    in_completion_group: group.is_some(),
                    group_trigger: group
                        .and_then(|g| g.fields.get("trigger"))
                        .map(|v| unquote(v).to_owned()),
                });
            }
        }
        for line in self.lines_since() {
            if unquote(&line.message) == step_name {
                let group = Self::enclosing_completion_span(&all_groups, line.group);
                out.push(StepRecord {
                    level: line.level,
                    fields: line.fields,
                    in_completion_group: group.is_some(),
                    group_trigger: group
                        .and_then(|g| g.fields.get("trigger"))
                        .map(|v| unquote(v).to_owned()),
                });
            }
        }
        out
    }

    fn trace_query_counts(&self) -> Vec<(usize, bool)> {
        let all_groups = self.all_groups();
        let mut out = Vec::new();
        for event in self.lines_since() {
            if event.level != Level::TRACE || !is_completion_target(&event.target) {
                continue;
            }
            let in_group = Self::enclosing_completion_span(&all_groups, event.group).is_some();
            if let Some(count) = event
                .fields
                .get("count")
                .or_else(|| event.fields.get("items"))
                .and_then(|v| unquote(v).parse::<usize>().ok())
            {
                out.push((count, in_group));
            }
        }
        out
    }

    fn stale_pending_debug_events(&self) -> Vec<TraceEntry> {
        self.lines_since()
            .into_iter()
            .filter(|event| {
                event.level == Level::DEBUG
                    && is_completion_target(&event.target)
                    && event.fields.contains_key("reason")
                    && unquote(&event.message) != "text-completion-close"
            })
            .map(|event| TraceEntry {
                name: event.message,
                target: event.target,
                level: event.level,
                fields: event.fields,
                parent: event.group,
            })
            .collect()
    }

    fn stale_pending_records(&self) -> Vec<(String, bool)> {
        let all_groups = self.all_groups();
        self.stale_pending_debug_events()
            .into_iter()
            .filter_map(|event| {
                let reason = unquote(event.fields.get("reason")?).to_owned();
                let in_group = Self::enclosing_completion_span(&all_groups, event.parent).is_some();
                Some((reason, in_group))
            })
            .collect()
    }

    fn completion_warns(&self) -> Vec<TraceEntry> {
        self.lines_since()
            .into_iter()
            .filter(|event| event.level == Level::WARN && is_completion_target(&event.target))
            .map(|event| TraceEntry {
                name: event.message,
                target: event.target,
                level: event.level,
                fields: event.fields,
                parent: event.group,
            })
            .collect()
    }

    fn completion_errors(&self) -> Vec<TraceEntry> {
        self.lines_since()
            .into_iter()
            .filter(|event| event.level == Level::ERROR && is_completion_target(&event.target))
            .map(|event| TraceEntry {
                name: event.message,
                target: event.target,
                level: event.level,
                fields: event.fields,
                parent: event.group,
            })
            .collect()
    }

    fn debug_dump(&self) -> String {
        format!("{:?}\n{:?}", self.groups_since(), self.lines_since())
    }

    fn span_names(&self, parent: Option<u64>) -> Vec<String> {
        let all_groups = self.all_groups();
        let mut names = Vec::new();
        let mut current = parent;
        while let Some(id) = current {
            let Some(span) = all_groups.iter().find(|group| group.id == id) else {
                break;
            };
            names.push(span.name.clone());
            current = span.parent;
        }
        names
    }
}

struct FnProvider {
    triggers: Vec<char>,
    handler: ProviderFn,
}

impl FnProvider {
    fn new(
        triggers: &[char],
        handler: impl Fn(&CompletionQuery, &mut App) -> CompletionResult + 'static,
    ) -> Rc<Self> {
        Rc::new(Self {
            triggers: triggers.to_vec(),
            handler: Rc::new(handler),
        })
    }
}

impl CompletionProvider for FnProvider {
    fn triggers(&self) -> &[char] {
        &self.triggers
    }

    fn complete(&self, query: &CompletionQuery, cx: &mut App) -> CompletionResult {
        (self.handler)(query, cx)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FieldKind {
    Input,
    Area,
}

impl FieldKind {
    const BOTH: [Self; 2] = [Self::Input, Self::Area];
}

#[derive(Clone)]
enum FieldEntity {
    Input(Entity<TextInput>),
    Area(Entity<TextArea>),
}

impl FieldEntity {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self {
            Self::Input(e) => e.focus_handle(cx),
            Self::Area(e) => e.focus_handle(cx),
        }
    }

    fn set_text(&self, text: &str, cx: &mut App) {
        match self {
            Self::Input(e) => e.update(cx, |i, cx| i.set_text(text, cx)),
            Self::Area(e) => e.update(cx, |a, cx| a.set_text(text, cx)),
        }
    }

    fn set_read_only(&self, read_only: bool, cx: &mut App) {
        match self {
            Self::Input(e) => e.update(cx, |i, cx| i.set_read_only(read_only, cx)),
            Self::Area(e) => e.update(cx, |a, cx| a.set_read_only(read_only, cx)),
        }
    }

    fn mark(&self, text: &str, window: &mut Window, cx: &mut App) {
        let end = text.encode_utf16().count();
        match self {
            Self::Input(e) => e.update(cx, |i, cx| {
                i.replace_and_mark_text_in_range(None, text, Some(end..end), window, cx);
            }),
            Self::Area(e) => e.update(cx, |a, cx| {
                a.replace_and_mark_text_in_range(None, text, Some(end..end), window, cx);
            }),
        }
    }

    fn commit(&self, text: &str, window: &mut Window, cx: &mut App) {
        match self {
            Self::Input(e) => e.update(cx, |i, cx| {
                i.replace_text_in_range(None, text, window, cx);
            }),
            Self::Area(e) => e.update(cx, |a, cx| {
                a.replace_text_in_range(None, text, window, cx);
            }),
        }
    }

    fn render_element(&self) -> AnyElement {
        match self {
            Self::Input(e) => e.clone().into_any_element(),
            Self::Area(e) => e.clone().into_any_element(),
        }
    }
}

struct LogHost {
    root: FocusHandle,
    field: FieldEntity,
    outside: FocusHandle,
    field_width: f32,
}

impl Render for LogHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .relative()
            .track_focus(&self.root)
            .p(px(16.))
            .child(
                div()
                    .w(px(self.field_width))
                    .child(self.field.render_element()),
            )
            .child(div().id("outside").track_focus(&self.outside).h(px(24.)))
            .child(yard_ui::render_menu_overlay(&self.root, window, cx))
    }
}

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

struct LogFixture {
    field: FieldEntity,
    outside: FocusHandle,
    visual: VisualTestContext,
}

impl LogFixture {
    fn open(
        cx: &mut TestAppContext,
        kind: FieldKind,
        provider: Rc<dyn CompletionProvider>,
        max_length: Option<usize>,
    ) -> Self {
        Self::open_sized(cx, kind, provider, max_length, 640., 320.)
    }

    fn open_sized(
        cx: &mut TestAppContext,
        kind: FieldKind,
        provider: Rc<dyn CompletionProvider>,
        max_length: Option<usize>,
        window_width: f32,
        field_width: f32,
    ) -> Self {
        cx.update(|cx| {
            yard_ui::init(cx);
            bind_text_input_keys(cx);
            bind_text_area_keys(cx);
        });
        let window = cx.open_window(size(px(window_width), px(480.)), move |window, cx| {
            let root = cx.focus_handle();
            let field = match kind {
                FieldKind::Input => FieldEntity::Input(cx.new(|cx| {
                    let mut input = TextInput::new(window, cx)
                        .label("Message")
                        .completions(provider);
                    if let Some(limit) = max_length {
                        input = input.max_length(limit);
                    }
                    input
                })),
                FieldKind::Area => FieldEntity::Area(cx.new(|cx| {
                    TextArea::new(window, cx)
                        .label("Message")
                        .rows(4)
                        .completions(provider)
                })),
            };
            LogHost {
                root,
                field,
                outside: cx.focus_handle().tab_stop(true),
                field_width,
            }
        });
        let (field, outside) = window
            .read_with(cx, |host, _| (host.field.clone(), host.outside.clone()))
            .unwrap();
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        visual.update(|window, cx| {
            window.activate_window();
            field.focus_handle(cx).focus(window, cx);
        });
        settle_scheduled(&mut visual);
        Self {
            field,
            outside,
            visual,
        }
    }

    fn focus_field(&mut self) {
        let field = self.field.clone();
        self.visual
            .update(|window, cx| field.focus_handle(cx).focus(window, cx));
        settle_scheduled(&mut self.visual);
    }

    fn focus_outside(&mut self) {
        let outside = self.outside.clone();
        self.visual.update(|window, cx| outside.focus(window, cx));
        settle_scheduled(&mut self.visual);
    }

    fn set_text(&mut self, text: &str) {
        let field = self.field.clone();
        self.visual.update(|_, cx| field.set_text(text, cx));
        settle_scheduled(&mut self.visual);
    }

    fn set_read_only(&mut self, read_only: bool) {
        let field = self.field.clone();
        self.visual
            .update(|_, cx| field.set_read_only(read_only, cx));
        settle_scheduled(&mut self.visual);
    }

    fn type_text(&mut self, text: &str) {
        self.visual.simulate_input(text);
        settle_scheduled(&mut self.visual);
    }

    fn key(&mut self, key: &str) {
        let os = self.visual.read(|cx| cx.platform_info().os);
        let keystroke = Keystroke::parse_with_os(key, os)
            .unwrap()
            .with_simulated_ime();
        self.visual
            .update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
        self.visual.simulate_event(KeyUpEvent { keystroke });
        settle_scheduled(&mut self.visual);
    }

    fn mark(&mut self, text: &str) {
        let field = self.field.clone();
        self.visual
            .update(|window, cx| field.mark(text, window, cx));
        settle_scheduled(&mut self.visual);
    }

    fn commit(&mut self, text: &str) {
        let field = self.field.clone();
        self.visual
            .update(|window, cx| field.commit(text, window, cx));
        settle_scheduled(&mut self.visual);
    }
}

/// Builds a `Task<Vec<CompletionItem>>` whose runnable is dropped without
/// running so `task.fallible().await` yields `None` deterministically.
fn failing_pending_task() -> Task<Vec<CompletionItem>> {
    let disposable = Arc::new(TestDispatcher::new(0));
    let executor = ForegroundExecutor::new(disposable.clone()).background_executor();
    let task = executor.spawn(async { Vec::new() });
    disposable.drain_tasks();
    task
}

#[gpui::test]
fn completion_logs_group_items_accept_all_close_reasons_query_trace_and_never_leaks_user_text(
    cx: &mut TestAppContext,
) {
    const SECRET_QUERY: &str = "secQueryZx9";
    const SECRET_ID_0: &str = "secIdZeroKm4";
    const SECRET_ID_1: &str = "secIdOneLm5";
    const SECRET_LABEL_0: &str = "secLabelZeroQp7";
    const SECRET_LABEL_1: &str = "secLabelOneRp8";
    const SECRET_DETAIL_0: &str = "secDetailZeroWn3";
    const SECRET_DETAIL_1: &str = "secDetailOneXn4";
    const SECRET_INSERT_0: &str = "@secInsertZeroBv8";
    const SECRET_INSERT_1: &str = "@secInsertOneCv9";

    yard_log_capture::capture_logs(|raw| {
        let trace = Trace::new(raw);
        for kind in FieldKind::BOTH {
            let provider = FnProvider::new(&['@', '#'], move |query, _| {
                if query.text.contains("nomatch") {
                    return CompletionResult::Ready(Vec::new());
                }
                let mut items = vec![
                    CompletionItem::new(SECRET_ID_0, SECRET_LABEL_0)
                        .detail(SECRET_DETAIL_0)
                        .insert(SECRET_INSERT_0),
                    CompletionItem::new(SECRET_ID_1, SECRET_LABEL_1)
                        .detail(SECRET_DETAIL_1)
                        .insert(SECRET_INSERT_1),
                ];
                if query.text == SECRET_QUERY {
                    items.truncate(1);
                }
                CompletionResult::Ready(items)
            });
            let mut app = cx.new_app();
            let mut f = LogFixture::open(&mut app, kind, provider, None);
            trace.clear();

            // 1. Open with '@', narrow query with SECRET_QUERY, select index 0, accept.
            f.type_text("@");
            let groups = trace.completion_groups();
            assert_eq!(
                groups.len(),
                1,
                "{kind:?}: opening '@' must open one text-completion group: {groups:?}"
            );
            assert_eq!(groups[0].level, Level::INFO);
            assert_eq!(
                groups[0].fields.get("trigger").map(|v| unquote(v)),
                Some("@"),
                "{kind:?}: text-completion group must carry trigger='@': {:?}",
                groups[0]
            );
            let items_steps = trace.steps("text-completion-items");
            assert!(
                items_steps.iter().any(|step| {
                    step.level == Level::DEBUG
                        && step.in_completion_group
                        && step.group_trigger.as_deref() == Some("@")
                        && step.fields.get("count").map(|v| unquote(v)) == Some("2")
                }),
                "{kind:?}: opening must log debug text-completion-items{{count=2}} inside group: {items_steps:?}"
            );

            // Narrow with SECRET_QUERY -> trace query line with count=1 and items step with count=1.
            f.type_text(SECRET_QUERY);
            let query_traces = trace.trace_query_counts();
            assert!(
                query_traces.iter().any(|&(count, _)| count == 1),
                "{kind:?}: query change must log trace line with count=1: {query_traces:?}"
            );
            let narrowed_items = trace.steps("text-completion-items");
            assert!(
                narrowed_items.iter().any(|step| {
                    step.level == Level::DEBUG
                        && step.in_completion_group
                        && step.fields.get("count").map(|v| unquote(v)) == Some("1")
                }),
                "{kind:?}: narrowed query must log debug text-completion-items{{count=1}}: {narrowed_items:?}"
            );

            // Accept index 0.
            f.key("enter");
            let accepts = trace.steps("text-completion-accept");
            assert_eq!(
                accepts.len(),
                1,
                "{kind:?}: enter must log one text-completion-accept: {accepts:?}"
            );
            assert_eq!(accepts[0].level, Level::DEBUG);
            assert!(accepts[0].in_completion_group);
            assert_eq!(
                accepts[0].fields.get("index").map(|v| unquote(v)),
                Some("0")
            );
            trace.clear();

            // 2. Open with '#', press down to index 1, accept -> trigger='#' and index=1.
            f.set_text("");
            trace.clear();
            f.type_text("#");
            f.key("down");
            f.key("enter");
            let hash_groups = trace.completion_groups();
            assert_eq!(
                hash_groups
                    .first()
                    .and_then(|g| g.fields.get("trigger"))
                    .map(|v| unquote(v)),
                Some("#"),
                "{kind:?}: '#' group must carry trigger='#'"
            );
            let accepts = trace.steps("text-completion-accept");
            assert_eq!(accepts.len(), 1);
            assert_eq!(
                accepts[0].fields.get("index").map(|v| unquote(v)),
                Some("1"),
                "{kind:?}: accepting second item must log index=1: {accepts:?}"
            );
            trace.clear();

            // 3. Verify every contract close reason emits debug text-completion-close{reason}
            // inside the text-completion group.
            let close_cases: [(&str, CloseAction); 7] = [
                ("escape", Box::new(|f| f.key("escape"))),
                ("left", Box::new(|f| f.key("left"))),
                ("blur", Box::new(|f| f.focus_outside())),
                ("empty", Box::new(|f| f.type_text("nomatch"))),
                ("whitespace", Box::new(|f| f.type_text(" "))),
                ("set-text", Box::new(|f| f.set_text("replaced"))),
                ("composition", Box::new(|f| f.mark("a"))),
            ];
            for (expected_reason, trigger_close) in close_cases {
                f.focus_field();
                f.set_text("");
                trace.clear();
                f.type_text("@");
                trigger_close(&mut f);
                let closes = trace.steps("text-completion-close");
                assert!(
                    closes.iter().any(|step| {
                        step.level == Level::DEBUG
                            && step.in_completion_group
                            && step.fields.get("reason").map(|v| unquote(v))
                                == Some(expected_reason)
                    }),
                    "{kind:?}: expected debug text-completion-close{{reason={expected_reason:?}}} inside group, got {closes:?}"
                );
                trace.clear();
            }

            assert!(
                trace.completion_errors().is_empty(),
                "{kind:?}: valid completion flow must not log ERROR: {:?}",
                trace.completion_errors()
            );
        }

        assert!(
            trace.completion_diagnostic_errors().is_empty(),
            "valid completion flow must not emit diagnostic ERROR: {:?}",
            trace.completion_diagnostic_errors()
        );

        trace.raw.assert_absent(
            &[
                SECRET_QUERY,
                SECRET_ID_0,
                SECRET_ID_1,
                SECRET_LABEL_0,
                SECRET_LABEL_1,
                SECRET_DETAIL_0,
                SECRET_DETAIL_1,
                SECRET_INSERT_0,
                SECRET_INSERT_1,
            ],
            "completion flow",
        );
    });
}

#[gpui::test]
fn stale_pending_result_logs_debug_reason_and_failing_pending_task_logs_warn(
    cx: &mut TestAppContext,
) {
    yard_log_capture::capture_logs(|raw| {
        let trace = Trace::new(raw);
        // 1. Stale Pending result dropped logs at DEBUG with a reason field.
        {
            let senders: PendingSenderList = Rc::default();
            let senders_for_provider = senders.clone();
            let provider = FnProvider::new(&['@'], move |query, cx| {
                let (tx, rx) = oneshot::channel();
                senders_for_provider
                    .borrow_mut()
                    .push((query.text.clone(), tx));
                CompletionResult::Pending(
                    cx.background_executor()
                        .spawn(async move { rx.await.unwrap_or_default() }),
                )
            });
            let mut app = cx.new_app();
            let mut f = LogFixture::open(&mut app, FieldKind::Area, provider, None);
            trace.clear();

            f.type_text("@a");
            assert_eq!(senders.borrow().len(), 2);
            let (query_empty, tx_empty) = senders.borrow_mut().remove(0);
            assert_eq!(query_empty, "");
            let (query_first, tx_first) = senders.borrow_mut().remove(0);
            assert_eq!(query_first, "a");
            let _ = tx_empty.send(vec![CompletionItem::new("stale-empty", "StaleEmpty")]);
            settle_scheduled(&mut f.visual);
            assert!(
                f.visual.debug_bounds("yard-completion-list").is_none(),
                "stale empty-query Pending result must be dropped"
            );
            // Supersede with a newer query, then close before second resolves.
            f.type_text("b");
            assert_eq!(senders.borrow().len(), 1);
            let (query_second, tx_second) = senders.borrow_mut().remove(0);
            assert_eq!(query_second, "ab");
            let _ = tx_first.send(vec![CompletionItem::new("old", "Old")]);
            f.key("escape");
            let _ = tx_second.send(vec![CompletionItem::new("late", "Late")]);
            settle_scheduled(&mut f.visual);

            let stale = trace.stale_pending_debug_events();
            assert!(
                !stale.is_empty(),
                "dropped stale Pending result must log at DEBUG with a reason field; trace:\n{}",
                trace.debug_dump()
            );
            assert!(
                trace.completion_errors().is_empty(),
                "stale Pending drop must not log ERROR: {:?}",
                trace.completion_errors()
            );
        }

        // 2. A failing Pending task returns no items and logs a WARN (never ERROR).
        trace.clear();
        trace.clear_diagnostics();
        {
            let provider = FnProvider::new(&['@'], |_, _| {
                CompletionResult::Pending(failing_pending_task())
            });
            let mut app = cx.new_app();
            let mut f = LogFixture::open(&mut app, FieldKind::Input, provider, None);
            trace.clear();
            trace.clear_diagnostics();

            f.type_text("@a");
            assert!(
                f.visual.debug_bounds("yard-completion-list").is_none(),
                "failing Pending task must return no items and keep list closed"
            );
            assert!(
                !trace.completion_warns().is_empty(),
                "failing Pending task must log a trace WARN; trace:\n{}",
                trace.debug_dump()
            );
            assert!(
                !trace.completion_diagnostic_warns().is_empty(),
                "failing Pending task must log a diagnostic WARN; diagnostics: {:?}",
                trace.diagnostics()
            );
            assert!(
                trace.completion_errors().is_empty(),
                "failing Pending task must log WARN, not ERROR: {:?}",
                trace.completion_errors()
            );
        }

        assert!(
            trace.completion_diagnostic_errors().is_empty(),
            "failing Pending task must not log diagnostic ERROR: {:?}",
            trace.completion_diagnostic_errors()
        );
    });
}

#[gpui::test]
fn text_input_max_length_refusal_logs_one_diagnostic_warn_per_field_and_never_leaks(
    cx: &mut TestAppContext,
) {
    const SECRET_INSERT: &str = "@secTooLongInsert7k";

    yard_log_capture::capture_logs(|raw| {
        let trace = Trace::new(raw);
        let make_provider = || {
            FnProvider::new(&['@'], |_, _| {
                CompletionResult::Ready(vec![
                    CompletionItem::new("too-long", "TooLong").insert(SECRET_INSERT),
                ])
            })
        };

        // Field A: first refusal emits 1 diagnostic WARN and 1 trace WARN.
        let mut app_a = cx.new_app();
        let mut field_a = LogFixture::open(&mut app_a, FieldKind::Input, make_provider(), Some(5));
        trace.clear();
        trace.clear_diagnostics();

        field_a.type_text("@t");
        field_a.key("enter");
        assert_eq!(
            trace.completion_diagnostic_warns().len(),
            1,
            "first max_length refusal on field A must emit one diagnostic WARN: {:?}",
            trace.completion_diagnostic_warns()
        );
        assert_eq!(
            trace.completion_warns().len(),
            1,
            "first max_length refusal on field A must emit one trace WARN: {:?}",
            trace.completion_warns()
        );

        // Second refusal on the same field A: still 1 diagnostic WARN, trace WARN becomes 2.
        field_a.set_text("");
        field_a.type_text("@t");
        field_a.key("enter");
        assert_eq!(
            trace.completion_diagnostic_warns().len(),
            1,
            "repeated max_length refusals on the same field must keep one diagnostic WARN"
        );
        assert_eq!(
            trace.completion_warns().len(),
            2,
            "repeated max_length refusal must still log in the lifecycle trace"
        );

        // Second independent field B gets its own diagnostic WARN (total 2).
        let mut app_b = cx.new_app();
        let mut field_b = LogFixture::open(&mut app_b, FieldKind::Input, make_provider(), Some(5));
        field_b.type_text("@t");
        field_b.key("enter");
        assert_eq!(
            trace.completion_diagnostic_warns().len(),
            2,
            "second independent TextInput must emit its own diagnostic WARN"
        );
        assert_eq!(trace.completion_warns().len(), 3);
        assert!(trace.completion_errors().is_empty());
        assert!(trace.completion_diagnostic_errors().is_empty());

        trace
            .raw
            .assert_absent(&[SECRET_INSERT], "max_length refusal");
    });
}

// Detached completion groups and stale pending drop reasons.

// text-completion group has no parent span (not a child of text-area-edit).
#[gpui::test]
fn text_completion_group_has_no_parent_span(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|raw| {
        let trace = Trace::new(raw);
        for kind in FieldKind::BOTH {
            let provider = FnProvider::new(&['@'], |_, _| {
                CompletionResult::Ready(vec![
                    CompletionItem::new("ada", "Ada").insert("@ada"),
                    CompletionItem::new("alan", "Alan").insert("@alan"),
                ])
            });
            let mut app = cx.new_app();
            let mut f = LogFixture::open_sized(&mut app, kind, provider, None, 3600., 3200.);
            trace.clear();

            f.type_text("@");
            let groups = trace.completion_groups();
            assert_eq!(
                groups.len(),
                1,
                "{kind:?}: expected one text-completion group, got {groups:?}"
            );
            assert!(
                groups[0].parent.is_none(),
                "{kind:?}: text-completion group must have no parent span, got parents {:?} ({:?})",
                trace.span_names(groups[0].parent),
                groups[0]
            );
        }
    });
}

// Stale Pending result dropped on blur or close logs that reason, not "query".
#[gpui::test]
fn stale_pending_dropped_on_blur_or_close_logs_that_reason_not_query(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|raw| {
        let trace = Trace::new(raw);
        for kind in FieldKind::BOTH {
            let senders: PendingSenderList = Rc::default();
            let senders_for_provider = senders.clone();
            let provider = FnProvider::new(&['@'], move |query, cx| {
                let (tx, rx) = oneshot::channel();
                senders_for_provider
                    .borrow_mut()
                    .push((query.text.clone(), tx));
                CompletionResult::Pending(
                    cx.background_executor()
                        .spawn(async move { rx.await.unwrap_or_default() }),
                )
            });
            let mut app = cx.new_app();
            let mut f = LogFixture::open(&mut app, kind, provider, None);

            // 1. Blur while Pending is in flight -> reason="blur", never "query".
            senders.borrow_mut().clear();
            f.type_text("@");
            assert_eq!(senders.borrow().len(), 1);
            let (_, tx_blur) = senders.borrow_mut().remove(0);
            trace.clear();
            f.focus_outside();
            let _ = tx_blur.send(vec![CompletionItem::new("ada", "Ada")]);
            settle_scheduled(&mut f.visual);
            let blur_events = trace.stale_pending_debug_events();
            let blur_reasons: Vec<_> = blur_events
                .iter()
                .filter_map(|e| e.fields.get("reason").map(|v| unquote(v)))
                .collect();
            assert!(
                blur_reasons.contains(&"blur") && !blur_reasons.contains(&"query"),
                "{kind:?}: blur while pending must log reason=\"blur\" (not \"query\"), got {blur_reasons:?}"
            );

            // 2. Escape close while Pending is in flight -> reason="escape", never "query".
            f.focus_field();
            f.set_text("");
            senders.borrow_mut().clear();
            f.type_text("@");
            assert_eq!(senders.borrow().len(), 1);
            let (_, tx_esc) = senders.borrow_mut().remove(0);
            trace.clear();
            f.key("escape");
            let _ = tx_esc.send(vec![CompletionItem::new("ada", "Ada")]);
            settle_scheduled(&mut f.visual);
            let esc_events = trace.stale_pending_debug_events();
            let esc_reasons: Vec<_> = esc_events
                .iter()
                .filter_map(|e| e.fields.get("reason").map(|v| unquote(v)))
                .collect();
            assert!(
                esc_reasons.contains(&"escape") && !esc_reasons.contains(&"query"),
                "{kind:?}: escape while pending must log reason=\"escape\" (not \"query\"), got {esc_reasons:?}"
            );

            // 3. set_text close while Pending is in flight -> reason="set-text", never "query".
            f.set_text("");
            senders.borrow_mut().clear();
            f.type_text("@");
            assert_eq!(senders.borrow().len(), 1);
            let (_, tx_set) = senders.borrow_mut().remove(0);
            trace.clear();
            f.set_text("other");
            let _ = tx_set.send(vec![CompletionItem::new("ada", "Ada")]);
            settle_scheduled(&mut f.visual);
            let set_events = trace.stale_pending_debug_events();
            let set_reasons: Vec<_> = set_events
                .iter()
                .filter_map(|e| e.fields.get("reason").map(|v| unquote(v)))
                .collect();
            assert!(
                set_reasons.contains(&"set-text") && !set_reasons.contains(&"query"),
                "{kind:?}: set_text while pending must log reason=\"set-text\" (not \"query\"), got {set_reasons:?}"
            );

            // 4. set_read_only(true) while Pending is in flight -> logged with close/blur reason, never "query".
            f.set_text("");
            senders.borrow_mut().clear();
            f.type_text("@");
            assert_eq!(senders.borrow().len(), 1);
            let (_, tx_ro) = senders.borrow_mut().remove(0);
            trace.clear();
            f.set_read_only(true);
            let _ = tx_ro.send(vec![CompletionItem::new("ada", "Ada")]);
            settle_scheduled(&mut f.visual);
            let ro_events = trace.stale_pending_debug_events();
            let ro_reasons: Vec<_> = ro_events
                .iter()
                .filter_map(|e| e.fields.get("reason").map(|v| unquote(v)))
                .collect();
            assert!(
                !ro_reasons.is_empty() && !ro_reasons.contains(&"query"),
                "{kind:?}: set_read_only(true) while pending must drop with close/blur reason (not \"query\"), got {ro_reasons:?}"
            );
        }

        // 5. Select all while Pending is in flight -> logged with non-"query" reason on both fields.
        for kind in FieldKind::BOTH {
            let senders: PendingSenderList = Rc::default();
            let senders_for_provider = senders.clone();
            let provider = FnProvider::new(&['@'], move |query, cx| {
                let (tx, rx) = oneshot::channel();
                senders_for_provider
                    .borrow_mut()
                    .push((query.text.clone(), tx));
                CompletionResult::Pending(
                    cx.background_executor()
                        .spawn(async move { rx.await.unwrap_or_default() }),
                )
            });
            let mut app = cx.new_app();
            let mut f = LogFixture::open(&mut app, kind, provider, None);

            senders.borrow_mut().clear();
            f.type_text("@");
            assert_eq!(senders.borrow().len(), 1);
            let (_, tx_sel) = senders.borrow_mut().remove(0);
            trace.clear();
            f.key(SELECT_ALL_KEY);
            let _ = tx_sel.send(vec![CompletionItem::new("ada", "Ada")]);
            settle_scheduled(&mut f.visual);
            let sel_events = trace.stale_pending_debug_events();
            let sel_reasons: Vec<_> = sel_events
                .iter()
                .filter_map(|e| e.fields.get("reason").map(|v| unquote(v)))
                .collect();
            assert!(
                !sel_reasons.is_empty() && !sel_reasons.contains(&"query"),
                "{kind:?}: select all while pending must drop with non-\"query\" reason, got {sel_reasons:?}"
            );
        }
    });
}

// shift-escape does not close an open list or cancel an in-flight Pending request.
#[gpui::test]
fn shift_escape_does_not_close_open_list_or_cancel_pending_request(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|raw| {
        let trace = Trace::new(raw);
        for kind in FieldKind::BOTH {
            // 1. Open Ready list stays open on shift-escape.
            {
                let provider = FnProvider::new(&['@'], |_, _| {
                    CompletionResult::Ready(vec![
                        CompletionItem::new("ada", "Ada").insert("@ada"),
                        CompletionItem::new("alan", "Alan").insert("@alan"),
                    ])
                });
                let mut app = cx.new_app();
                let mut f = LogFixture::open(&mut app, kind, provider, None);
                f.type_text("@");
                assert!(
                    f.visual.debug_bounds("yard-completion-list").is_some(),
                    "{kind:?}: list open before shift-escape"
                );
                trace.clear();

                f.key("shift-escape");
                assert!(
                    f.visual.debug_bounds("yard-completion-list").is_some(),
                    "{kind:?}: shift-escape must not close open completion list"
                );
                assert!(
                    trace.steps("text-completion-close").is_empty(),
                    "{kind:?}: shift-escape must not log text-completion-close: {:?}",
                    trace.steps("text-completion-close")
                );
            }

            // 2. Pending request in flight (list not open yet) is not dismissed by shift-escape.
            {
                let senders: PendingSenderList = Rc::default();
                let senders_for_provider = senders.clone();
                let provider = FnProvider::new(&['@'], move |query, cx| {
                    let (tx, rx) = oneshot::channel();
                    senders_for_provider
                        .borrow_mut()
                        .push((query.text.clone(), tx));
                    CompletionResult::Pending(
                        cx.background_executor()
                            .spawn(async move { rx.await.unwrap_or_default() }),
                    )
                });
                let mut app = cx.new_app();
                let mut f = LogFixture::open(&mut app, kind, provider, None);
                f.type_text("@");
                assert_eq!(senders.borrow().len(), 1);
                let (_, tx) = senders.borrow_mut().remove(0);
                assert!(f.visual.debug_bounds("yard-completion-list").is_none());
                trace.clear();

                f.key("shift-escape");
                assert!(
                    trace.stale_pending_debug_events().is_empty(),
                    "{kind:?}: shift-escape must not cancel in-flight pending request: {:?}",
                    trace.stale_pending_debug_events()
                );
                assert!(
                    tx.send(vec![CompletionItem::new("ada", "Ada").insert("@ada")])
                        .is_ok(),
                    "{kind:?}: shift-escape must not drop pending task receiver"
                );
                settle_scheduled(&mut f.visual);
                assert!(
                    f.visual.debug_bounds("yard-completion-list").is_some(),
                    "{kind:?}: pending completion must still open after shift-escape"
                );
            }
        }
    });
}

struct RemovableLogHost {
    root: FocusHandle,
    field: Option<FieldEntity>,
    show_field: bool,
}

impl Render for RemovableLogHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .relative()
            .track_focus(&self.root)
            .p(px(16.))
            .children(
                self.show_field
                    .then(|| {
                        self.field
                            .as_ref()
                            .map(|field| div().w(px(320.)).child(field.render_element()))
                    })
                    .flatten(),
            )
            .child(yard_ui::render_menu_overlay(&self.root, window, cx))
    }
}

// Removing or dropping the field while the list is open closes the completion group in the log.
#[gpui::test]
fn removing_or_dropping_field_while_list_open_closes_completion_group(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|raw| {
        let trace = Trace::new(raw);
        for kind in FieldKind::BOTH {
            for drop_entity in [false, true] {
                let provider = FnProvider::new(&['@'], |_, _| {
                    CompletionResult::Ready(vec![
                        CompletionItem::new("ada", "Ada").insert("@ada"),
                        CompletionItem::new("alan", "Alan").insert("@alan"),
                    ])
                });
                let mut app = cx.new_app();
                app.update(|cx| {
                    yard_ui::init(cx);
                    bind_text_input_keys(cx);
                    bind_text_area_keys(cx);
                });
                let window = app.open_window(size(px(640.), px(480.)), move |window, cx| {
                    let root = cx.focus_handle();
                    let field = match kind {
                        FieldKind::Input => FieldEntity::Input(cx.new(|cx| {
                            TextInput::new(window, cx)
                                .label("Message")
                                .completions(provider)
                        })),
                        FieldKind::Area => FieldEntity::Area(cx.new(|cx| {
                            TextArea::new(window, cx)
                                .label("Message")
                                .rows(3)
                                .completions(provider)
                        })),
                    };
                    RemovableLogHost {
                        root,
                        field: Some(field),
                        show_field: true,
                    }
                });
                let host = window.entity(&app).unwrap();
                let mut visual = VisualTestContext::from_window(window.into(), &app);
                visual.update(|window, cx| {
                    window.activate_window();
                    let focus = host
                        .read(cx)
                        .field
                        .as_ref()
                        .expect("field present")
                        .focus_handle(cx);
                    focus.focus(window, cx);
                });
                settle_scheduled(&mut visual);
                trace.clear();

                visual.simulate_input("@");
                settle_scheduled(&mut visual);
                assert!(
                    visual.debug_bounds("yard-completion-list").is_some(),
                    "{kind:?} drop_entity={drop_entity}: list open before removal"
                );
                assert_eq!(trace.completion_groups().len(), 1);

                host.update(&mut visual, |host, cx| {
                    if drop_entity {
                        host.field = None;
                    } else {
                        host.show_field = false;
                    }
                    cx.notify();
                });
                settle_scheduled(&mut visual);

                assert!(
                    visual.debug_bounds("yard-completion-list").is_none(),
                    "{kind:?} drop_entity={drop_entity}: list surface must be gone after removal"
                );
                let closes = trace.steps("text-completion-close");
                assert!(
                    closes
                        .iter()
                        .any(|step| step.level == Level::DEBUG && step.in_completion_group),
                    "{kind:?} drop_entity={drop_entity}: removing field while list open must close text-completion group in log, got closes={closes:?}"
                );
            }
        }
    });
}

// Query length limit, empty ready results, trigger removal, and cancellation.

// Typing the 257th query character closes the list with reason "long".
#[gpui::test]
fn query_exceeding_256_chars_closes_with_long_reason(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|raw| {
        let trace = Trace::new(raw);
        for kind in FieldKind::BOTH {
            let provider = FnProvider::new(&['@'], |_, _| {
                CompletionResult::Ready(vec![CompletionItem::new("ada", "Ada").insert("@ada")])
            });
            let mut app = cx.new_app();
            let mut f = LogFixture::open_sized(&mut app, kind, provider, None, 3600., 3200.);
            trace.clear();

            f.type_text("@");
            f.commit(&"a".repeat(255));
            f.type_text("z");
            assert!(
                f.visual.debug_bounds("yard-completion-list").is_some(),
                "{kind:?}: 256-char query must still keep list open"
            );
            assert!(
                trace.steps("text-completion-close").is_empty(),
                "{kind:?}: 256-char query must not close list"
            );

            // Typing the 257th character closes the group with reason="long".
            f.type_text("x");
            assert!(
                f.visual.debug_bounds("yard-completion-list").is_none(),
                "{kind:?}: 257th query char must close list"
            );
            let closes = trace.steps("text-completion-close");
            assert!(
                closes.iter().any(|step| {
                    step.level == Level::DEBUG
                        && step.in_completion_group
                        && step.fields.get("reason").map(|v| unquote(v)) == Some("long")
                }),
                "{kind:?}: 257th query char must log debug text-completion-close{{reason=\"long\"}} inside group, got {closes:?}"
            );

            // A space and a new '@' open a fresh group.
            trace.clear();
            f.type_text(" @");
            assert!(
                f.visual.debug_bounds("yard-completion-list").is_some(),
                "{kind:?}: space and new '@' must reopen list"
            );
            assert_eq!(trace.completion_groups().len(), 1);
            assert!(trace.completion_errors().is_empty());
        }
    });
}

// With a Ready(vec![]) provider, typing '@', 'a', 'b' asks 3 times and logs 3 query trace lines.
#[gpui::test]
fn empty_ready_provider_logs_exactly_three_query_trace_lines_for_three_edits(
    cx: &mut TestAppContext,
) {
    yard_log_capture::capture_logs(|raw| {
        let trace = Trace::new(raw);
        for kind in FieldKind::BOTH {
            let calls = Rc::new(Cell::new(0usize));
            let calls_for_provider = calls.clone();
            let provider = FnProvider::new(&['@'], move |_, _| {
                calls_for_provider.set(calls_for_provider.get() + 1);
                CompletionResult::Ready(Vec::new())
            });
            let mut app = cx.new_app();
            let mut f = LogFixture::open_sized(&mut app, kind, provider, None, 3600., 3200.);
            trace.clear();
            calls.set(0);

            f.type_text("@");
            f.type_text("a");
            f.type_text("b");

            assert_eq!(
                calls.get(),
                3,
                "{kind:?}: Ready(vec![]) provider must be called 3 times for '@', 'a', 'b', got {}",
                calls.get()
            );
            let query_traces = trace.trace_query_counts();
            assert_eq!(
                query_traces.len(),
                3,
                "{kind:?}: expected exactly 3 query trace lines for '@', 'a', 'b', got {query_traces:?}"
            );
            assert!(
                query_traces.iter().all(|&(count, _)| count == 0),
                "{kind:?}: empty Ready results must log count=0 on every query trace: {query_traces:?}"
            );
        }
    });
}

// "hi @a" + left past trigger closes with "left"; backspace of trigger closes with a
// reason that is not "whitespace".
#[gpui::test]
fn left_past_trigger_closes_with_left_and_backspace_of_trigger_is_not_whitespace(
    cx: &mut TestAppContext,
) {
    yard_log_capture::capture_logs(|raw| {
        let trace = Trace::new(raw);
        for kind in FieldKind::BOTH {
            let provider = FnProvider::new(&['@'], |_, _| {
                CompletionResult::Ready(vec![CompletionItem::new("ada", "Ada").insert("@ada")])
            });
            let mut app = cx.new_app();
            let mut f = LogFixture::open(&mut app, kind, provider, None);

            // 1. "hi @a" + left past trigger closes with reason="left" (even though ' ' precedes '@').
            trace.clear();
            f.type_text("hi @a");
            assert!(f.visual.debug_bounds("yard-completion-list").is_some());
            f.key("left");
            assert!(
                f.visual.debug_bounds("yard-completion-list").is_some(),
                "{kind:?}: first left stays inside query after '@'"
            );
            f.key("left");
            assert!(f.visual.debug_bounds("yard-completion-list").is_none());
            let left_closes = trace.steps("text-completion-close");
            assert!(
                left_closes.iter().any(|step| {
                    step.level == Level::DEBUG
                        && step.in_completion_group
                        && step.fields.get("reason").map(|v| unquote(v)) == Some("left")
                }),
                "{kind:?}: \"hi @a\" + left past trigger must close with reason=\"left\", got {left_closes:?}"
            );

            // 2. Backspace of trigger after whitespace ("hi @" + backspace) closes and reason != "whitespace".
            f.set_text("");
            trace.clear();
            f.type_text("hi @");
            assert!(f.visual.debug_bounds("yard-completion-list").is_some());
            f.key("backspace");
            assert!(f.visual.debug_bounds("yard-completion-list").is_none());
            let bs_after_space = trace.steps("text-completion-close");
            assert!(
                bs_after_space
                    .iter()
                    .any(|step| step.level == Level::DEBUG && step.in_completion_group),
                "{kind:?}: backspace of trigger in \"hi @\" must log debug text-completion-close inside group, got {bs_after_space:?}"
            );
            assert!(
                bs_after_space
                    .iter()
                    .all(|step| step.fields.get("reason").map(|v| unquote(v)) != Some("whitespace")),
                "{kind:?}: backspace of trigger in \"hi @\" must NOT close with reason=\"whitespace\", got {bs_after_space:?}"
            );

            // 3. Backspace of trigger at start ("@" + backspace) also closes with reason != "whitespace".
            f.set_text("");
            trace.clear();
            f.type_text("@");
            assert!(f.visual.debug_bounds("yard-completion-list").is_some());
            f.key("backspace");
            assert!(f.visual.debug_bounds("yard-completion-list").is_none());
            let bs_start = trace.steps("text-completion-close");
            assert!(
                bs_start
                    .iter()
                    .any(|step| step.level == Level::DEBUG && step.in_completion_group),
                "{kind:?}: backspace of trigger at start must log debug text-completion-close inside group, got {bs_start:?}"
            );
            assert!(
                bs_start
                    .iter()
                    .all(|step| step.fields.get("reason").map(|v| unquote(v)) != Some("whitespace")),
                "{kind:?}: backspace of trigger at start must NOT close with reason=\"whitespace\", got {bs_start:?}"
            );
        }
    });
}

// set_read_only(true) closes with reason="read-only" in both fields.
#[gpui::test]
fn set_read_only_closes_with_read_only_reason_in_both_fields(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|raw| {
        let trace = Trace::new(raw);
        for kind in FieldKind::BOTH {
            let provider = FnProvider::new(&['@'], |_, _| {
                CompletionResult::Ready(vec![CompletionItem::new("ada", "Ada").insert("@ada")])
            });
            let mut app = cx.new_app();
            let mut f = LogFixture::open_sized(&mut app, kind, provider, None, 3600., 3200.);
            trace.clear();

            f.type_text("@a");
            assert!(f.visual.debug_bounds("yard-completion-list").is_some());

            f.set_read_only(true);
            assert!(f.visual.debug_bounds("yard-completion-list").is_none());
            let closes = trace.steps("text-completion-close");
            assert!(
                closes.iter().any(|step| {
                    step.level == Level::DEBUG
                        && step.in_completion_group
                        && step.fields.get("reason").map(|v| unquote(v)) == Some("read-only")
                }),
                "{kind:?}: set_read_only(true) must log debug text-completion-close{{reason=\"read-only\"}} inside group, got {closes:?}"
            );
        }
    });
}

// A Pending refresh cancelled while a list is open logs its stale drop inside the
// text-completion group with the right reason (query, closed, blur).
#[gpui::test]
fn pending_refresh_cancelled_while_list_open_logs_stale_drop_inside_group(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|raw| {
        let trace = Trace::new(raw);
        for kind in FieldKind::BOTH {
            let senders: PendingSenderList = Rc::default();
            let senders_for_provider = senders.clone();
            let provider = FnProvider::new(&['@'], move |query, cx| {
                if query.text.is_empty() {
                    return CompletionResult::Ready(vec![
                        CompletionItem::new("ada", "Ada").insert("@ada"),
                        CompletionItem::new("alan", "Alan").insert("@alan"),
                    ]);
                }
                let (tx, rx) = oneshot::channel();
                senders_for_provider
                    .borrow_mut()
                    .push((query.text.clone(), tx));
                CompletionResult::Pending(
                    cx.background_executor()
                        .spawn(async move { rx.await.unwrap_or_default() }),
                )
            });
            let mut app = cx.new_app();
            let mut f = LogFixture::open(&mut app, kind, provider, None);

            // 1. Cancelled by newer query while list is open -> inside group, reason="query".
            senders.borrow_mut().clear();
            trace.clear();
            f.type_text("@");
            assert!(f.visual.debug_bounds("yard-completion-list").is_some());
            f.type_text("a");
            assert_eq!(senders.borrow().len(), 1);
            let (_, tx_a) = senders.borrow_mut().remove(0);
            assert!(f.visual.debug_bounds("yard-completion-list").is_some());

            f.type_text("b");
            assert_eq!(senders.borrow().len(), 1);
            let (_, _tx_ab) = senders.borrow_mut().remove(0);
            let _ = tx_a.send(vec![CompletionItem::new("stale", "Stale")]);
            settle_scheduled(&mut f.visual);
            let query_drops = trace.stale_pending_records();
            assert!(
                query_drops
                    .iter()
                    .any(|(reason, in_group)| reason == "query" && *in_group),
                "{kind:?}: Pending refresh superseded by newer query while list open must log stale drop with reason=\"query\" INSIDE text-completion group, got {query_drops:?}"
            );

            // 2. Cancelled by closing the list while list is open -> inside group, closed reason.
            f.set_text("");
            senders.borrow_mut().clear();
            trace.clear();
            f.type_text("@");
            assert!(f.visual.debug_bounds("yard-completion-list").is_some());
            f.type_text("a");
            assert_eq!(senders.borrow().len(), 1);
            let (_, tx_close) = senders.borrow_mut().remove(0);

            f.key("escape");
            let _ = tx_close.send(vec![CompletionItem::new("late", "Late")]);
            settle_scheduled(&mut f.visual);
            let close_drops = trace.stale_pending_records();
            assert!(
                close_drops.iter().any(|(reason, in_group)| {
                    *in_group && matches!(reason.as_str(), "closed" | "escape")
                }) && close_drops
                    .iter()
                    .all(|(reason, _)| reason != "query" && reason != "blur"),
                "{kind:?}: Pending refresh cancelled by close while list open must log stale drop INSIDE text-completion group with closed/escape reason (not query/blur), got {close_drops:?}"
            );

            // 3. Cancelled by blur while list is open -> inside group, reason="blur".
            f.set_text("");
            senders.borrow_mut().clear();
            trace.clear();
            f.type_text("@");
            assert!(f.visual.debug_bounds("yard-completion-list").is_some());
            f.type_text("a");
            assert_eq!(senders.borrow().len(), 1);
            let (_, tx_blur) = senders.borrow_mut().remove(0);

            f.focus_outside();
            let _ = tx_blur.send(vec![CompletionItem::new("late", "Late")]);
            settle_scheduled(&mut f.visual);
            let blur_drops = trace.stale_pending_records();
            assert!(
                blur_drops
                    .iter()
                    .any(|(reason, in_group)| reason == "blur" && *in_group)
                    && blur_drops.iter().all(|(reason, _)| reason != "query"),
                "{kind:?}: Pending refresh cancelled by blur while list open must log stale drop INSIDE text-completion group with reason=\"blur\", got {blur_drops:?}"
            );
        }
    });
}

// Closing the window while a list is open closes the text-completion group.
#[gpui::test]
fn closing_window_while_list_open_closes_completion_group(cx: &mut TestAppContext) {
    yard_log_capture::capture_logs(|raw| {
        let trace = Trace::new(raw);
        for kind in FieldKind::BOTH {
            for keep_field_handle in [false, true] {
                let provider = FnProvider::new(&['@'], |_, _| {
                    CompletionResult::Ready(vec![
                        CompletionItem::new("ada", "Ada").insert("@ada"),
                        CompletionItem::new("alan", "Alan").insert("@alan"),
                    ])
                });
                let mut app = cx.new_app();
                app.update(|cx| {
                    yard_ui::init(cx);
                    bind_text_input_keys(cx);
                    bind_text_area_keys(cx);
                });
                let window = app.open_window(size(px(640.), px(480.)), move |window, cx| {
                    let root = cx.focus_handle();
                    let field = match kind {
                        FieldKind::Input => FieldEntity::Input(cx.new(|cx| {
                            TextInput::new(window, cx)
                                .label("Message")
                                .completions(provider)
                        })),
                        FieldKind::Area => FieldEntity::Area(cx.new(|cx| {
                            TextArea::new(window, cx)
                                .label("Message")
                                .rows(3)
                                .completions(provider)
                        })),
                    };
                    RemovableLogHost {
                        root,
                        field: Some(field),
                        show_field: true,
                    }
                });
                let retained = keep_field_handle.then(|| {
                    window
                        .read_with(&app, |host, _| {
                            host.field.as_ref().expect("field present").clone()
                        })
                        .unwrap()
                });
                let focus = window
                    .read_with(&app, |host, cx| {
                        host.field.as_ref().expect("field present").focus_handle(cx)
                    })
                    .unwrap();
                let mut visual = VisualTestContext::from_window(window.into(), &app);
                visual.update(|window, cx| {
                    window.activate_window();
                    focus.focus(window, cx);
                });
                settle_scheduled(&mut visual);
                trace.clear();

                visual.simulate_input("@");
                settle_scheduled(&mut visual);
                assert!(
                    visual.debug_bounds("yard-completion-list").is_some(),
                    "{kind:?} keep_field_handle={keep_field_handle}: list open before window close"
                );
                assert_eq!(trace.completion_groups().len(), 1);

                visual.update(|window, _| window.remove_window());
                drop(visual);
                app.update(|_| {});

                let closes = trace.steps("text-completion-close");
                assert!(
                    closes
                        .iter()
                        .any(|step| step.level == Level::DEBUG && step.in_completion_group),
                    "{kind:?} keep_field_handle={keep_field_handle}: closing window while list open must close text-completion group, got {closes:?}"
                );
                assert!(trace.completion_errors().is_empty());
                drop(retained);
            }
        }
    });
}
