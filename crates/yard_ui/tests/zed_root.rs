// Alone in this binary: installs a process-wide `log` logger before `main`,
// serializes every test under `LOG_LOCK`, and installs a scoped `tracing`
// subscriber via `tracing::subscriber::with_default` so `tracing`'s `log`
// feature does not leak trace events into `log`.
#[path = "../src/button/zed_root.rs"]
mod zed_root;

use gpui::{
    AnyElement, App, Bounds, Context, Div, Element, ElementId, FocusHandle, GlobalElementId,
    InspectorElementId, InteractiveElement, IntoElement, LayoutId, Modifiers, ParentElement,
    Pixels, Render, Role, SharedString, Stateful, StatefulInteractiveElement, Styled,
    TestAppContext, VisualTestContext, Window,
    accesskit::{Node, TreeUpdate},
    div, px, size,
};
use std::{
    any::Any,
    cell::{Cell, RefCell},
    collections::BTreeMap,
    fs,
    path::Path,
    rc::Rc,
    sync::{Mutex, MutexGuard},
};
use tracing::{
    Event, Level, Metadata, Subscriber,
    field::{Field, Visit},
    span::{Attributes, Id, Record},
    subscriber::Interest,
};
use yard_ui::{
    A11yPreferences, Button, ButtonStyle, Dropdown, IconButton, IconName, Label, List,
    ListBoxState, ListItem, Tab, TabBar, ToggleButtonGroup, debug_enable_production_a11y,
    debug_production_a11y_snapshot, debug_render_list_item_with_root,
    debug_render_toggle_option_with_root,
    forced_colors::{PaletteSource, SystemColorRole},
    forced_colors_active, production_a11y_element, set_system_a11y_preferences_for_test,
    set_system_forced_colors_for_test, v_flex,
};

const SENTINEL: &str = "sentinel-user-payload-42";
const FIXTURE_WIDTH: f32 = 120.0;
const FIXTURE_HEIGHT: f32 = 32.0;

type FieldMap = BTreeMap<String, String>;
type ClickCounter = Rc<Cell<usize>>;
type CapturedDiagnostics = Vec<DiagnosticEntry>;
type CapturedTraces = Vec<TraceEntry>;
type RootResultSlot = Rc<RefCell<Option<RootCheckResult>>>;
type RenderFixture = Rc<RefCell<Option<Box<dyn FnMut(&mut Window, &mut App) -> AnyElement>>>>;
type FocusSlot = Rc<RefCell<Option<FocusHandle>>>;

static LOG_LOCK: Mutex<()> = Mutex::new(());
static DIAGNOSTICS: Mutex<CapturedDiagnostics> = Mutex::new(Vec::new());
static TRACES: Mutex<CapturedTraces> = Mutex::new(Vec::new());

#[derive(Clone, Debug)]
struct DiagnosticEntry {
    level: log::Level,
    message: String,
}

#[derive(Clone, Debug)]
struct TraceEntry {
    level: Level,
    target: &'static str,
    fields: FieldMap,
}

#[derive(Clone, Debug)]
struct RootCheckResult {
    returned_is_mismatched: bool,
    returned_is_stateful_div: bool,
    returned_id: Option<ElementId>,
    adapter_matched: bool,
}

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
        DIAGNOSTICS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(DiagnosticEntry {
                level: record.level(),
                message: record.args().to_string(),
            });
    }

    fn flush(&self) {}
}

struct FieldVisitor(FieldMap);

