//! Exercises real AccessKit `ActionRequest` dispatch through GPUI's
//! `Window::handle_a11y_action` path for YARD#165 Items 3 and 4:
//! - Item 3: disabled dropdown Expand opens nothing; enabled dropdown Expand opens the menu.
//! - Item 4: tabs scrolled out of view activate once on `Action::Click`, tabs without a click
//!   handler offer no `Action::Click`, tab close buttons keep their own `Action::Click`, and
//!   `NumberField` step buttons handle `Action::Click` even when partly scrolled out of their
//!   container while disabled step buttons refuse the click.

use futures::channel::oneshot;
use gpui::{
    A11yCallbacks, Action, ActivityGuard, AnyWindowHandle, App, AppContext as _, Application,
    BackgroundExecutor, Bounds, Capslock, ClipboardItem, Context, CursorStyle, DispatchEventResult,
    DummyKeyboardMapper, Entity, ForegroundExecutor, GpuSpecs, HeadlessAtlas, InteractiveElement,
    IntoElement, Keymap, Menu, MenuItem, Modifiers, NoopTextSystem, OperatingSystem, ParentElement,
    PathPromptOptions, Pixels, Platform, PlatformAtlas, PlatformDispatcher, PlatformDisplay,
    PlatformInfo, PlatformInput, PlatformInputHandler, PlatformKeyboardLayout,
    PlatformKeyboardMapper, PlatformTarget, PlatformTextSystem, PlatformWindow, Point, Priority,
    PromptButton, PromptLevel, Render, RequestFrameOptions, RunnableVariant, Scene, ScrollHandle,
    Size, StatefulInteractiveElement, Styled, Task, ThermalState, Window, WindowAppearance,
    WindowBackgroundAppearance, WindowBounds, WindowControlArea, WindowOptions, WindowParams,
    WindowVisibility,
    accesskit::{Action as A11yAction, ActionRequest, Node, NodeId, Role, TreeId, TreeUpdate},
    div, px, size,
};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use yard_ui::{Dropdown, NumberField, NumberFieldEvent, Tab, TabBar, v_flex};

const RUN_TIMEOUT: Duration = Duration::from_secs(10);
const TAB_WINDOW_WIDTH: f32 = 320.;
const TAB_WINDOW_HEIGHT: f32 = 160.;
const NUMBER_SCROLL_WIDTH: f32 = 120.;
const NUMBER_INNER_WIDTH: f32 = 260.;

type SharedCallbacks = Arc<Mutex<Option<A11yCallbacks>>>;
type SharedTree = Arc<Mutex<Option<TreeUpdate>>>;
type SharedCounter = Arc<AtomicUsize>;
type SharedEvents = Arc<Mutex<Vec<f64>>>;
type SharedBounds = Arc<Mutex<Option<gpui::accesskit::Rect>>>;
type SharedFlag = Arc<Mutex<Option<bool>>>;
type FieldSlot = Rc<std::cell::RefCell<Option<Entity<NumberField>>>>;
type FieldPairSlot = Rc<std::cell::RefCell<Option<(Entity<NumberField>, Entity<NumberField>)>>>;

struct TestA11yDispatcher {
    ui_thread: thread::ThreadId,
    main_tx: mpsc::Sender<RunnableVariant>,
    main_rx: Mutex<mpsc::Receiver<RunnableVariant>>,
}

impl TestA11yDispatcher {
    fn new() -> Arc<Self> {
        let (main_tx, main_rx) = mpsc::channel();
        Arc::new(Self {
            ui_thread: thread::current().id(),
            main_tx,
            main_rx: Mutex::new(main_rx),
        })
    }

