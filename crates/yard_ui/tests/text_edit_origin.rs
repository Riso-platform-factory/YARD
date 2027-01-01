//! Contract tests for `c4-text-edit` (YARD #114 slice 2, #115):
//! freeze which edit origins open the completion menu in `TextInput` and
//! `TextArea`, observing only menu open state, item labels, and text.
//!
//! On `main` before `c4-text-edit`, every test passes except
//! `text_input_screen_reader_replace_selected_text_empty_does_not_open_completion`,
//! because `TextInput::edit` still falls back to `text.is_empty()` when
//! `completion_input` is unset.

#[allow(dead_code)]
#[path = "support/a11y.rs"]
mod a11y;

#[allow(dead_code)]
#[path = "support/spellcheck_menu.rs"]
mod spellcheck_support;

use futures::channel::oneshot;
use gpui::{
    A11yCallbacks, Action, ActivityGuard, AnyElement, AnyWindowHandle, App, AppContext as _,
    Application, Bounds, Capslock, ClipboardItem, Context, CursorStyle, DispatchEventResult,
    Entity, EntityInputHandler as _, FocusHandle, Focusable, ForegroundExecutor, GpuSpecs,
    HeadlessAtlas, InteractiveElement as _, IntoElement, KeyUpEvent, Keymap, Keystroke, MenuItem,
    Modifiers, NoopTextSystem, OperatingSystem, ParentElement as _, PathPromptOptions, Pixels,
    Platform, PlatformAtlas, PlatformDispatcher, PlatformDisplay, PlatformInfo, PlatformInput,
    PlatformInputHandler, PlatformKeyboardLayout, PlatformTarget, PlatformTextSystem,
    PlatformWindow, Point, Priority, PromptButton, PromptLevel, Render, RequestFrameOptions,
    RunnableVariant, Scene, Size, Styled as _, Task, TestAppContext, TextInputStateChange,
    ThermalState, VisualTestContext, Window, WindowAppearance, WindowBackgroundAppearance,
    WindowBounds, WindowControlArea, WindowOptions, WindowParams, WindowVisibility,
    accesskit::{
        Action as A11yAction, ActionData, ActionRequest, Node, NodeId, Role, TreeId, TreeUpdate,
    },
    div, px, size,
};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use std::{
    cell::RefCell,
    ffi::OsString,
    fs,
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;
use yard_ui::{
    CompletionItem, CompletionProvider, CompletionQuery, CompletionResult, StaticCompletions,
    TextArea, TextInput, bind_text_area_keys, bind_text_input_keys, render_menu_overlay, v_flex,
};

const LIST_SELECTOR: &str = "yard-completion-list";

#[cfg(target_os = "macos")]
const CUT_KEY: &str = "cmd-x";
#[cfg(not(target_os = "macos"))]
const CUT_KEY: &str = "ctrl-x";

#[cfg(target_os = "macos")]
const PASTE_KEY: &str = "cmd-v";
#[cfg(not(target_os = "macos"))]
const PASTE_KEY: &str = "ctrl-v";

#[cfg(target_os = "macos")]
const UNDO_KEY: &str = "cmd-z";
#[cfg(not(target_os = "macos"))]
const UNDO_KEY: &str = "ctrl-z";

#[cfg(target_os = "macos")]
const REDO_KEY: &str = "cmd-shift-z";
#[cfg(not(target_os = "macos"))]
const REDO_KEY: &str = "ctrl-shift-z";

#[cfg(target_os = "macos")]
const DELETE_WORD_BACKWARD_KEY: &str = "alt-backspace";
#[cfg(not(target_os = "macos"))]
const DELETE_WORD_BACKWARD_KEY: &str = "ctrl-backspace";

const ALL_PEOPLE: &[&str] = &["Ada", "Alan", "Linus"];
const A_PEOPLE: &[&str] = &["Ada", "Alan"];
const ADA_ONLY: &[&str] = &["Ada"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FieldKind {
    Input,
    Area,
}

impl FieldKind {
    const BOTH: [Self; 2] = [Self::Input, Self::Area];

    fn role(self) -> Role {
        match self {
            Self::Input => Role::TextInput,
            Self::Area => Role::MultilineTextInput,
        }
    }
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

    fn text(&self, cx: &App) -> String {
        match self {
            Self::Input(e) => e.read(cx).text().to_owned(),
            Self::Area(e) => e.read(cx).text().to_owned(),
        }
    }

    fn set_text(&self, text: &str, cx: &mut App) {
        match self {
            Self::Input(e) => e.update(cx, |input, cx| input.set_text(text, cx)),
            Self::Area(e) => e.update(cx, |area, cx| area.set_text(text, cx)),
        }
    }

    fn set_selected_utf16(&self, range: Range<usize>, window: &mut Window, cx: &mut App) {
        match self {
            Self::Input(e) => e.update(cx, |input, cx| {
                input.set_selected_text_range(range, window, cx)
            }),
            Self::Area(e) => e.update(cx, |area, cx| {
                area.set_selected_text_range(range, window, cx)
            }),
        }
    }

    fn selected_utf16(&self, window: &mut Window, cx: &mut App) -> Range<usize> {
        match self {
            Self::Input(e) => {
                e.update(cx, |input, cx| input.selected_text_range(false, window, cx))
                    .expect("TextInput selection")
                    .range
            }
            Self::Area(e) => {
                e.update(cx, |area, cx| area.selected_text_range(false, window, cx))
                    .expect("TextArea selection")
                    .range
            }
        }
    }

    fn mark(&self, text: &str, window: &mut Window, cx: &mut App) {
        let end = text.encode_utf16().count();
        match self {
            Self::Input(e) => e.update(cx, |input, cx| {
                input.replace_and_mark_text_in_range(None, text, Some(end..end), window, cx);
            }),
            Self::Area(e) => e.update(cx, |area, cx| {
                area.replace_and_mark_text_in_range(None, text, Some(end..end), window, cx);
            }),
        }
    }

    fn commit(&self, text: &str, window: &mut Window, cx: &mut App) {
        match self {
            Self::Input(e) => e.update(cx, |input, cx| {
                input.replace_text_in_range(None, text, window, cx);
            }),
            Self::Area(e) => e.update(cx, |area, cx| {
                area.replace_text_in_range(None, text, window, cx);
            }),
        }
    }

    fn replace_in_range(&self, range: Range<usize>, text: &str, window: &mut Window, cx: &mut App) {
        match self {
            Self::Input(e) => e.update(cx, |input, cx| {
                input.replace_text_in_range(Some(range), text, window, cx);
            }),
            Self::Area(e) => e.update(cx, |area, cx| {
                area.replace_text_in_range(Some(range), text, window, cx);
            }),
        }
    }

    fn unmark(&self, window: &mut Window, cx: &mut App) {
        match self {
            Self::Input(e) => e.update(cx, |input, cx| input.unmark_text(window, cx)),
            Self::Area(e) => e.update(cx, |area, cx| area.unmark_text(window, cx)),
        }
    }

    fn render_element(&self) -> AnyElement {
        match self {
            Self::Input(e) => e.clone().into_any_element(),
            Self::Area(e) => e.clone().into_any_element(),
        }
    }
}

/// Wraps `StaticCompletions` and records the most recent `shown(count)` value
/// so a test can observe menu open state alongside AccessKit and debug bounds.
struct ObservedProvider {
    inner: StaticCompletions,
    shown: Rc<RefCell<Option<usize>>>,
}

impl ObservedProvider {
    fn people() -> (Rc<dyn CompletionProvider>, Rc<RefCell<Option<usize>>>) {
        let shown: Rc<RefCell<Option<usize>>> = Rc::new(RefCell::new(None));
        let items = vec![
            CompletionItem::new("ada", "Ada").insert("@ada"),
            CompletionItem::new("alan", "Alan").insert("@alan"),
            CompletionItem::new("linus", "Linus").insert("@linus"),
        ];
        let provider: Rc<dyn CompletionProvider> = Rc::new(Self {
            inner: StaticCompletions::new('@', items),
            shown: shown.clone(),
        });
        (provider, shown)
    }
}

impl CompletionProvider for ObservedProvider {
    fn triggers(&self) -> &[char] {
        self.inner.triggers()
    }

    fn complete(&self, query: &CompletionQuery, cx: &mut App) -> CompletionResult {
        self.inner.complete(query, cx)
    }

    fn shown(&self, count: Option<usize>, _: &mut App) {
        *self.shown.borrow_mut() = count;
    }
}

struct Host {
    root: FocusHandle,
    field: FieldEntity,
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        a11y::record_frame(window, cx);
        v_flex()
            .size_full()
            .relative()
            .track_focus(&self.root)
            .p(px(16.))
            .child(div().w(px(320.)).child(self.field.render_element()))
            .child(render_menu_overlay(&self.root, window, cx))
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

fn listbox_labels_from_tree(tree: &TreeUpdate, kind: FieldKind) -> Option<Vec<String>> {
    let field = tree
        .nodes
        .iter()
        .find(|(_, node)| node.role() == kind.role())?;
    let listbox_id = field.1.controls().first().copied()?;
    let listbox = tree.nodes.iter().find(|(id, _)| *id == listbox_id)?;
    if listbox.1.role() != Role::ListBox {
        return None;
    }
    let labels = listbox
        .1
        .children()
        .iter()
        .filter_map(|child_id| {
            tree.nodes
                .iter()
                .find(|(id, _)| id == child_id)
                .and_then(|(_, node)| node.label().map(str::to_owned))
        })
        .collect();
    Some(labels)
}

fn field_node_in_tree(tree: &TreeUpdate, kind: FieldKind) -> (NodeId, &Node) {
    tree.nodes
        .iter()
        .find(|(_, node)| node.role() == kind.role())
        .map(|(id, node)| (*id, node))
        .unwrap_or_else(|| {
            panic!("expected {:?} node in accessibility tree", kind.role());
        })
}

struct Fixture {
    kind: FieldKind,
    field: FieldEntity,
    shown: Rc<RefCell<Option<usize>>>,
    last_labels: Option<Vec<String>>,
    visual: VisualTestContext,
    _temp: Option<TempDir>,
}

impl Fixture {
    fn open(cx: &mut TestAppContext, kind: FieldKind) -> Self {
        cx.update(|cx| {
            yard_ui::init(cx);
            bind_text_input_keys(cx);
            bind_text_area_keys(cx);
        });
        let (provider, shown) = ObservedProvider::people();
        Self::open_with_provider(cx, kind, provider, shown, None, None)
    }

    fn open_with_spellcheck(
        cx: &mut TestAppContext,
        kind: FieldKind,
        backend: &yard_ui::SpellcheckBackend,
    ) -> Self {
        let temp = TempDir::new().expect("temp dir for spellcheck");
        let data_dir = temp.path().join("data");
        fs::create_dir_all(&data_dir).expect("create spellcheck data dir");
        spellcheck_support::setup_env_with_data_dir(cx, backend, temp.path(), &data_dir);
        let (provider, shown) = ObservedProvider::people();
        Self::open_with_provider(
            cx,
            kind,
            provider,
            shown,
            Some(spellcheck_support::language("en-US")),
            Some(temp),
        )
    }

    fn open_with_provider(
        cx: &mut TestAppContext,
        kind: FieldKind,
        provider: Rc<dyn CompletionProvider>,
        shown: Rc<RefCell<Option<usize>>>,
        spellcheck: Option<yard_ui::Spellcheck>,
        temp: Option<TempDir>,
    ) -> Self {
        let window = cx.open_window(size(px(640.), px(480.)), move |window, cx| {
            let root = cx.focus_handle();
            let field = match kind {
                FieldKind::Input => FieldEntity::Input(cx.new(|cx| {
                    let mut input = TextInput::new(window, cx)
                        .label("Message")
                        .completions(provider);
                    if let Some(spellcheck) = spellcheck {
                        input = input.spellcheck(spellcheck);
                    }
                    input
                })),
                FieldKind::Area => FieldEntity::Area(cx.new(|cx| {
                    let mut area = TextArea::new(window, cx)
                        .label("Message")
                        .rows(4)
                        .completions(provider);
                    if let Some(spellcheck) = spellcheck {
                        area = area.spellcheck(spellcheck);
                    }
                    area
                })),
            };
            Host { root, field }
        });
        let field = window.read_with(cx, |host, _| host.field.clone()).unwrap();
        let mut visual = VisualTestContext::from_window(window.into(), cx);
        visual.simulate_accessibility_activation();
        visual.update(|window, cx| {
            window.activate_window();
            field.focus_handle(cx).focus(window, cx);
        });
        settle_scheduled(&mut visual);
        let mut fixture = Self {
            kind,
            field,
            shown,
            last_labels: None,
            visual,
            _temp: temp,
        };
        fixture.sync_a11y_labels();
        fixture
    }

    fn sync_a11y_labels(&mut self) {
        let updates = a11y::take_frames(&mut self.visual);
        for update in updates {
            if update
                .nodes
                .iter()
                .any(|(_, node)| node.role() == self.kind.role())
            {
                self.last_labels = listbox_labels_from_tree(&update, self.kind);
            }
        }
    }

    fn text(&self) -> String {
        let field = self.field.clone();
        self.visual.read(|cx| field.text(cx))
    }

    fn set_text(&mut self, text: &str) {
        let field = self.field.clone();
        self.visual.update(|_, cx| field.set_text(text, cx));
        settle_scheduled(&mut self.visual);
        self.sync_a11y_labels();
    }

    fn set_selected_utf16(&mut self, range: Range<usize>) {
        let field = self.field.clone();
        self.visual
            .update(|window, cx| field.set_selected_utf16(range, window, cx));
        settle_scheduled(&mut self.visual);
        self.sync_a11y_labels();
    }

    fn selected_utf16(&mut self) -> Range<usize> {
        let field = self.field.clone();
        self.visual
            .update(|window, cx| field.selected_utf16(window, cx))
    }

    fn type_text(&mut self, text: &str) {
        self.visual.simulate_input(text);
        settle_scheduled(&mut self.visual);
        self.sync_a11y_labels();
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
        self.sync_a11y_labels();
    }

    fn paste(&mut self, text: &str) {
        self.visual
            .write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
        self.key(PASTE_KEY);
    }

    fn mark(&mut self, text: &str) {
        let field = self.field.clone();
        self.visual
            .update(|window, cx| field.mark(text, window, cx));
        settle_scheduled(&mut self.visual);
        self.sync_a11y_labels();
    }

    fn commit(&mut self, text: &str) {
        let field = self.field.clone();
        self.visual
            .update(|window, cx| field.commit(text, window, cx));
        settle_scheduled(&mut self.visual);
        self.sync_a11y_labels();
    }

    fn replace_in_range(&mut self, range: Range<usize>, text: &str) {
        let field = self.field.clone();
        self.visual
            .update(|window, cx| field.replace_in_range(range, text, window, cx));
        settle_scheduled(&mut self.visual);
        self.sync_a11y_labels();
    }

    fn unmark(&mut self) {
        let field = self.field.clone();
        self.visual.update(|window, cx| field.unmark(window, cx));
        settle_scheduled(&mut self.visual);
        self.sync_a11y_labels();
    }

    fn draw(&mut self) {
        spellcheck_support::draw_frame(&mut self.visual);
        self.sync_a11y_labels();
    }

    fn assert_completion_open(&mut self, expected_labels: &[&str], context: &str) {
        assert!(
            self.visual.debug_bounds(LIST_SELECTOR).is_some(),
            "{:?} ({context}): expected completion menu to be open (text={:?}, shown={:?})",
            self.kind,
            self.text(),
            *self.shown.borrow()
        );
        assert_eq!(
            *self.shown.borrow(),
            Some(expected_labels.len()),
            "{:?} ({context}): expected provider shown count to match open items",
            self.kind
        );
        let expected: Vec<String> = expected_labels.iter().map(|s| (*s).to_owned()).collect();
        assert_eq!(
            self.last_labels.as_deref(),
            Some(expected.as_slice()),
            "{:?} ({context}): expected completion menu items {expected:?}",
            self.kind
        );
    }

    fn assert_completion_closed(&mut self, context: &str) {
        assert!(
            self.visual.debug_bounds(LIST_SELECTOR).is_none(),
            "{:?} ({context}): expected completion menu to be closed (text={:?}, shown={:?}, items={:?})",
            self.kind,
            self.text(),
            *self.shown.borrow(),
            self.last_labels
        );
        assert_eq!(
            *self.shown.borrow(),
            None,
            "{:?} ({context}): expected provider shown count to be None when closed",
            self.kind
        );
        assert!(
            self.last_labels.is_none(),
            "{:?} ({context}): expected no published ListBox options when closed, got {:?}",
            self.kind,
            self.last_labels
        );
    }
}

// ---------------------------------------------------------------------------
// Minimal AccessKit platform stub so both TextInput and TextArea receive real
// ActionRequest dispatches (SetValue / ReplaceSelectedText) through GPUI's
// Window::handle_a11y_action path.
// ---------------------------------------------------------------------------

const A11Y_TIMEOUT: Duration = Duration::from_secs(10);

type SharedCallbacks = Arc<Mutex<Option<A11yCallbacks>>>;
type SharedTree = Arc<Mutex<Option<TreeUpdate>>>;

struct A11yDispatcher {
    ui_thread: thread::ThreadId,
    main_tx: mpsc::Sender<RunnableVariant>,
    main_rx: Mutex<mpsc::Receiver<RunnableVariant>>,
}

impl A11yDispatcher {
    fn new() -> Arc<Self> {
        let (main_tx, main_rx) = mpsc::channel();
        Arc::new(Self {
            ui_thread: thread::current().id(),
            main_tx,
            main_rx: Mutex::new(main_rx),
        })
    }

    fn pump_until(&self, done: &AtomicBool) {
        let deadline = Instant::now() + A11Y_TIMEOUT;
        let rx = self.main_rx.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            while let Ok(runnable) = rx.try_recv() {
                let _ = runnable.run();
            }
            if done.load(Ordering::Acquire) {
                while let Ok(runnable) = rx.try_recv() {
                    let _ = runnable.run();
                }
                return;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(
                !remaining.is_zero(),
                "timed out waiting for a11y test platform run loop"
            );
            match rx.recv_timeout(remaining.min(Duration::from_millis(10))) {
                Ok(runnable) => {
                    let _ = runnable.run();
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

impl PlatformDispatcher for A11yDispatcher {
    fn is_main_thread(&self) -> bool {
        thread::current().id() == self.ui_thread
    }

    fn dispatch(&self, runnable: RunnableVariant, _priority: Priority) {
        let _ = self.main_tx.send(runnable);
    }

    fn dispatch_on_main_thread(&self, runnable: RunnableVariant, _priority: Priority) {
        let _ = self.main_tx.send(runnable);
    }

    fn dispatch_after(&self, duration: Duration, runnable: RunnableVariant) {
        let tx = self.main_tx.clone();
        thread::spawn(move || {
            thread::sleep(duration);
            let _ = tx.send(runnable);
        });
    }

    fn spawn_realtime(&self, f: Box<dyn FnOnce() + Send>) {
        thread::spawn(f);
    }
}

struct DummyKeyboardLayout;

impl PlatformKeyboardLayout for DummyKeyboardLayout {
    fn id(&self) -> &str {
        "yard.test.keyboard"
    }

    fn name(&self) -> &str {
        "yard.test.keyboard"
    }
}

struct A11yWindow {
    bounds: Bounds<Pixels>,
    sprite_atlas: Arc<dyn PlatformAtlas>,
    input_handler: Option<PlatformInputHandler>,
    callbacks: SharedCallbacks,
    latest_tree: SharedTree,
}

impl HasWindowHandle for A11yWindow {
    fn window_handle(
        &self,
    ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        Err(raw_window_handle::HandleError::NotSupported)
    }
}

impl HasDisplayHandle for A11yWindow {
    fn display_handle(
        &self,
    ) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
        Err(raw_window_handle::HandleError::NotSupported)
    }
}

impl PlatformWindow for A11yWindow {
    fn bounds(&self) -> Bounds<Pixels> {
        self.bounds
    }
    fn is_maximized(&self) -> bool {
        false
    }
    fn window_bounds(&self) -> WindowBounds {
        WindowBounds::Windowed(self.bounds)
    }
    fn content_size(&self) -> Size<Pixels> {
        self.bounds.size
    }
    fn resize(&mut self, new_size: Size<Pixels>) {
        self.bounds.size = new_size;
    }
    fn scale_factor(&self) -> f32 {
        1.0
    }
    fn appearance(&self) -> WindowAppearance {
        WindowAppearance::Light
    }
    fn display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        None
    }
    fn mouse_position(&self) -> Point<Pixels> {
        Point::default()
    }
    fn modifiers(&self) -> Modifiers {
        Modifiers::none()
    }
    fn capslock(&self) -> Capslock {
        Capslock::default()
    }
    fn set_input_handler(&mut self, input_handler: PlatformInputHandler) {
        self.input_handler = Some(input_handler);
    }
    fn take_input_handler(&mut self) -> Option<PlatformInputHandler> {
        self.input_handler.take()
    }
    fn text_input_state_changed(&self, _change: TextInputStateChange) {}
    fn prompt(
        &self,
        _level: PromptLevel,
        _msg: &str,
        _detail: Option<&str>,
        _answers: &[PromptButton],
    ) -> Option<oneshot::Receiver<usize>> {
        None
    }
    fn activate(&self) {}
    fn is_active(&self) -> bool {
        true
    }
    fn visibility(&self) -> WindowVisibility {
        WindowVisibility::Visible
    }
    fn is_hovered(&self) -> bool {
        false
    }
    fn background_appearance(&self) -> WindowBackgroundAppearance {
        WindowBackgroundAppearance::Opaque
    }
    fn set_title(&mut self, _title: &str) {}
    fn set_background_appearance(&self, _background_appearance: WindowBackgroundAppearance) {}
    fn minimize(&self) {}
    fn zoom(&self) {}
    fn toggle_fullscreen(&self) {}
    fn is_fullscreen(&self) -> bool {
        false
    }
    fn on_request_frame(&self, _callback: Box<dyn FnMut(RequestFrameOptions)>) {}
    fn on_input(&self, _callback: Box<dyn FnMut(PlatformInput) -> DispatchEventResult>) {}
    fn on_active_status_change(&self, _callback: Box<dyn FnMut(bool)>) {}
    fn on_visibility_change(&self, _callback: Box<dyn FnMut(WindowVisibility)>) {}
    fn on_hover_status_change(&self, _callback: Box<dyn FnMut(bool)>) {}
    fn on_resize(&self, _callback: Box<dyn FnMut(Size<Pixels>, f32)>) {}
    fn on_moved(&self, _callback: Box<dyn FnMut()>) {}
    fn on_display_changed(&self, _callback: Box<dyn FnMut()>) {}
    fn on_should_close(&self, _callback: Box<dyn FnMut() -> bool>) {}
    fn on_hit_test_window_control(&self, _callback: Box<dyn FnMut() -> Option<WindowControlArea>>) {
    }
    fn on_close(&self, _callback: Box<dyn FnOnce()>) {}
    fn on_appearance_changed(&self, _callback: Box<dyn FnMut()>) {}
    fn draw(&self, _scene: &Scene) {}
    fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        self.sprite_atlas.clone()
    }
    fn is_subpixel_rendering_supported(&self) -> bool {
        false
    }
    #[cfg(target_os = "windows")]
    fn get_raw_handle(&self) -> windows::Win32::Foundation::HWND {
        windows::Win32::Foundation::HWND(std::ptr::null_mut())
    }
    fn gpu_specs(&self) -> Option<GpuSpecs> {
        None
    }
    fn update_ime_position(&self, _bounds: Bounds<Pixels>) {}
    fn a11y_init(&self, callbacks: A11yCallbacks) {
        *self.callbacks.lock().unwrap_or_else(|e| e.into_inner()) = Some(callbacks);
    }
    fn a11y_tree_update(&self, tree_update: TreeUpdate) {
        *self.latest_tree.lock().unwrap_or_else(|e| e.into_inner()) = Some(tree_update);
    }
}

struct A11yPlatform {
    foreground_executor: ForegroundExecutor,
    text_system: Arc<dyn PlatformTextSystem>,
    dispatcher: Arc<A11yDispatcher>,
    done: Arc<AtomicBool>,
    callbacks: SharedCallbacks,
    latest_tree: SharedTree,
}

impl Platform for A11yPlatform {
    fn platform_info(&self) -> PlatformInfo {
        let os = if cfg!(target_os = "macos") {
            OperatingSystem::Mac
        } else if cfg!(target_os = "windows") {
            OperatingSystem::Windows
        } else if cfg!(target_os = "freebsd") {
            OperatingSystem::FreeBsd
        } else {
            OperatingSystem::Linux
        };
        PlatformInfo {
            os,
            target: PlatformTarget::Native,
        }
    }
    fn foreground_executor(&self) -> ForegroundExecutor {
        self.foreground_executor.clone()
    }
    fn text_system(&self) -> Arc<dyn PlatformTextSystem> {
        self.text_system.clone()
    }
    fn run(&self, on_finish_launching: Box<dyn 'static + FnOnce()>) {
        on_finish_launching();
        self.dispatcher.pump_until(&self.done);
    }
    fn quit(&self) {
        self.done.store(true, Ordering::Release);
    }
    fn restart(&self, _binary_path: Option<PathBuf>, _arguments: Vec<OsString>) {}
    fn activate(&self, _ignoring_other_apps: bool) {}
    fn hide(&self) {}
    fn hide_other_apps(&self) {}
    fn unhide_other_apps(&self) {}
    fn displays(&self) -> Vec<Rc<dyn PlatformDisplay>> {
        Vec::new()
    }
    fn primary_display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        None
    }
    fn on_displays_changed(&self, _callback: Box<dyn FnMut()>) {}
    fn active_window(&self) -> Option<AnyWindowHandle> {
        None
    }
    fn open_window(
        &self,
        _handle: AnyWindowHandle,
        options: WindowParams,
    ) -> gpui::Result<Box<dyn PlatformWindow>> {
        let bounds = options.window_bounds.get_bounds();
        let bounds = if bounds.size.width > px(0.) && bounds.size.height > px(0.) {
            bounds
        } else {
            Bounds::new(Point::default(), size(px(640.), px(480.)))
        };
        Ok(Box::new(A11yWindow {
            bounds,
            sprite_atlas: Arc::new(HeadlessAtlas::default()),
            input_handler: None,
            callbacks: self.callbacks.clone(),
            latest_tree: self.latest_tree.clone(),
        }))
    }
    fn window_appearance(&self) -> WindowAppearance {
        WindowAppearance::Light
    }
    fn open_url(&self, _url: &str) {}
    fn on_open_urls(&self, _callback: Box<dyn FnMut(Vec<String>)>) {}
    fn register_url_scheme(&self, _url: &str) -> Task<gpui::Result<()>> {
        Task::ready(Ok(()))
    }
    fn prompt_for_paths(
        &self,
        _options: PathPromptOptions,
    ) -> oneshot::Receiver<gpui::Result<Option<Vec<PathBuf>>>> {
        oneshot::channel().1
    }
    fn prompt_for_new_path(
        &self,
        _directory: &Path,
        _suggested_name: Option<&str>,
    ) -> oneshot::Receiver<gpui::Result<Option<PathBuf>>> {
        oneshot::channel().1
    }
    fn can_select_mixed_files_and_dirs(&self) -> bool {
        true
    }
    fn reveal_path(&self, _path: &Path) {}
    fn open_with_system(&self, _path: &Path) {}
    fn on_quit(&self, _callback: Box<dyn FnMut() -> bool>) {}
    fn on_reopen(&self, _callback: Box<dyn FnMut()>) {}
    fn on_system_sleep(&self, _callback: Box<dyn FnMut()>) {}
    fn on_system_wake(&self, _callback: Box<dyn FnMut()>) {}
    fn set_dock_menu(&self, _menu: Vec<MenuItem>, _keymap: &Keymap) {}
    fn on_app_menu_action(&self, _callback: Box<dyn FnMut(&dyn Action)>) {}
    fn on_will_open_app_menu(&self, _callback: Box<dyn FnMut()>) {}
    fn on_validate_app_menu_command(&self, _callback: Box<dyn FnMut(&dyn Action) -> bool>) {}
    fn thermal_state(&self) -> ThermalState {
        ThermalState::Nominal
    }
    fn on_thermal_state_change(&self, _callback: Box<dyn FnMut()>) {}
    fn prevent_idle_sleep(&self, _reason: &str) -> Task<gpui::Result<ActivityGuard>> {
        Task::ready(Ok(ActivityGuard::noop()))
    }
    fn app_path(&self) -> gpui::Result<PathBuf> {
        unimplemented!("A11yPlatform has no app bundle path")
    }
    fn path_for_auxiliary_executable(&self, _name: &str) -> gpui::Result<PathBuf> {
        unimplemented!("A11yPlatform has no auxiliary executables")
    }
    fn set_cursor_style(&self, _style: CursorStyle) {}
    fn hide_cursor_until_mouse_moves(&self) {}
    fn is_cursor_visible(&self) -> bool {
        true
    }
    fn should_auto_hide_scrollbars(&self) -> bool {
        false
    }
    fn read_from_clipboard(&self) -> Option<ClipboardItem> {
        None
    }
    fn write_to_clipboard(&self, _item: ClipboardItem) {}
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    fn read_from_primary(&self) -> Option<ClipboardItem> {
        None
    }
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    fn write_to_primary(&self, _item: ClipboardItem) {}
    #[cfg(target_os = "macos")]
    fn read_from_find_pasteboard(&self) -> Option<ClipboardItem> {
        None
    }
    #[cfg(target_os = "macos")]
    fn write_to_find_pasteboard(&self, _item: ClipboardItem) {}
    fn write_credentials(
        &self,
        _url: &str,
        _username: &str,
        _password: &[u8],
    ) -> Task<gpui::Result<()>> {
        Task::ready(Ok(()))
    }
    fn read_credentials(&self, _url: &str) -> Task<gpui::Result<Option<(String, Vec<u8>)>>> {
        Task::ready(Ok(None))
    }
    fn delete_credentials(&self, _url: &str) -> Task<gpui::Result<()>> {
        Task::ready(Ok(()))
    }
    fn keyboard_layout(&self) -> Box<dyn PlatformKeyboardLayout> {
        Box::new(DummyKeyboardLayout)
    }
    fn on_keyboard_layout_change(&self, _callback: Box<dyn FnMut()>) {}
}

async fn yield_turns(cx: &mut gpui::AsyncApp, turns: usize) {
    for _ in 0..turns {
        let (tx, rx) = oneshot::channel::<()>();
        cx.update(|cx| {
            cx.foreground_executor()
                .spawn(async move {
                    let _ = tx.send(());
                })
                .detach();
        });
        let _ = rx.await;
    }
}

fn run_a11y_edit_origin(
    kind: FieldKind,
    initial_text: &'static str,
    initial_selection_utf16: Option<Range<usize>>,
    action: A11yAction,
    value: &'static str,
    expected_text: &'static str,
) {
    let dispatcher = A11yDispatcher::new();
    let done = Arc::new(AtomicBool::new(false));
    let callbacks: SharedCallbacks = Arc::new(Mutex::new(None));
    let latest_tree: SharedTree = Arc::new(Mutex::new(None));
    let failure: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

    let platform = Rc::new(A11yPlatform {
        foreground_executor: ForegroundExecutor::new(dispatcher.clone()),
        text_system: Arc::new(NoopTextSystem),
        dispatcher,
        done,
        callbacks: callbacks.clone(),
        latest_tree: latest_tree.clone(),
    });

    let callbacks_for_app = callbacks.clone();
    let tree_for_app = latest_tree.clone();
    let failure_slot = failure.clone();

    Application::with_platform(platform).run(move |cx| {
        yard_ui::init(cx);
        bind_text_input_keys(cx);
        bind_text_area_keys(cx);
        let (provider, shown) = ObservedProvider::people();
        let open_task = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    Point::default(),
                    size(px(640.), px(480.)),
                ))),
                ..Default::default()
            },
            move |window, cx| {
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
                            .rows(4)
                            .completions(provider)
                    })),
                };
                cx.new(|_| Host { root, field })
            },
        );

        cx.spawn(async move |cx| {
            let window = open_task.await.expect("open test a11y window");
            {
                let guard = callbacks_for_app.lock().unwrap_or_else(|e| e.into_inner());
                let callbacks = guard.as_ref().expect("a11y_init called");
                let _ = (callbacks.activation)();
            }
            let handle = AnyWindowHandle::from(window);
            let field = window
                .read_with(cx, |host, _| host.field.clone())
                .expect("read Host field");

            let run = async {
                let _ = handle.update(cx, |_, window, cx| {
                    window.activate_window();
                    field.focus_handle(cx).focus(window, cx);
                    if !initial_text.is_empty() {
                        field.set_text(initial_text, cx);
                    }
                    if let Some(range) = initial_selection_utf16.clone() {
                        field.set_selected_utf16(range, window, cx);
                    }
                    window.refresh();
                    window.draw(cx).clear(cx);
                });
                yield_turns(cx, 8).await;
                let _ = handle.update(cx, |_, window, cx| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                });

                let initial_tree = tree_for_app
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone()
                    .ok_or_else(|| "expected initial AccessKit tree".to_owned())?;
                let (target_node, node) = field_node_in_tree(&initial_tree, kind);
                if !node.supports_action(action) {
                    return Err(format!(
                        "{kind:?} does not support {action:?} in its AccessKit node"
                    ));
                }

                {
                    let guard = callbacks_for_app.lock().unwrap_or_else(|e| e.into_inner());
                    let callbacks = guard.as_ref().expect("a11y callbacks present");
                    (callbacks.action)(ActionRequest {
                        action,
                        target_tree: TreeId::ROOT,
                        target_node,
                        data: Some(ActionData::Value(value.into())),
                    });
                }
                yield_turns(cx, 12).await;
                let _ = handle.update(cx, |_, window, cx| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                });
                yield_turns(cx, 4).await;
                let _ = handle.update(cx, |_, window, cx| {
                    window.refresh();
                    window.draw(cx).clear(cx);
                });

                let actual_text = cx.update(|cx| field.text(cx));
                if actual_text != expected_text {
                    return Err(format!(
                        "{kind:?} {action:?}({value:?}): expected text {expected_text:?}, got {actual_text:?}"
                    ));
                }
                let shown_count = *shown.borrow();
                let tree = tree_for_app
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone()
                    .ok_or_else(|| "expected post-action AccessKit tree".to_owned())?;
                let labels = listbox_labels_from_tree(&tree, kind);
                if shown_count.is_some() || labels.is_some() {
                    return Err(format!(
                        "{kind:?} {action:?}({value:?}) on {initial_text:?}: expected completion menu closed, got shown={shown_count:?}, labels={labels:?}"
                    ));
                }
                Ok(())
            };

            if let Err(msg) = run.await {
                *failure_slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(msg);
            }
            cx.update(|cx| cx.quit());
        })
        .detach();
    });

    if let Some(msg) = failure.lock().unwrap_or_else(|e| e.into_inner()).take() {
        panic!("{msg}");
    }
}