impl Visit for FieldVisitor {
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

#[derive(Clone, Default)]
struct TraceCapture;

impl Subscriber for TraceCapture {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
        Interest::always()
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut visitor = FieldVisitor(BTreeMap::new());
        event.record(&mut visitor);
        TRACES
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(TraceEntry {
                level: *event.metadata().level(),
                target: event.metadata().target(),
                fields: visitor.0,
            });
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

fn lock_and_clear_logs() -> MutexGuard<'static, ()> {
    let guard = LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    clear_logs();
    guard
}

fn clear_logs() {
    DIAGNOSTICS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
    TRACES.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

fn take_diagnostics() -> CapturedDiagnostics {
    std::mem::take(&mut *DIAGNOSTICS.lock().unwrap_or_else(|e| e.into_inner()))
}

fn take_traces() -> CapturedTraces {
    std::mem::take(&mut *TRACES.lock().unwrap_or_else(|e| e.into_inner()))
}

fn is_root_diagnostic(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("zed") && lower.contains("root")
}

fn is_root_trace(entry: &TraceEntry) -> bool {
    entry.target.contains("zed_root")
        || entry.fields.values().any(|value| {
            let lower = value.to_ascii_lowercase();
            lower.contains("zed root") || lower.contains("zed_root")
        })
}

fn assert_no_sentinel(diagnostics: &[DiagnosticEntry], traces: &[TraceEntry]) {
    for entry in diagnostics {
        assert!(
            !entry.message.contains(SENTINEL),
            "diagnostic leaked sentinel text: {entry:?}"
        );
    }
    for entry in traces {
        assert!(
            !entry.fields.values().any(|value| value.contains(SENTINEL)),
            "trace leaked sentinel text: {entry:?}"
        );
    }
}

/// Distinct concrete `Element` wrapping an ID-bearing clickable div inside
/// `production_a11y_element`, so callers can verify exact type identity via
/// `AnyElement::downcast_mut::<MismatchedRoot>()`.
struct MismatchedRoot {
    id: ElementId,
    inner: AnyElement,
}

impl MismatchedRoot {
    fn new(id: &'static str, selector: &'static str, clicks: ClickCounter) -> Self {
        let clickable = div()
            .id(id)
            .debug_selector(move || selector.into())
            .w(px(FIXTURE_WIDTH))
            .h(px(FIXTURE_HEIGHT))
            .role(Role::Button)
            .aria_label(SENTINEL)
            .on_click(move |_, _, _| clicks.set(clicks.get() + 1));
        let inner = production_a11y_element(clickable, |_, _, _, _| Vec::new()).into_any_element();
        Self {
            id: ElementId::from(id),
            inner,
        }
    }
}

impl Element for MismatchedRoot {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        (self.inner.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.inner.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.inner.paint(window, cx);
    }
}

struct DynamicHost(RenderFixture);

impl Render for DynamicHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut slot = self.0.borrow_mut();
        let build = slot.as_mut().expect("fixture builder installed");
        v_flex().size_full().child(build(window, cx))
    }
}

struct TestSettings(#[allow(dead_code)] tempfile::TempDir);
impl gpui::Global for TestSettings {}

fn ensure_app_initialized(cx: &mut TestAppContext) {
    cx.update(|cx| {
        if cx.has_global::<TestSettings>() {
            return;
        }
        let dir = tempfile::tempdir().expect("create temp settings dir");
        let path = dir.path().join("settings.json");
        fs::write(
            &path,
            r#"{"theme":{"mode":"dark"},"accessibility":{"high_contrast":"system"}}"#,
        )
        .expect("write temp settings");
        yard_settings::init(cx);
        yard_settings::load(cx, path);
        yard_ui::init(cx);
        yard_ui::register_window_bar_colors(cx);
        yard_ui::register_theme_setting(cx);
        yard_ui::register_accessibility_setting(cx);
        yard_ui::finish_theme_startup(cx);
        cx.set_global(TestSettings(dir));
    });
}

fn open_host(
    cx: &mut TestAppContext,
    builder: impl FnMut(&mut Window, &mut App) -> AnyElement + 'static,
) -> VisualTestContext {
    ensure_app_initialized(cx);
    let fixture: RenderFixture = Rc::new(RefCell::new(Some(Box::new(builder))));
    let window = cx.open_window(size(px(480.), px(320.)), move |_, _| DynamicHost(fixture));
    VisualTestContext::from_window(window.into(), cx)
}

fn draw_frame(visual: &mut VisualTestContext) {
    visual.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
}

fn enable_forced_colors(cx: &mut TestAppContext) {
    struct TestPalette([u32; 8]);
    impl PaletteSource for TestPalette {
        fn read_color(&mut self, role: SystemColorRole) -> Result<u32, &'static str> {
            let index = SystemColorRole::ALL
                .iter()
                .position(|candidate| *candidate == role)
                .expect("known system color role");
            Ok(self.0[index])
        }
    }

    // Standard dark contrast colors (0xBBGGRR COLORREF encoding).
    let palette = TestPalette([
        0x00202020, 0x00FFFFFF, 0x00202020, 0x00FFFFFF, 0x00F0E38E, 0x00503B26, 0x00A6A6A6,
        0x00FCE975,
    ]);
    cx.update(|cx| {
        set_system_forced_colors_for_test(cx, palette);
        set_system_a11y_preferences_for_test(
            cx,
            A11yPreferences {
                high_contrast: Some(true),
                ..Default::default()
            },
        );
        assert!(
            forced_colors_active(cx),
            "forced colors must be active after enabling test palette"
        );
    });
}

fn disable_forced_colors(cx: &mut TestAppContext) {
    cx.update(|cx| {
        set_system_a11y_preferences_for_test(
            cx,
            A11yPreferences {
                high_contrast: Some(false),
                ..Default::default()
            },
        );
    });
}