    fn pump_until(&self, done: &AtomicBool) {
        let deadline = Instant::now() + RUN_TIMEOUT;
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

impl PlatformDispatcher for TestA11yDispatcher {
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

struct A11yStubWindow {
    bounds: Bounds<Pixels>,
    sprite_atlas: Arc<dyn PlatformAtlas>,
    input_handler: Option<PlatformInputHandler>,
    a11y_callbacks: SharedCallbacks,
    latest_tree: SharedTree,
}

impl A11yStubWindow {
    fn new(params: WindowParams, a11y_callbacks: SharedCallbacks, latest_tree: SharedTree) -> Self {
        let bounds = params.window_bounds.get_bounds();
        let bounds = if bounds.size.width > px(0.) && bounds.size.height > px(0.) {
            bounds
        } else {
            Bounds::new(
                Point::default(),
                size(px(TAB_WINDOW_WIDTH), px(TAB_WINDOW_HEIGHT)),
            )
        };
        Self {
            bounds,
            sprite_atlas: Arc::new(HeadlessAtlas::default()),
            input_handler: None,
            a11y_callbacks,
            latest_tree,
        }
    }
}

impl HasWindowHandle for A11yStubWindow {
    fn window_handle(
        &self,
    ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        Err(raw_window_handle::HandleError::NotSupported)
    }
}

impl HasDisplayHandle for A11yStubWindow {
    fn display_handle(
        &self,
    ) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
        Err(raw_window_handle::HandleError::NotSupported)
    }
}

impl PlatformWindow for A11yStubWindow {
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
        *self
            .a11y_callbacks
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(callbacks);
    }

    fn a11y_tree_update(&self, tree_update: TreeUpdate) {
        *self.latest_tree.lock().unwrap_or_else(|e| e.into_inner()) = Some(tree_update);
    }
}

struct A11yPlatform {
    background_executor: BackgroundExecutor,
    foreground_executor: ForegroundExecutor,
    text_system: Arc<dyn PlatformTextSystem>,
    dispatcher: Arc<TestA11yDispatcher>,
    done: Arc<AtomicBool>,
    a11y_callbacks: SharedCallbacks,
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

    fn background_executor(&self) -> BackgroundExecutor {
        self.background_executor.clone()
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
        Ok(Box::new(A11yStubWindow::new(
            options,
            self.a11y_callbacks.clone(),
            self.latest_tree.clone(),
        )))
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
    fn set_menus(&self, _menus: Vec<Menu>, _keymap: &Keymap) {}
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

    fn keyboard_mapper(&self) -> Rc<dyn PlatformKeyboardMapper> {
        Rc::new(DummyKeyboardMapper)
    }

    fn on_keyboard_layout_change(&self, _callback: Box<dyn FnMut()>) {}
}

struct Harness {
    callbacks: SharedCallbacks,
    latest_tree: SharedTree,
    window: AnyWindowHandle,
}

impl Harness {
    async fn open<V: Render + 'static>(
        window_size: Size<Pixels>,
        callbacks: &SharedCallbacks,
        latest_tree: &SharedTree,
        cx: &mut gpui::AsyncApp,
        build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
    ) -> Self {
        let task = cx.update(|cx| {
            yard_ui::init(cx);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        Point::default(),
                        window_size,
                    ))),
                    ..Default::default()
                },
                |window, cx| cx.new(|cx| build(window, cx)),
            )
        });
        let window = task.await.expect("open test a11y window");
        {
            let guard = callbacks.lock().unwrap_or_else(|e| e.into_inner());
            let callbacks = guard
                .as_ref()
                .expect("a11y_init called when opening window");
            let _ = (callbacks.activation)();
        }
        let harness = Self {
            callbacks: callbacks.clone(),
            latest_tree: latest_tree.clone(),
            window: window.into(),
        };
        cx.update(|cx| harness.draw(cx));
        harness
    }

    fn draw(&self, cx: &mut App) {
        let _ = self.window.update(cx, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            assert!(
                window.is_a11y_active(),
                "accessibility must be active after activation callback and draw"
            );
        });
    }

    fn tree(&self) -> TreeUpdate {
        self.latest_tree
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .expect("drawing with a11y active publishes an AccessKit TreeUpdate")
    }

    fn dispatch(&self, target_node: NodeId, action: A11yAction) {
        let guard = self.callbacks.lock().unwrap_or_else(|e| e.into_inner());
        let callbacks = guard.as_ref().expect("a11y callbacks present");
        (callbacks.action)(ActionRequest {
            action,
            target_tree: TreeId::ROOT,
            target_node,
            data: None,
        });
    }
}

// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
fn run_with_a11y(body: impl FnOnce(SharedCallbacks, SharedTree, &mut App) + 'static) {
    let dispatcher = TestA11yDispatcher::new();
    let done = Arc::new(AtomicBool::new(false));
    let callbacks: SharedCallbacks = Arc::new(Mutex::new(None));
    let latest_tree: SharedTree = Arc::new(Mutex::new(None));
    let platform = Rc::new(A11yPlatform {
        background_executor: BackgroundExecutor::new(dispatcher.clone()),
        foreground_executor: ForegroundExecutor::new(dispatcher.clone()),
        text_system: Arc::new(NoopTextSystem),
        dispatcher,
        done,
        a11y_callbacks: callbacks.clone(),
        latest_tree: latest_tree.clone(),
    });
    Application::with_platform(platform).run(move |cx| body(callbacks, latest_tree, cx));
}