// ---------------------------------------------------------------------------
// Edit-origin matrix
// ---------------------------------------------------------------------------

#[gpui::test]
fn typing_one_character_opens_completion(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let mut f = Fixture::open(&mut app, kind);

        f.type_text("@");
        assert_eq!(f.text(), "@");
        f.assert_completion_open(ALL_PEOPLE, "typing trigger character");

        f.set_text("@");
        f.assert_completion_closed("set_text before typing letter");
        f.type_text("a");
        assert_eq!(f.text(), "@a");
        f.assert_completion_open(A_PEOPLE, "typing one letter after trigger");
    }
}

#[gpui::test]
fn typing_space_after_word_does_not_open_completion(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let mut f = Fixture::open(&mut app, kind);

        f.type_text("@a");
        f.assert_completion_open(A_PEOPLE, "open before space");
        f.type_text(" ");
        assert_eq!(f.text(), "@a ");
        f.assert_completion_closed("typing space after open completion");

        f.set_text("@a");
        f.assert_completion_closed("set_text before space");
        f.type_text(" ");
        assert_eq!(f.text(), "@a ");
        f.assert_completion_closed("typing space after closed trigger word");
    }
}

#[gpui::test]
fn backspace_and_delete_at_collapsed_caret_open_completion(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let mut f = Fixture::open(&mut app, kind);

        f.set_text("@a ");
        f.assert_completion_closed("set_text before backspace");
        f.key("backspace");
        assert_eq!(f.text(), "@a");
        f.assert_completion_open(A_PEOPLE, "backspace at collapsed caret");

        f.set_text("@a ");
        f.key("left");
        assert_eq!(f.selected_utf16(), 2..2);
        f.assert_completion_closed("caret before trailing space");
        f.key("delete");
        assert_eq!(f.text(), "@a");
        f.assert_completion_open(A_PEOPLE, "delete at collapsed caret");
    }
}