fn count_target_nodes(update: &TreeUpdate, label: &str) -> Vec<Node> {
    update
        .nodes
        .iter()
        .filter(|(_, node)| node.label() == Some(label))
        .map(|(_, node)| node.clone())
        .collect()
}

fn assert_fixture_layout_and_click(
    visual: &mut VisualTestContext,
    selector: &'static str,
    clicks: &ClickCounter,
    expected_role: Role,
) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing debug bounds for {selector}"));
    assert_eq!(
        bounds.size,
        size(px(FIXTURE_WIDTH), px(FIXTURE_HEIGHT)),
        "{selector} bounds changed"
    );

    let snapshot = visual.update(|window, cx| debug_production_a11y_snapshot(window, cx));
    let snapshot_targets = count_target_nodes(&snapshot, SENTINEL);
    assert_eq!(
        snapshot_targets.len(),
        1,
        "{selector}: expected one published target in producer snapshot, got {snapshot_targets:?}"
    );
    assert_eq!(
        snapshot_targets[0].role(),
        expected_role,
        "{selector}: role changed in producer snapshot"
    );

    let live_targets = visual.update(|window, _| {
        let tree = window
            .last_a11y_tree_update()
            .expect("window accessibility tree update after activation");
        count_target_nodes(tree, SENTINEL)
    });
    assert_eq!(
        live_targets.len(),
        1,
        "{selector}: expected one published target in live tree, got {live_targets:?}"
    );
    assert_eq!(
        live_targets[0].role(),
        expected_role,
        "{selector}: role changed in live tree"
    );

    let before = clicks.get();
    visual.simulate_click(bounds.center(), Modifiers::default());
    assert_eq!(
        clicks.get(),
        before + 1,
        "{selector}: original click handler must run once"
    );
}

fn check_erased_root(erased: &mut AnyElement, adapter_matched: bool) -> RootCheckResult {
    let returned_id = erased
        .downcast_mut::<MismatchedRoot>()
        .and_then(|root| Element::id(root));
    RootCheckResult {
        returned_is_mismatched: erased.downcast_mut::<MismatchedRoot>().is_some(),
        returned_is_stateful_div: erased.downcast_mut::<Stateful<Div>>().is_some(),
        returned_id,
        adapter_matched,
    }
}