fn flush_and_quit(cx: &mut App, after: impl FnOnce(&mut App) + 'static) {
    cx.spawn(async move |cx| {
        for _ in 0..32 {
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
        cx.update(|cx| {
            after(cx);
            cx.quit();
        });
    })
    .detach();
}

fn find_node(tree: &TreeUpdate, role: Role, label: &str) -> (NodeId, Node) {
    tree.nodes
        .iter()
        .find(|(_, node)| node.role() == role && node.label() == Some(label))
        .map(|(id, node)| (*id, node.clone()))
        .unwrap_or_else(|| {
            let summary: Vec<_> = tree
                .nodes
                .iter()
                .map(|(id, node)| (id, node.role(), node.label().map(str::to_owned)))
                .collect();
            panic!("missing AccessKit node ({role:?}, {label:?}) in {summary:#?}")
        })
}

fn find_nodes(tree: &TreeUpdate, role: Role, label: &str) -> Vec<(NodeId, Node)> {
    tree.nodes
        .iter()
        .filter(|(_, node)| node.role() == role && node.label() == Some(label))
        .map(|(id, node)| (*id, node.clone()))
        .collect()
}

// --- YARD#165 Item 3: disabled dropdown Expand dispatch ---

struct DropdownView {
    label: &'static str,
    options: Vec<gpui::SharedString>,
    with_on_select: bool,
}

impl Render for DropdownView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let dropdown = Dropdown::new("sort", self.label, self.options.clone(), None);
        let dropdown = if self.with_on_select {
            dropdown.on_select(|_, _, _| {})
        } else {
            dropdown
        };
        div().size_full().child(dropdown)
    }
}

fn check_dropdown_expand(
    label: &'static str,
    options: Vec<gpui::SharedString>,
    with_on_select: bool,
) -> bool {
    let opened = Arc::new(Mutex::new(None));
    let opened_out = opened.clone();
    run_with_a11y(move |callbacks, latest_tree, cx| {
        cx.spawn(async move |cx| {
            let harness = Harness::open(
                size(px(400.), px(240.)),
                &callbacks,
                &latest_tree,
                cx,
                move |_, _| DropdownView {
                    label,
                    options,
                    with_on_select,
                },
            )
            .await;
            let tree = harness.tree();
            let (dropdown_id, _) = find_node(&tree, Role::ComboBox, label);
            harness.dispatch(dropdown_id, A11yAction::Expand);
            let window = harness.window;
            let opened = opened_out.clone();
            cx.update(|cx| {
                flush_and_quit(cx, move |cx| {
                    let is_open = window
                        .update(cx, |_, window, cx| {
                            window.refresh();
                            window.draw(cx).clear(cx);
                            yard_ui::Menu::a11y_nodes(window, cx).is_some()
                        })
                        .expect("window update");
                    *opened.lock().unwrap() = Some(is_open);
                });
            });
        })
        .detach();
    });
    opened.lock().unwrap().expect("result recorded")
}

#[test]
fn item3_disabled_dropdown_expand_request_opens_nothing() {
    assert!(
        !check_dropdown_expand("Empty sort", Vec::new(), true),
        "Expand on a dropdown without options must open nothing"
    );
    assert!(
        !check_dropdown_expand("No handler sort", vec!["Name".into()], false),
        "Expand on a dropdown without on_select must open nothing"
    );
}

#[test]
fn item3_enabled_dropdown_expand_request_opens_menu() {
    assert!(
        check_dropdown_expand("Enabled sort", vec!["Name".into(), "Date".into()], true),
        "Expand on an enabled dropdown must open the menu"
    );
}

// --- YARD#165 Item 4: tab and number field step button Action::Click dispatch ---

struct ScrolledTabBarView {
    scroll: ScrollHandle,
    last_clicks: SharedCounter,
}

