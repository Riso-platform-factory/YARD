//! Exercises AccessKit `Action::Click` on `yard_ui::Button` and
//! `yard_ui::IconButton` through GPUI's real `Window::handle_a11y_action` path,
//! including buttons scrolled outside a scroll area's viewport and disabled
//! buttons.

use futures::channel::oneshot;
use gpui::{
    A11yCallbacks, Action, ActivityGuard, AnyWindowHandle, App, AppContext as _, Application,
    BackgroundExecutor, Bounds, Capslock, ClipboardItem, Context, CursorStyle, DispatchEventResult,
    DummyKeyboardMapper, ForegroundExecutor, GpuSpecs, HeadlessAtlas, InteractiveElement,
    IntoElement, Keymap, Menu, MenuItem, Modifiers, NoopTextSystem, OperatingSystem, ParentElement,
    PathPromptOptions, Pixels, Platform, PlatformAtlas, PlatformDispatcher, PlatformDisplay,
    PlatformInfo, PlatformInput, PlatformInputHandler, PlatformKeyboardLayout,
    PlatformKeyboardMapper, PlatformTarget, PlatformTextSystem, PlatformWindow, Point, Priority,
    PromptButton, PromptLevel, Render, RequestFrameOptions, RunnableVariant, Scene, Size,
    StatefulInteractiveElement, Styled, Task, ThermalState, Window, WindowAppearance,
    WindowBackgroundAppearance, WindowBounds, WindowControlArea, WindowOptions, WindowParams,
    WindowVisibility,
    accesskit::{Action as A11yAction, ActionRequest, Node, NodeId, Role, TreeId, TreeUpdate},
    div, px, size,
};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use std::{
    collections::BTreeMap,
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
use yard_ui::{Button, IconButton, IconName, Switch, v_flex};

const VIEWPORT_HEIGHT: f32 = 160.;
const RUN_TIMEOUT: Duration = Duration::from_secs(10);

type SharedCallbacks = Arc<Mutex<Option<A11yCallbacks>>>;
type SharedTree = Arc<Mutex<Option<TreeUpdate>>>;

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
            Bounds::new(Point::default(), size(px(360.), px(VIEWPORT_HEIGHT)))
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

#[derive(Clone, Default)]
struct ClickCounts {
    visible_button: Arc<AtomicUsize>,
    visible_disabled_button_before: Arc<AtomicUsize>,
    visible_disabled_button_after: Arc<AtomicUsize>,
    visible_icon: Arc<AtomicUsize>,
    visible_disabled_icon_before: Arc<AtomicUsize>,
    visible_disabled_icon_after: Arc<AtomicUsize>,
    offscreen_switch: Arc<AtomicUsize>,
    offscreen_button: Arc<AtomicUsize>,
    offscreen_disabled_button_before: Arc<AtomicUsize>,
    offscreen_disabled_button_after: Arc<AtomicUsize>,
    offscreen_icon: Arc<AtomicUsize>,
    offscreen_disabled_icon_before: Arc<AtomicUsize>,
    offscreen_disabled_icon_after: Arc<AtomicUsize>,
}

struct ScrollButtonsView {
    counts: ClickCounts,
}

impl Render for ScrollButtonsView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let inc = |counter: &Arc<AtomicUsize>| {
            let counter = counter.clone();
            move |_: &mut Window, _: &mut App| {
                counter.fetch_add(1, Ordering::SeqCst);
            }
        };
        let offscreen_switch = self.counts.offscreen_switch.clone();

        div()
            .id("a11y-scroll-viewport")
            .w_full()
            .h(px(VIEWPORT_HEIGHT))
            .overflow_y_scroll()
            .child(
                v_flex()
                    .w_full()
                    .gap_1()
                    .child(
                        Button::new("visible-button", "Visible")
                            .aria_label("Visible button")
                            .on_click(inc(&self.counts.visible_button)),
                    )
                    .child(
                        Button::new("visible-disabled-a", "Disabled A")
                            .aria_label("Visible disabled button before")
                            .disabled(true)
                            .on_click(inc(&self.counts.visible_disabled_button_before)),
                    )
                    .child(
                        Button::new("visible-disabled-b", "Disabled B")
                            .aria_label("Visible disabled button after")
                            .on_click(inc(&self.counts.visible_disabled_button_after))
                            .disabled(true),
                    )
                    .child(
                        IconButton::new("visible-icon", IconName::Check)
                            .aria_label("Visible icon")
                            .on_click(inc(&self.counts.visible_icon)),
                    )
                    .child(
                        IconButton::new("visible-icon-disabled-a", IconName::Check)
                            .aria_label("Visible disabled icon before")
                            .disabled(true)
                            .on_click(inc(&self.counts.visible_disabled_icon_before)),
                    )
                    .child(
                        IconButton::new("visible-icon-disabled-b", IconName::Check)
                            .aria_label("Visible disabled icon after")
                            .on_click(inc(&self.counts.visible_disabled_icon_after))
                            .disabled(true),
                    )
                    .child(div().w_full().h(px(320.)).flex_none())
                    .child(
                        Switch::new("offscreen-switch", "Offscreen switch", false).on_toggle(
                            move |_, _, _| {
                                offscreen_switch.fetch_add(1, Ordering::SeqCst);
                            },
                        ),
                    )
                    .child(
                        Button::new("offscreen-button", "Offscreen")
                            .aria_label("Offscreen button")
                            .on_click(inc(&self.counts.offscreen_button)),
                    )
                    .child(
                        Button::new("offscreen-disabled-a", "Offscreen Disabled A")
                            .aria_label("Offscreen disabled button before")
                            .disabled(true)
                            .on_click(inc(&self.counts.offscreen_disabled_button_before)),
                    )
                    .child(
                        Button::new("offscreen-disabled-b", "Offscreen Disabled B")
                            .aria_label("Offscreen disabled button after")
                            .on_click(inc(&self.counts.offscreen_disabled_button_after))
                            .disabled(true),
                    )
                    .child(
                        IconButton::new("offscreen-icon", IconName::Check)
                            .aria_label("Offscreen icon")
                            .on_click(inc(&self.counts.offscreen_icon)),
                    )
                    .child(
                        IconButton::new("offscreen-icon-disabled-a", IconName::Check)
                            .aria_label("Offscreen disabled icon before")
                            .disabled(true)
                            .on_click(inc(&self.counts.offscreen_disabled_icon_before)),
                    )
                    .child(
                        IconButton::new("offscreen-icon-disabled-b", IconName::Check)
                            .aria_label("Offscreen disabled icon after")
                            .on_click(inc(&self.counts.offscreen_disabled_icon_after))
                            .disabled(true),
                    ),
            )
    }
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

// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
#[test]
fn accesskit_click_activates_offscreen_buttons_and_ignores_disabled_buttons() {
    let dispatcher = TestA11yDispatcher::new();
    let done = Arc::new(AtomicBool::new(false));
    let a11y_callbacks: SharedCallbacks = Arc::new(Mutex::new(None));
    let latest_tree: SharedTree = Arc::new(Mutex::new(None));
    let counts = ClickCounts::default();

    let platform = Rc::new(A11yPlatform {
        background_executor: BackgroundExecutor::new(dispatcher.clone()),
        foreground_executor: ForegroundExecutor::new(dispatcher.clone()),
        text_system: Arc::new(NoopTextSystem),
        dispatcher,
        done,
        a11y_callbacks: a11y_callbacks.clone(),
        latest_tree: latest_tree.clone(),
    });

    let recorded_bounds: Arc<Mutex<BTreeMap<&'static str, (f64, f64)>>> =
        Arc::new(Mutex::new(BTreeMap::new()));

    let counts_for_app = counts.clone();
    let callbacks_for_app = a11y_callbacks.clone();
    let tree_for_app = latest_tree.clone();
    let bounds_for_app = recorded_bounds.clone();

    Application::with_platform(platform).run(move |cx| {
        yard_ui::init(cx);
        let open_task = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    Point::default(),
                    size(px(360.), px(VIEWPORT_HEIGHT)),
                ))),
                ..Default::default()
            },
            |_, cx| {
                cx.new(|_| ScrollButtonsView {
                    counts: counts_for_app,
                })
            },
        );
        cx.spawn(async move |cx| {
            let window = open_task.await.expect("open test a11y window");

            // Activate accessibility so GPUI builds the AccessKit tree and registers
            // per-node action listeners during paint.
            {
                let guard = callbacks_for_app.lock().unwrap_or_else(|e| e.into_inner());
                let callbacks = guard
                    .as_ref()
                    .expect("a11y_init called when opening window");
                let _ = (callbacks.activation)();
            }

            let _ = AnyWindowHandle::from(window).update(cx, |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
                assert!(
                    window.is_a11y_active(),
                    "accessibility must be active after activation callback and draw"
                );
            });

            let tree = tree_for_app
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
                .expect("drawing with a11y active publishes an AccessKit TreeUpdate");

            let targets = [
                ("visible_button", Role::Button, "Visible button"),
                (
                    "visible_disabled_button_before",
                    Role::Button,
                    "Visible disabled button before",
                ),
                (
                    "visible_disabled_button_after",
                    Role::Button,
                    "Visible disabled button after",
                ),
                ("visible_icon", Role::Button, "Visible icon"),
                (
                    "visible_disabled_icon_before",
                    Role::Button,
                    "Visible disabled icon before",
                ),
                (
                    "visible_disabled_icon_after",
                    Role::Button,
                    "Visible disabled icon after",
                ),
                ("offscreen_switch", Role::Switch, "Offscreen switch"),
                ("offscreen_button", Role::Button, "Offscreen button"),
                (
                    "offscreen_disabled_button_before",
                    Role::Button,
                    "Offscreen disabled button before",
                ),
                (
                    "offscreen_disabled_button_after",
                    Role::Button,
                    "Offscreen disabled button after",
                ),
                ("offscreen_icon", Role::Button, "Offscreen icon"),
                (
                    "offscreen_disabled_icon_before",
                    Role::Button,
                    "Offscreen disabled icon before",
                ),
                (
                    "offscreen_disabled_icon_after",
                    Role::Button,
                    "Offscreen disabled icon after",
                ),
            ];

            let mut node_ids = Vec::with_capacity(targets.len());
            {
                let mut bounds_map = bounds_for_app.lock().unwrap_or_else(|e| e.into_inner());
                for (key, role, label) in targets {
                    let (node_id, node) = find_node(&tree, role, label);
                    let rect = node
                        .bounds()
                        .unwrap_or_else(|| panic!("node {label:?} has bounds"));
                    bounds_map.insert(key, (rect.y0, rect.y1));
                    node_ids.push(node_id);
                }
            }

            // Dispatch AccessKit Action::Click to every target node through GPUI's
            // real a11y action channel.
            {
                let guard = callbacks_for_app.lock().unwrap_or_else(|e| e.into_inner());
                let callbacks = guard.as_ref().expect("a11y callbacks present");
                for target_node in node_ids {
                    (callbacks.action)(ActionRequest {
                        action: A11yAction::Click,
                        target_tree: TreeId::ROOT,
                        target_node,
                        data: None,
                    });
                }
            }

            // Yield across foreground turns so Window's action_receiver task handles
            // every queued ActionRequest before quitting the loop.
            cx.update(|cx| {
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
                    cx.update(|cx| cx.quit());
                })
                .detach();
            });
        })
        .detach();
    });

    let bounds = recorded_bounds.lock().unwrap_or_else(|e| e.into_inner());
    for key in [
        "offscreen_switch",
        "offscreen_button",
        "offscreen_disabled_button_before",
        "offscreen_disabled_button_after",
        "offscreen_icon",
        "offscreen_disabled_icon_before",
        "offscreen_disabled_icon_after",
    ] {
        let (y0, _) = bounds[key];
        assert!(
            y0 > f64::from(VIEWPORT_HEIGHT),
            "{key} must lie below the {VIEWPORT_HEIGHT}px scroll viewport, got y0={y0}"
        );
    }

    // Sanity check: Switch already handles Action::Click directly offscreen.
    assert_eq!(
        counts.offscreen_switch.load(Ordering::SeqCst),
        1,
        "Switch should activate once on offscreen Action::Click"
    );

    // Visible enabled buttons must activate exactly once (no double invocation).
    assert_eq!(
        counts.visible_button.load(Ordering::SeqCst),
        1,
        "visible Button must activate once on Action::Click"
    );
    assert_eq!(
        counts.visible_icon.load(Ordering::SeqCst),
        1,
        "visible IconButton must activate once on Action::Click"
    );

    // Disabled Button and IconButton must do nothing regardless of scroll position
    // or builder ordering (.disabled(true).on_click(...) vs .on_click(...).disabled(true)).
    assert_eq!(
        counts.visible_disabled_button_before.load(Ordering::SeqCst),
        0,
        "visible disabled Button (.disabled before .on_click) must not activate"
    );
    assert_eq!(
        counts.visible_disabled_button_after.load(Ordering::SeqCst),
        0,
        "visible disabled Button (.on_click before .disabled) must not activate"
    );
    assert_eq!(
        counts.visible_disabled_icon_before.load(Ordering::SeqCst),
        0,
        "visible disabled IconButton (.disabled before .on_click) must not activate"
    );
    assert_eq!(
        counts.visible_disabled_icon_after.load(Ordering::SeqCst),
        0,
        "visible disabled IconButton (.on_click before .disabled) must not activate"
    );
    assert_eq!(
        counts
            .offscreen_disabled_button_before
            .load(Ordering::SeqCst),
        0,
        "offscreen disabled Button (.disabled before .on_click) must not activate"
    );
    assert_eq!(
        counts
            .offscreen_disabled_button_after
            .load(Ordering::SeqCst),
        0,
        "offscreen disabled Button (.on_click before .disabled) must not activate"
    );
    assert_eq!(
        counts.offscreen_disabled_icon_before.load(Ordering::SeqCst),
        0,
        "offscreen disabled IconButton (.disabled before .on_click) must not activate"
    );
    assert_eq!(
        counts.offscreen_disabled_icon_after.load(Ordering::SeqCst),
        0,
        "offscreen disabled IconButton (.on_click before .disabled) must not activate"
    );

    // Offscreen enabled Button and IconButton must each activate once via Action::Click.
    assert_eq!(
        (
            counts.offscreen_button.load(Ordering::SeqCst),
            counts.offscreen_icon.load(Ordering::SeqCst),
        ),
        (1, 1),
        "offscreen (Button, IconButton) must each activate once on Action::Click even when clipped by a scroll area"
    );
}