#[gpui::test]
fn changed_roots_keep_identity_layout_and_click_and_log_once(cx: &mut TestAppContext) {
    let _guard = lock_and_clear_logs();
    tracing::subscriber::with_default(TraceCapture, || {
        // 1. Concrete adapter with MismatchedRoot wrapping production_a11y_element.
        {
            clear_logs();
            let clicks = Rc::new(Cell::new(0));
            let result: RootResultSlot = Rc::default();
            let clicks_for_render = clicks.clone();
            let result_for_render = result.clone();
            let mut visual = open_host(cx, move |_, cx| {
                let mut concrete =
                    MismatchedRoot::new("concrete-id", "CONCRETE", clicks_for_render.clone());
                let matched = zed_root::stateful_div_mut(&mut concrete, "button", cx).is_some();
                let mut erased = concrete.into_any_element();
                *result_for_render.borrow_mut() = Some(check_erased_root(&mut erased, matched));
                erased
            });
            visual.update(debug_enable_production_a11y);
            visual.simulate_accessibility_activation();
            draw_frame(&mut visual);
            draw_frame(&mut visual);

            let check = result.borrow().clone().expect("concrete check result");
            assert!(!check.adapter_matched);
            assert!(check.returned_is_mismatched);
            assert!(!check.returned_is_stateful_div);
            assert_eq!(check.returned_id, Some(ElementId::from("concrete-id")));
            assert_fixture_layout_and_click(&mut visual, "CONCRETE", &clicks, Role::Button);

            let diagnostics = take_diagnostics();
            let traces = take_traces();
            assert_no_sentinel(&diagnostics, &traces);
            let errors: Vec<_> = diagnostics
                .iter()
                .filter(|entry| entry.level == log::Level::Error)
                .collect();
            assert_eq!(
                errors.len(),
                1,
                "expected one ERROR for concrete component rendered twice: {errors:?}"
            );
            assert!(
                errors[0].message.contains("button"),
                "expected component name in ERROR: {:?}",
                errors[0]
            );
            let root_traces: Vec<_> = traces
                .iter()
                .filter(|entry| entry.level == Level::TRACE && is_root_trace(entry))
                .collect();
            assert!(
                root_traces.len() >= 2,
                "expected a TRACE on each miss occurrence: {root_traces:?}"
            );
        }

        // 2. Erased adapter with MismatchedRoot wrapping production_a11y_element.
        {
            clear_logs();
            let clicks = Rc::new(Cell::new(0));
            let result: RootResultSlot = Rc::default();
            let clicks_for_render = clicks.clone();
            let result_for_render = result.clone();
            let mut visual = open_host(cx, move |_, cx| {
                let mut erased =
                    MismatchedRoot::new("erased-id", "ERASED", clicks_for_render.clone())
                        .into_any_element();
                let matched = zed_root::stateful_div_any_mut(&mut erased, "list", cx).is_some();
                *result_for_render.borrow_mut() = Some(check_erased_root(&mut erased, matched));
                erased
            });
            visual.update(debug_enable_production_a11y);
            visual.simulate_accessibility_activation();
            draw_frame(&mut visual);
            draw_frame(&mut visual);

            let check = result.borrow().clone().expect("erased check result");
            assert!(!check.adapter_matched);
            assert!(check.returned_is_mismatched);
            assert!(!check.returned_is_stateful_div);
            assert_eq!(check.returned_id, Some(ElementId::from("erased-id")));
            assert_fixture_layout_and_click(&mut visual, "ERASED", &clicks, Role::Button);

            let diagnostics = take_diagnostics();
            let traces = take_traces();
            assert_no_sentinel(&diagnostics, &traces);
            let errors: Vec<_> = diagnostics
                .iter()
                .filter(|entry| entry.level == log::Level::Error)
                .collect();
            assert_eq!(
                errors.len(),
                1,
                "expected one ERROR for erased component rendered twice: {errors:?}"
            );
            assert!(
                errors[0].message.contains("list"),
                "expected component name in ERROR: {:?}",
                errors[0]
            );
            let root_traces: Vec<_> = traces
                .iter()
                .filter(|entry| entry.level == Level::TRACE && is_root_trace(entry))
                .collect();
            assert!(
                root_traces.len() >= 2,
                "expected a TRACE on each miss occurrence: {root_traces:?}"
            );
        }

        // 3. Raw production_a11y_element directly against both adapters.
        {
            clear_logs();
            let clicks = Rc::new(Cell::new(0));
            let clicks_a = clicks.clone();
            let mut visual = open_host(cx, move |_, cx| {
                let mut concrete_raw = production_a11y_element(
                    div()
                        .id("raw-concrete")
                        .debug_selector(|| "RAW_CONCRETE".into())
                        .w(px(FIXTURE_WIDTH))
                        .h(px(FIXTURE_HEIGHT))
                        .role(Role::Button)
                        .aria_label(SENTINEL)
                        .on_click({
                            let clicks = clicks_a.clone();
                            move |_, _, _| clicks.set(clicks.get() + 1)
                        }),
                    |_, _, _, _| Vec::new(),
                );
                assert!(zed_root::stateful_div_mut(&mut concrete_raw, "dropdown", cx).is_none());

                let mut erased_raw = production_a11y_element(
                    div()
                        .id("raw-erased")
                        .w(px(FIXTURE_WIDTH))
                        .h(px(FIXTURE_HEIGHT)),
                    |_, _, _, _| Vec::new(),
                )
                .into_any_element();
                assert!(zed_root::stateful_div_any_mut(&mut erased_raw, "tabs", cx).is_none());

                v_flex()
                    .child(concrete_raw)
                    .child(erased_raw)
                    .into_any_element()
            });
            visual.update(debug_enable_production_a11y);
            visual.simulate_accessibility_activation();
            draw_frame(&mut visual);
            draw_frame(&mut visual);

            assert_fixture_layout_and_click(&mut visual, "RAW_CONCRETE", &clicks, Role::Button);

            let diagnostics = take_diagnostics();
            let traces = take_traces();
            assert_no_sentinel(&diagnostics, &traces);
            let errors: Vec<_> = diagnostics
                .iter()
                .filter(|entry| entry.level == log::Level::Error)
                .collect();
            assert_eq!(
                errors.len(),
                2,
                "expected one ERROR per distinct component (dropdown, tabs): {errors:?}"
            );
            assert!(
                errors
                    .iter()
                    .any(|entry| entry.message.contains("dropdown"))
            );
            assert!(errors.iter().any(|entry| entry.message.contains("tabs")));
        }

        // 4. Caller boundary: ListItem ordinary row returns original root unchanged.
        {
            clear_logs();
            let clicks = Rc::new(Cell::new(0));
            let result: RootResultSlot = Rc::default();
            let clicks_for_render = clicks.clone();
            let result_for_render = result.clone();
            let mut visual = open_host(cx, move |window, cx| {
                let fixture = MismatchedRoot::new(
                    "list-ordinary-id",
                    "LIST_ORDINARY",
                    clicks_for_render.clone(),
                )
                .into_any_element();
                let item = ListItem::new("list-ordinary-id")
                    .aria_role(Role::ListItem)
                    .aria_label("YARD list label")
                    .on_click(|_, _| panic!("list click handler must not install on miss"));
                let mut rendered = debug_render_list_item_with_root(item, fixture, window, cx);
                *result_for_render.borrow_mut() = Some(check_erased_root(&mut rendered, false));
                rendered
            });
            visual.update(debug_enable_production_a11y);
            visual.simulate_accessibility_activation();
            draw_frame(&mut visual);
            draw_frame(&mut visual);

            let check = result.borrow().clone().expect("list ordinary result");
            assert!(
                check.returned_is_mismatched,
                "ordinary list row must return original root"
            );
            assert!(!check.returned_is_stateful_div);
            assert_eq!(check.returned_id, Some(ElementId::from("list-ordinary-id")));
            assert_fixture_layout_and_click(&mut visual, "LIST_ORDINARY", &clicks, Role::Button);

            let diagnostics = take_diagnostics();
            let traces = take_traces();
            assert_no_sentinel(&diagnostics, &traces);
            let errors: Vec<_> = diagnostics
                .iter()
                .filter(|entry| entry.level == log::Level::Error)
                .collect();
            assert_eq!(
                errors.len(),
                1,
                "one ERROR for list ordinary miss: {errors:?}"
            );
            assert!(
                errors[0].message.contains("list"),
                "expected list component name in ERROR: {:?}",
                errors[0]
            );
            let root_traces: Vec<_> = traces
                .iter()
                .filter(|entry| entry.level == Level::TRACE && is_root_trace(entry))
                .collect();
            assert!(
                root_traces.len() >= 2,
                "expected a TRACE on each ordinary list miss: {root_traces:?}"
            );
        }

        // 5. Caller boundary: ListItem listbox row returns original root before any swap.
        {
            clear_logs();
            let clicks = Rc::new(Cell::new(0));
            let result: RootResultSlot = Rc::default();
            let state = ListBoxState::default();
            let clicks_for_render = clicks.clone();
            let result_for_render = result.clone();
            let mut visual = open_host(cx, move |window, cx| {
                state.set_options(vec![(0, SharedString::from("Option 0"))], Some(0));
                let fixture =
                    MismatchedRoot::new("list-box-id", "LIST_BOX", clicks_for_render.clone())
                        .into_any_element();
                let item = ListItem::new("list-box-id")
                    .listbox_option(&state, 0)
                    .aria_label("YARD listbox label")
                    .on_click(|_, _| panic!("listbox click handler must not install on miss"));
                let mut rendered = debug_render_list_item_with_root(item, fixture, window, cx);
                *result_for_render.borrow_mut() = Some(check_erased_root(&mut rendered, false));
                rendered
            });
            visual.update(debug_enable_production_a11y);
            visual.simulate_accessibility_activation();
            draw_frame(&mut visual);
            draw_frame(&mut visual);

            let check = result.borrow().clone().expect("listbox result");
            assert!(
                check.returned_is_mismatched,
                "listbox row must return original root"
            );
            assert!(!check.returned_is_stateful_div);
            assert_eq!(check.returned_id, Some(ElementId::from("list-box-id")));
            assert_fixture_layout_and_click(&mut visual, "LIST_BOX", &clicks, Role::Button);

            let diagnostics = take_diagnostics();
            let traces = take_traces();
            assert_no_sentinel(&diagnostics, &traces);
            let errors: Vec<_> = diagnostics
                .iter()
                .filter(|entry| entry.level == log::Level::Error)
                .collect();
            assert!(
                errors.is_empty(),
                "list component error must log only once per App: {errors:?}"
            );
            let root_traces: Vec<_> = traces
                .iter()
                .filter(|entry| entry.level == Level::TRACE && is_root_trace(entry))
                .collect();
            assert!(
                root_traces.len() >= 2,
                "expected a TRACE on each listbox miss: {root_traces:?}"
            );
        }

        // 6. Caller boundary: ListItem forced focusable row keeps original child unchanged.
        {
            clear_logs();
            let clicks = Rc::new(Cell::new(0));
            let focus_slot: FocusSlot = Rc::default();
            let clicks_for_render = clicks.clone();
            let focus_for_render = focus_slot.clone();
            let mut visual = open_host(cx, move |window, cx| {
                let row_focus = focus_for_render
                    .borrow_mut()
                    .get_or_insert_with(|| cx.focus_handle())
                    .clone();
                let fixture = MismatchedRoot::new(
                    "list-focusable-id",
                    "LIST_FOCUSABLE",
                    clicks_for_render.clone(),
                )
                .into_any_element();
                let item = ListItem::new("list-focusable-id")
                    .track_focus(&row_focus)
                    .toggle_state(true);
                debug_render_list_item_with_root(item, fixture, window, cx)
            });
            enable_forced_colors(cx);
            visual.update(debug_enable_production_a11y);
            visual.simulate_accessibility_activation();
            draw_frame(&mut visual);
            draw_frame(&mut visual);

            assert_fixture_layout_and_click(&mut visual, "LIST_FOCUSABLE", &clicks, Role::Button);
            disable_forced_colors(cx);

            let diagnostics = take_diagnostics();
            let traces = take_traces();
            assert_no_sentinel(&diagnostics, &traces);
            let errors: Vec<_> = diagnostics
                .iter()
                .filter(|entry| entry.level == log::Level::Error)
                .collect();
            assert!(
                errors.is_empty(),
                "list component error must log only once per App: {errors:?}"
            );
            let root_traces: Vec<_> = traces
                .iter()
                .filter(|entry| entry.level == Level::TRACE && is_root_trace(entry))
                .collect();
            assert!(
                root_traces.len() >= 2,
                "expected a TRACE on each forced focusable list row miss: {root_traces:?}"
            );
        }

        // 7. Caller boundary: ToggleButtonGroup option returns original root unchanged.
        {
            clear_logs();
            let clicks = Rc::new(Cell::new(0));
            let result: RootResultSlot = Rc::default();
            let clicks_for_render = clicks.clone();
            let result_for_render = result.clone();
            let mut visual = open_host(cx, move |window, cx| {
                let fixture =
                    MismatchedRoot::new("toggle-id", "TOGGLE_OPT", clicks_for_render.clone());
                let group = ToggleButtonGroup::new("toggle-group", "YARD toggle label")
                    .option("toggle-id", "Choice")
                    .selected(0)
                    .on_change(|_, _, _| panic!("toggle handler must not install on miss"));
                let mut rendered =
                    debug_render_toggle_option_with_root(group, 0, fixture, window, cx);
                *result_for_render.borrow_mut() = Some(check_erased_root(&mut rendered, false));
                rendered
            });
            visual.update(debug_enable_production_a11y);
            visual.simulate_accessibility_activation();
            draw_frame(&mut visual);
            draw_frame(&mut visual);

            let check = result.borrow().clone().expect("toggle result");
            assert!(
                check.returned_is_mismatched,
                "toggle option must return original root"
            );
            assert!(!check.returned_is_stateful_div);
            assert_eq!(check.returned_id, Some(ElementId::from("toggle-id")));
            assert_fixture_layout_and_click(&mut visual, "TOGGLE_OPT", &clicks, Role::Button);

            let diagnostics = take_diagnostics();
            let traces = take_traces();
            assert_no_sentinel(&diagnostics, &traces);
            let errors: Vec<_> = diagnostics
                .iter()
                .filter(|entry| entry.level == log::Level::Error)
                .collect();
            assert_eq!(errors.len(), 1, "one ERROR for toggle miss: {errors:?}");
            assert!(
                errors[0].message.contains("toggle_button_group"),
                "expected toggle_button_group component name in ERROR: {:?}",
                errors[0]
            );
            let root_traces: Vec<_> = traces
                .iter()
                .filter(|entry| entry.level == Level::TRACE && is_root_trace(entry))
                .collect();
            assert!(
                root_traces.len() >= 2,
                "expected a TRACE on each toggle miss: {root_traces:?}"
            );
        }
    });
}