impl Render for ScrolledTabBarView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let last_clicks = self.last_clicks.clone();
        let tabs = (1..=16)
            .map(|index| {
                let id = format!("t{index:02}");
                let label = format!("Tab {index:02}");
                let tab = Tab::new(id, label);
                if index == 16 {
                    let clicks = last_clicks.clone();
                    tab.on_click(move |_, _| {
                        clicks.fetch_add(1, Ordering::SeqCst);
                    })
                } else {
                    tab.on_click(|_, _| {})
                }
            })
            .collect();
        v_flex()
            .size_full()
            .items_start()
            .child(TabBar::new("bar").track_scroll(&self.scroll).tabs(tabs))
    }
}

#[test]
fn item4_a11y_click_on_scrolled_out_tab_activates_it_once() {
    let last_clicks: SharedCounter = Arc::new(AtomicUsize::new(0));
    let last_bounds: SharedBounds = Arc::new(Mutex::new(None));
    let bounds_out = last_bounds.clone();
    let clicks_in = last_clicks.clone();

    run_with_a11y(move |callbacks, latest_tree, cx| {
        cx.spawn(async move |cx| {
            let harness = Harness::open(
                size(px(TAB_WINDOW_WIDTH), px(TAB_WINDOW_HEIGHT)),
                &callbacks,
                &latest_tree,
                cx,
                |_, _| ScrolledTabBarView {
                    scroll: ScrollHandle::new(),
                    last_clicks: clicks_in,
                },
            )
            .await;
            let tree = harness.tree();
            let (tab_id, tab_node) = find_node(&tree, Role::Tab, "Tab 16");
            let rect = tab_node.bounds().expect("scrolled-out tab has bounds");
            *bounds_out.lock().unwrap() = Some(rect);
            harness.dispatch(tab_id, A11yAction::Click);
            cx.update(|cx| flush_and_quit(cx, |_| {}));
        })
        .detach();
    });

    let rect = last_bounds.lock().unwrap().expect("tab bounds recorded");
    let center_x = (rect.x0 + rect.x1) / 2.0;
    assert!(
        center_x > f64::from(TAB_WINDOW_WIDTH),
        "Tab 16 center ({center_x}) must lie outside the {TAB_WINDOW_WIDTH}px strip clip: {rect:?}"
    );
    assert_eq!(
        last_clicks.load(Ordering::SeqCst),
        1,
        "Action::Click on a tab scrolled out of view must activate it once"
    );
}

struct TabCloseView {
    visible_clicks: SharedCounter,
    visible_closes: SharedCounter,
    offscreen_clicks: SharedCounter,
    offscreen_closes: SharedCounter,
    scroll: ScrollHandle,
}

impl Render for TabCloseView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let vc = self.visible_clicks.clone();
        let vcl = self.visible_closes.clone();
        let oc = self.offscreen_clicks.clone();
        let ocl = self.offscreen_closes.clone();
        let mut tabs = vec![
            Tab::new("notes", "Notes")
                .on_click(move |_, _| {
                    vc.fetch_add(1, Ordering::SeqCst);
                })
                .on_close(move |_, _| {
                    vcl.fetch_add(1, Ordering::SeqCst);
                }),
        ];
        for index in 2..=15 {
            tabs.push(Tab::new(format!("t{index:02}"), format!("Tab {index:02}")));
        }
        tabs.push(
            Tab::new("tail", "Tail")
                .on_click(move |_, _| {
                    oc.fetch_add(1, Ordering::SeqCst);
                })
                .on_close(move |_, _| {
                    ocl.fetch_add(1, Ordering::SeqCst);
                }),
        );
        v_flex()
            .size_full()
            .items_start()
            .child(TabBar::new("bar").track_scroll(&self.scroll).tabs(tabs))
    }
}