#[gpui::test]
fn word_deletion_and_selection_deletion_by_key_open_completion(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let mut f = Fixture::open(&mut app, kind);

        f.set_text("@ada");
        f.assert_completion_closed("set_text before word delete");
        f.key(DELETE_WORD_BACKWARD_KEY);
        assert_eq!(f.text(), "@");
        f.assert_completion_open(ALL_PEOPLE, "word deletion backward by key");

        f.set_text("@ada");
        f.set_selected_utf16(1..4);
        f.assert_completion_closed("selection before backspace");
        f.key("backspace");
        assert_eq!(f.text(), "@");
        f.assert_completion_open(ALL_PEOPLE, "selection deletion by backspace");
    }
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn text_input_cmd_backspace_deletes_to_line_start_without_opening_completion(
    cx: &mut TestAppContext,
) {
    let mut f = Fixture::open(cx, FieldKind::Input);
    f.set_text("@ada");
    f.assert_completion_closed("set_text before cmd-backspace");
    f.key("cmd-backspace");
    assert_eq!(f.text(), "");
    f.assert_completion_closed("cmd-backspace leaves empty text with no trigger");
}

#[gpui::test]
fn paste_does_not_open_completion(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let mut f = Fixture::open(&mut app, kind);

        f.paste("@a");
        assert_eq!(f.text(), "@a");
        f.assert_completion_closed("paste trigger and word");

        f.set_text("@");
        f.assert_completion_closed("set_text before paste");
        f.paste("a");
        assert_eq!(f.text(), "@a");
        f.assert_completion_closed("paste word suffix after trigger");
    }
}