#[gpui::test]
fn stateful_roots_are_decorated_without_errors(cx: &mut TestAppContext) {
    let _guard = lock_and_clear_logs();
    tracing::subscriber::with_default(TraceCapture, || {
        let mut visual = open_host(cx, |_, cx| {
            let mut concrete = div()
                .id("stateful-concrete")
                .debug_selector(|| "STATEFUL_CONCRETE".into())
                .w(px(80.))
                .h(px(24.));
            let root = zed_root::stateful_div_mut(&mut concrete, "button", cx)
                .expect("concrete Stateful<Div> must match");
            root.style().size.width = Some(px(180.).into());
            root.style().background = Some(gpui::red().into());

            let mut erased = div()
                .id("stateful-erased")
                .debug_selector(|| "STATEFUL_ERASED".into())
                .w(px(80.))
                .h(px(24.))
                .into_any_element();
            assert!(
                (&mut erased as &mut dyn Any)
                    .downcast_mut::<Stateful<Div>>()
                    .is_none(),
                "casting AnyElement wrapper directly via std::any::Any must fail"
            );
            let erased_root = zed_root::stateful_div_any_mut(&mut erased, "list", cx)
                .expect("erased Stateful<Div> must match");
            erased_root.style().size.width = Some(px(210.).into());
            erased_root.style().background = Some(gpui::blue().into());

            v_flex().child(concrete).child(erased).into_any_element()
        });
        draw_frame(&mut visual);

        assert_eq!(
            visual
                .debug_bounds("STATEFUL_CONCRETE")
                .expect("concrete bounds")
                .size
                .width,
            px(180.)
        );
        assert_eq!(
            visual
                .debug_bounds("STATEFUL_ERASED")
                .expect("erased bounds")
                .size
                .width,
            px(210.)
        );

        let diagnostics = take_diagnostics();
        let traces = take_traces();
        assert!(
            diagnostics
                .iter()
                .all(|entry| entry.level != log::Level::Error),
            "unexpected ERROR diagnostics: {diagnostics:?}"
        );
        assert!(
            traces.iter().all(|entry| !is_root_trace(entry)),
            "unexpected root-mismatch traces: {traces:?}"
        );
    });
}