#[test]
fn item4_tab_close_button_keeps_its_own_click() {
    let visible_clicks: SharedCounter = Arc::new(AtomicUsize::new(0));
    let visible_closes: SharedCounter = Arc::new(AtomicUsize::new(0));
    let offscreen_clicks: SharedCounter = Arc::new(AtomicUsize::new(0));
    let offscreen_closes: SharedCounter = Arc::new(AtomicUsize::new(0));
    let unclickable_supported: SharedFlag = Arc::new(Mutex::new(None));
    let vc = visible_clicks.clone();
    let vcl = visible_closes.clone();
    let oc = offscreen_clicks.clone();
    let ocl = offscreen_closes.clone();
    let flag_out = unclickable_supported.clone();

    run_with_a11y(move |callbacks, latest_tree, cx| {
        cx.spawn(async move |cx| {
            let harness = Harness::open(
                size(px(TAB_WINDOW_WIDTH), px(TAB_WINDOW_HEIGHT)),
                &callbacks,
                &latest_tree,
                cx,
                |_, _| TabCloseView {
                    visible_clicks: vc,
                    visible_closes: vcl,
                    offscreen_clicks: oc,
                    offscreen_closes: ocl,
                    scroll: ScrollHandle::new(),
                },
            )
            .await;
            let tree = harness.tree();
            let (_, plain_tab) = find_node(&tree, Role::Tab, "Tab 02");
            *flag_out.lock().unwrap() = Some(plain_tab.supports_action(A11yAction::Click));

            let (close_notes_id, close_notes) = find_node(&tree, Role::Button, "Close Notes");
            let (close_tail_id, close_tail) = find_node(&tree, Role::Button, "Close Tail");
            assert!(close_notes.supports_action(A11yAction::Click));
            assert!(close_tail.supports_action(A11yAction::Click));
            harness.dispatch(close_notes_id, A11yAction::Click);
            harness.dispatch(close_tail_id, A11yAction::Click);
            cx.update(|cx| flush_and_quit(cx, |_| {}));
        })
        .detach();
    });

    assert_eq!(
        *unclickable_supported.lock().unwrap(),
        Some(false),
        "a tab without on_click must not advertise Action::Click"
    );
    assert_eq!(visible_closes.load(Ordering::SeqCst), 1);
    assert_eq!(visible_clicks.load(Ordering::SeqCst), 0);
    assert_eq!(offscreen_closes.load(Ordering::SeqCst), 1);
    assert_eq!(offscreen_clicks.load(Ordering::SeqCst), 0);
}

struct ScrolledNumberFieldView {
    field: Entity<NumberField>,
}

impl Render for ScrolledNumberFieldView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("number-scroll")
            .w(px(NUMBER_SCROLL_WIDTH))
            .overflow_x_scroll()
            .child(div().w(px(NUMBER_INNER_WIDTH)).child(self.field.clone()))
    }
}

fn click_scrolled_step_button(increase: bool) -> (f64, Vec<f64>, gpui::accesskit::Rect) {
    let label = if increase { "Increment" } else { "Decrement" };
    let events: SharedEvents = Arc::new(Mutex::new(Vec::new()));
    let final_value = Arc::new(Mutex::new(None));
    let button_bounds: SharedBounds = Arc::new(Mutex::new(None));
    let events_in = events.clone();
    let value_out = final_value.clone();
    let bounds_out = button_bounds.clone();

    run_with_a11y(move |callbacks, latest_tree, cx| {
        cx.spawn(async move |cx| {
            let holder: FieldSlot = Rc::default();
            let holder_in = holder.clone();
            let harness = Harness::open(
                size(px(200.), px(200.)),
                &callbacks,
                &latest_tree,
                cx,
                move |window, cx| {
                    let field = cx.new(|cx| {
                        NumberField::new(window, cx)
                            .label("Count")
                            .range(0., 10.)
                            .step(1.)
                            .value(5.)
                    });
                    let events = events_in.clone();
                    cx.subscribe(&field, move |_, _, event: &NumberFieldEvent, _| {
                        if let NumberFieldEvent::Changed(value) = event {
                            events.lock().unwrap().push(*value);
                        }
                    })
                    .detach();
                    *holder_in.borrow_mut() = Some(field.clone());
                    ScrolledNumberFieldView { field }
                },
            )
            .await;
            let field = holder.borrow().clone().unwrap();
            let tree = harness.tree();
            let (button_id, button_node) = find_node(&tree, Role::Button, label);
            let rect = button_node.bounds().expect("step button has bounds");
            *bounds_out.lock().unwrap() = Some(rect);
            harness.dispatch(button_id, A11yAction::Click);
            cx.update(|cx| {
                flush_and_quit(cx, move |cx| {
                    *value_out.lock().unwrap() = Some(field.read(cx).value());
                });
            });
        })
        .detach();
    });

    let value = final_value.lock().unwrap().expect("value recorded");
    let changed = events.lock().unwrap().clone();
    let rect = button_bounds.lock().unwrap().expect("bounds recorded");
    (value, changed, rect)
}