#[gpui::test]
fn cut_does_not_open_completion(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let mut f = Fixture::open(&mut app, kind);

        f.set_text("@a x");
        f.set_selected_utf16(2..4);
        f.assert_completion_closed("selection before cut");
        f.key(CUT_KEY);
        assert_eq!(f.text(), "@a");
        f.assert_completion_closed("cut leaving trigger word before caret");
    }
}

#[gpui::test]
fn spelling_suggestion_does_not_open_completion(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let backend = spellcheck_support::memory(&["en-US"]);
        backend.set_preferred_languages(&["en-US"]);
        backend.misspell("en-US", "speling", &["ada"]);
        let mut f = Fixture::open_with_spellcheck(&mut app, kind, &backend);
        let expected_status = spellcheck_support::available("en-US");
        let field_for_status = f.field.clone();
        spellcheck_support::wait_until_visual(&mut f.visual, "spellcheck ready", |view| {
            let status = match &field_for_status {
                FieldEntity::Input(e) => e.read_with(view, |input, cx| input.spellcheck_status(cx)),
                FieldEntity::Area(e) => e.read_with(view, |area, cx| area.spellcheck_status(cx)),
            };
            status == expected_status
        });

        f.set_text("@speling");
        f.assert_completion_closed("set_text before spellcheck");
        spellcheck_support::advance_for_check(&mut f.visual);
        spellcheck_support::wait_until_visual(&mut f.visual, "spelling underline", |view| {
            spellcheck_support::wavy_underlines(view).len() == 1
        });
        f.set_selected_utf16(2..2);
        f.key("shift-f10");
        spellcheck_support::wait_until_visual(&mut f.visual, "suggestion row", |view| {
            spellcheck_support::menu_items(view)
                .first()
                .is_some_and(|row| row.label == "ada")
        });
        let row = spellcheck_support::menu_items(&mut f.visual)
            .into_iter()
            .find(|item| item.label == "ada")
            .expect("suggestion row 'ada'");
        let at = f
            .visual
            .debug_bounds(spellcheck_support::MENU_ROW_SELECTORS[row.index])
            .expect("suggestion row bounds")
            .center();
        f.visual.simulate_click(at, Modifiers::default());
        settle_scheduled(&mut f.visual);
        f.draw();

        assert_eq!(f.text(), "@ada");
        f.assert_completion_closed("spelling suggestion replacement");
    }
}