#[gpui::test]
fn pinned_controls_still_accept_root_decoration(cx: &mut TestAppContext) {
    let _guard = lock_and_clear_logs();
    tracing::subscriber::with_default(TraceCapture, || {
        let focus_slot: FocusSlot = Rc::default();
        let listbox_state = ListBoxState::default();
        let focus_for_render = focus_slot.clone();
        let state_for_render = listbox_state.clone();

        let mut visual = open_host(cx, move |_, cx| {
            let row_focus = focus_for_render
                .borrow_mut()
                .get_or_insert_with(|| cx.focus_handle())
                .clone();
            state_for_render.set_options(vec![(0, SharedString::from("Option 0"))], Some(0));

            v_flex()
                .size_full()
                .gap_2()
                .child(
                    Button::new("pin-btn", "Pinned button")
                        .style(ButtonStyle::Filled)
                        .on_click(|_, _| {}),
                )
                .child(
                    Dropdown::new(
                        "pin-dd",
                        "Pinned dropdown",
                        vec!["Alpha".into(), "Beta".into()],
                        Some(0),
                    )
                    .on_select(|_, _, _| {}),
                )
                .child(
                    TabBar::new("pin-tabs")
                        .transparent_background()
                        .tabs(vec![Tab::new("t1", "Tab 1"), Tab::new("t2", "Tab 2")]),
                )
                .child(
                    ToggleButtonGroup::new("pin-toggle", "Pinned toggle")
                        .option("a", "A")
                        .option("b", "B")
                        .selected(0)
                        .on_change(|_, _, _| {}),
                )
                .child(
                    List::new()
                        .child(ListItem::new("pin-ordinary").child(Label::new("Ordinary")))
                        .child(
                            ListItem::new("pin-focusable")
                                .track_focus(&row_focus)
                                .toggle_state(true)
                                .child(Label::new("Focusable")),
                        ),
                )
                .child(
                    state_for_render.element(
                        div().id("pin-listbox").role(Role::ListBox).child(
                            ListItem::new("pin-option")
                                .listbox_option(&state_for_render, 0)
                                .aria_label("Option 0")
                                .child(Label::new("Option 0")),
                        ),
                    ),
                )
                .into_any_element()
        });

        visual.simulate_accessibility_activation();
        disable_forced_colors(cx);
        draw_frame(&mut visual);
        enable_forced_colors(cx);
        draw_frame(&mut visual);

        assert_no_root_mismatch("pinned controls");

        let mut check = |selector: &'static str, build: fn() -> AnyElement| {
            let mut visual = open_host(cx, move |_, cx| {
                assert!(forced_colors_active(cx));
                build()
            });
            draw_frame(&mut visual);
            assert!(
                visual.debug_bounds(selector).is_some(),
                "missing {selector}"
            );
            assert_no_root_mismatch(selector);
        };
        check("ICON-Check", || {
            IconButton::new("pin-icon", IconName::Check)
                .aria_label("Confirm")
                .on_click(|_, _| {})
                .into_any_element()
        });
        // A tab's close IconButton delegates focus to its parent.
        check("pin-close", || {
            Tab::new("pin-parent", "Closable")
                .selected(true)
                .show_close_when_selected()
                .debug_selectors("pin-tab", "pin-close")
                .on_close(|_, _| {})
                .into_any_element()
        });
        check("pin-disabled", || {
            div()
                .debug_selector(|| "pin-disabled".into())
                .child(Button::new("pin-disabled-btn", "Disabled").disabled(true))
                .into_any_element()
        });
        check("pin-custom-child", || {
            ListItem::new("pin-custom")
                .child(div().debug_selector(|| "pin-custom-child".into()).size_4())
                .into_any_element()
        });

        assert_no_production_expect_casts();
    });
}