#[test]
fn item4_number_field_step_buttons_handle_a11y_click_when_scrolled_out() {
    let (inc_value, inc_events, inc_rect) = click_scrolled_step_button(true);
    let inc_center_x = (inc_rect.x0 + inc_rect.x1) / 2.0;
    assert!(
        inc_center_x > f64::from(NUMBER_SCROLL_WIDTH),
        "Increment button center ({inc_center_x}) must lie outside the {NUMBER_SCROLL_WIDTH}px clip: {inc_rect:?}"
    );
    assert_eq!(
        inc_value, 6.,
        "Increment step button must handle Action::Click directly when scrolled out"
    );
    assert_eq!(inc_events, vec![6.]);

    let (dec_value, dec_events, dec_rect) = click_scrolled_step_button(false);
    let dec_center_x = (dec_rect.x0 + dec_rect.x1) / 2.0;
    assert!(
        dec_center_x > f64::from(NUMBER_SCROLL_WIDTH),
        "Decrement button center ({dec_center_x}) must lie outside the {NUMBER_SCROLL_WIDTH}px clip: {dec_rect:?}"
    );
    assert_eq!(
        dec_value, 4.,
        "Decrement step button must handle Action::Click directly when scrolled out"
    );
    assert_eq!(dec_events, vec![4.]);
}

struct DisabledStepFieldsView {
    at_min: Entity<NumberField>,
    disabled: Entity<NumberField>,
}

impl Render for DisabledStepFieldsView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .gap_2()
            .child(self.at_min.clone())
            .child(self.disabled.clone())
    }
}

#[test]
fn item4_disabled_number_field_step_button_refuses_a11y_click() {
    let events: SharedEvents = Arc::new(Mutex::new(Vec::new()));
    let values = Arc::new(Mutex::new(None));
    let events_in = events.clone();
    let values_out = values.clone();

    run_with_a11y(move |callbacks, latest_tree, cx| {
        cx.spawn(async move |cx| {
            let holder: FieldPairSlot = Rc::default();
            let holder_in = holder.clone();
            let harness = Harness::open(
                size(px(320.), px(240.)),
                &callbacks,
                &latest_tree,
                cx,
                move |window, cx| {
                    let at_min = cx.new(|cx| {
                        NumberField::new(window, cx)
                            .label("At min")
                            .range(0., 10.)
                            .step(1.)
                            .value(0.)
                    });
                    let disabled = cx.new(|cx| {
                        NumberField::new(window, cx)
                            .label("Disabled")
                            .range(0., 10.)
                            .step(1.)
                            .disabled(true)
                            .value(5.)
                    });
                    for field in [&at_min, &disabled] {
                        let events = events_in.clone();
                        cx.subscribe(field, move |_, _, event: &NumberFieldEvent, _| {
                            if let NumberFieldEvent::Changed(value) = event {
                                events.lock().unwrap().push(*value);
                            }
                        })
                        .detach();
                    }
                    *holder_in.borrow_mut() = Some((at_min.clone(), disabled.clone()));
                    DisabledStepFieldsView { at_min, disabled }
                },
            )
            .await;
            let (at_min, disabled) = holder.borrow().clone().unwrap();
            let tree = harness.tree();
            let mut decrements = find_nodes(&tree, Role::Button, "Decrement");
            let mut increments = find_nodes(&tree, Role::Button, "Increment");
            decrements.sort_by(|(_, a), (_, b)| {
                a.bounds().unwrap().y0.total_cmp(&b.bounds().unwrap().y0)
            });
            increments.sort_by(|(_, a), (_, b)| {
                a.bounds().unwrap().y0.total_cmp(&b.bounds().unwrap().y0)
            });
            assert_eq!(decrements.len(), 2);
            assert_eq!(increments.len(), 2);

            for (name, (id, node)) in [
                ("at-min decrement", &decrements[0]),
                ("disabled decrement", &decrements[1]),
                ("disabled increment", &increments[1]),
            ] {
                assert!(node.is_disabled(), "{name} must be marked disabled");
                assert!(
                    !node.supports_action(A11yAction::Click),
                    "{name} must not advertise Action::Click"
                );
                harness.dispatch(*id, A11yAction::Click);
            }

            cx.update(|cx| {
                flush_and_quit(cx, move |cx| {
                    *values_out.lock().unwrap() =
                        Some((at_min.read(cx).value(), disabled.read(cx).value()));
                });
            });
        })
        .detach();
    });

    assert_eq!(*values.lock().unwrap(), Some((0., 5.)));
    assert!(events.lock().unwrap().is_empty());
}