#[gpui::test]
fn accepting_completion_does_not_reopen_it(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let mut f = Fixture::open(&mut app, kind);

        // Existing space after the caret keeps `accept` from appending one, so
        // the caret lands directly after `@ada`, still matching trigger `@`.
        f.set_text(" ");
        f.set_selected_utf16(0..0);
        f.type_text("@");
        f.assert_completion_open(ALL_PEOPLE, "open before accept");

        f.key("enter");
        assert_eq!(f.text(), "@ada ");
        assert_eq!(f.selected_utf16(), 4..4);
        f.assert_completion_closed("after accepting completion");
    }
}

#[gpui::test]
fn ime_commit_opens_completion_only_when_composing(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let mut f = Fixture::open(&mut app, kind);

        // Composing commit opens completion.
        f.mark("@");
        f.assert_completion_closed("marked text stays closed while composing");
        f.commit("@ada");
        assert_eq!(f.text(), "@ada");
        f.assert_completion_open(ADA_ONLY, "IME commit while composing");

        // Unmarking a composing trigger word opens completion.
        f.set_text("");
        f.mark("@a");
        f.assert_completion_closed("marked text stays closed before unmark");
        f.unmark();
        assert_eq!(f.text(), "@a");
        f.assert_completion_open(A_PEOPLE, "unmark_text ending composition");

        // Multi-character insert without prior composition does not open completion.
        f.set_text("");
        f.commit("@ada");
        assert_eq!(f.text(), "@ada");
        f.assert_completion_closed("non-composing multi-char replace_text_in_range");

        // Single character with an explicit range does not open completion.
        f.set_text("@");
        f.replace_in_range(1..1, "a");
        assert_eq!(f.text(), "@a");
        f.assert_completion_closed("single char replace_text_in_range with explicit range");
    }
}