fn assert_no_root_mismatch(case: &str) {
    let diagnostics = take_diagnostics();
    let traces = take_traces();
    let root_errors: Vec<_> = diagnostics
        .iter()
        .filter(|entry| entry.level == log::Level::Error && is_root_diagnostic(&entry.message))
        .collect();
    assert!(
        root_errors.is_empty(),
        "{case}: unexpected Zed root errors: {root_errors:?}"
    );
    let root_traces: Vec<_> = traces.iter().filter(|entry| is_root_trace(entry)).collect();
    assert!(
        root_traces.is_empty(),
        "{case}: unexpected Zed root mismatch traces: {root_traces:?}"
    );
}

fn assert_no_production_expect_casts() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut pending = vec![src.clone()];
    let banned_messages = ["Zed button root", "Zed tab bar root", "Zed list row root"];
    let mut violations = Vec::new();
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                if !path.ends_with("tests") {
                    pending.push(path);
                }
                continue;
            }
            let rel = path.strip_prefix(&src).unwrap();
            let name = path.file_name().unwrap().to_string_lossy();
            if !name.ends_with(".rs")
                || matches!(name.as_ref(), "tests.rs" | "testing.rs")
                || name.ends_with("_tests.rs")
                || rel == Path::new("button/zed_root.rs")
            {
                continue;
            }
            let source = fs::read_to_string(&path).unwrap();
            for (index, line) in source.lines().enumerate() {
                if banned_messages.iter().any(|msg| line.contains(msg)) {
                    violations.push(format!("{}:{}: {line}", rel.display(), index + 1));
                }
            }
            if !source.contains("downcast_") {
                continue;
            }
            let code = source
                .lines()
                .map(|line| line.split("//").next().unwrap())
                .collect::<Vec<_>>()
                .join("\n");
            for (offset, _) in code.match_indices("downcast_") {
                if panicking_element_cast(&code[offset..]) {
                    let line = code[..offset].bytes().filter(|&c| c == b'\n').count() + 1;
                    violations.push(format!(
                        "{}:{line}: panicking element downcast",
                        rel.display()
                    ));
                }
            }
        }
    }
    assert!(
        violations.is_empty(),
        "production element downcasts must handle mismatches:\n{}",
        violations.join("\n")
    );
}