#[gpui::test]
fn enter_does_not_open_completion(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let mut f = Fixture::open(&mut app, kind);

        f.set_text("@a");
        f.assert_completion_closed("set_text before enter");
        f.key("enter");
        let expected = match kind {
            FieldKind::Input => "@a",
            FieldKind::Area => "@a\n",
        };
        assert_eq!(f.text(), expected);
        f.assert_completion_closed("enter");
    }
}

#[gpui::test]
fn undo_and_redo_do_not_open_completion(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let mut f = Fixture::open(&mut app, kind);

        f.paste("@");
        f.assert_completion_closed("paste trigger");
        f.paste("a");
        assert_eq!(f.text(), "@a");
        f.assert_completion_closed("paste suffix");

        f.key(UNDO_KEY);
        assert_eq!(f.text(), "@");
        f.assert_completion_closed("undo back to trigger");

        f.key(REDO_KEY);
        assert_eq!(f.text(), "@a");
        f.assert_completion_closed("redo forward to trigger word");
    }
}

#[gpui::test]
fn set_text_does_not_open_completion(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let mut f = Fixture::open(&mut app, kind);

        f.set_text("@a");
        assert_eq!(f.text(), "@a");
        f.assert_completion_closed("set_text");
    }
}

#[test]
fn text_input_screen_reader_set_value_with_text_does_not_open_completion() {
    run_a11y_edit_origin(FieldKind::Input, "", None, A11yAction::SetValue, "@a", "@a");
}

#[test]
fn text_area_screen_reader_set_value_with_text_does_not_open_completion() {
    run_a11y_edit_origin(FieldKind::Area, "", None, A11yAction::SetValue, "@a", "@a");
}

#[test]
fn text_input_screen_reader_set_value_empty_does_not_open_completion() {
    run_a11y_edit_origin(FieldKind::Input, "@a", None, A11yAction::SetValue, "", "");
}

#[test]
fn text_area_screen_reader_set_value_empty_does_not_open_completion() {
    run_a11y_edit_origin(FieldKind::Area, "@a", None, A11yAction::SetValue, "", "");
}

#[test]
fn text_input_screen_reader_replace_selected_text_with_text_does_not_open_completion() {
    run_a11y_edit_origin(
        FieldKind::Input,
        "@",
        Some(1..1),
        A11yAction::ReplaceSelectedText,
        "a",
        "@a",
    );
}

#[test]
fn text_input_screen_reader_replace_selected_text_empty_does_not_open_completion() {
    // Expected to fail on main before c4-text-edit: TextInput::edit falls back
    // to `text.is_empty()` when `completion_input` is unset, opening the menu.
    run_a11y_edit_origin(
        FieldKind::Input,
        "@ada",
        Some(1..4),
        A11yAction::ReplaceSelectedText,
        "",
        "@",
    );
}