// Follow the method chain, including intervening calls, without crossing into the
// next statement, another argument, or the body of an if-let.
fn panicking_element_cast(source: &str) -> bool {
    let Some(rest) = source
        .strip_prefix("downcast_mut")
        .or_else(|| source.strip_prefix("downcast_ref"))
    else {
        return false;
    };
    let compact: String = rest.split_whitespace().collect();
    let Some((ty, mut chain)) = compact.split_once("()") else {
        return false;
    };
    // Include inferred targets as well as qualified and imported GPUI roots.
    const ELEMENTS: &[&str] = &[
        "Stateful",
        "Div",
        "AnyElement",
        "AnyView",
        "Empty",
        "Svg",
        "Img",
        "Text",
        "SharedString",
        "StyledText",
        "InteractiveText",
        "Canvas",
        "List",
        "UniformList",
        "Anchored",
        "Deferred",
        "Surface",
        "ContainerQuery",
        "ImageCacheElement",
        "AnimationElement",
        "SpringAnimationElement",
        "ViewElement",
    ];
    let name = ty
        .trim_start_matches("::<")
        .split(['<', '>'])
        .next()
        .unwrap();
    if !ty.is_empty() && !ty.contains("gpui::") && !ELEMENTS.contains(&name) {
        return false;
    }
    while let Some(method) = chain.trim_start_matches(')').strip_prefix('.') {
        if method.starts_with("expect(") || method.starts_with("unwrap(") {
            return true;
        }
        let args = method.trim_start_matches(|c: char| c.is_alphanumeric() || c == '_');
        if !args.starts_with('(') {
            break;
        }
        let mut depth = 0;
        let Some(end) = args.find(|c| {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            depth == 0
        }) else {
            break;
        };
        chain = &args[end + 1..];
    }
    false
}

#[test]
fn element_cast_scan_follows_the_expression() {
    let _guard = lock_and_clear_logs();
    assert!(panicking_element_cast(
        "downcast_mut::<\n gpui::Stateful<\n gpui::Div\n >\n >()\n.expect(\"changed\")"
    ));
    assert!(panicking_element_cast(
        "downcast_ref::<Div>().map(|d| d.id()).unwrap()"
    ));
    assert!(panicking_element_cast("downcast_mut().unwrap()"));
    assert!(!panicking_element_cast(
        "downcast_ref::<Extension>().unwrap()"
    ));
    assert!(!panicking_element_cast(
        "downcast_mut::<Div>() { other.unwrap() }"
    ));
    assert!(!panicking_element_cast(
        "downcast_mut::<Div>(); other.expect(\"other\")"
    ));
}