#[gpui::test]
fn ime_commit_undo_grouping_matches_main(cx: &mut TestAppContext) {
    for kind in FieldKind::BOTH {
        let mut app = cx.new_app();
        let mut f = Fixture::open(&mut app, kind);

        // On main, Editing::replace clears last_edit whenever composing is true
        // (`_ if composing => None`), so a commit of one grapheme does not join
        // the typed character that follows it.
        f.mark("ơ");
        f.commit("ở");
        f.type_text("x");
        assert_eq!(
            f.text(),
            "ởx",
            "{kind:?}: text after single-grapheme commit + x"
        );
        f.key(UNDO_KEY);
        assert_eq!(
            f.text(),
            "ở",
            "{kind:?}: first undo removes typed x after single-grapheme commit"
        );
        f.key(UNDO_KEY);
        assert_eq!(
            f.text(),
            "",
            "{kind:?}: second undo removes single-grapheme commit"
        );

        // Same for a multi-grapheme commit followed by a typed space.
        f.set_text("");
        f.mark("vi");
        f.commit("việt");
        f.type_text(" ");
        assert_eq!(
            f.text(),
            "việt ",
            "{kind:?}: text after multi-grapheme commit + space"
        );
        f.key(UNDO_KEY);
        assert_eq!(
            f.text(),
            "việt",
            "{kind:?}: first undo removes typed space after multi-grapheme commit"
        );
        f.key(UNDO_KEY);
        assert_eq!(
            f.text(),
            "",
            "{kind:?}: second undo removes multi-grapheme commit"
        );
    }
}
