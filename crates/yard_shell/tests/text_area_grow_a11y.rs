//! Exercises AccessKit `Action::SetValue` on an auto-height `yard_ui::TextArea`
//! through GPUI's real `Window::handle_a11y_action` path, verifying that
//! accessibility writes resize the text area and its AccessKit bounds in the
//! same draw without any stale-height frame.

use futures::channel::oneshot;
use gpui::{
    A11yCallbacks, Action, ActivityGuard, AnyWindowHandle, AppContext as _, Application,
    BackgroundExecutor, Bounds, Capslock, ClipboardItem, Context, CursorStyle, DispatchEventResult,
    DummyKeyboardMapper, Entity, ForegroundExecutor, GpuSpecs, HeadlessAtlas, IntoElement, Keymap,
    Menu, MenuItem, Modifiers, NoopTextSystem, OperatingSystem, ParentElement, PathPromptOptions,
    Pixels, Platform, PlatformAtlas, PlatformDispatcher, PlatformDisplay, PlatformInfo,
    PlatformInput, PlatformInputHandler, PlatformKeyboardLayout, PlatformKeyboardMapper,
    PlatformTarget, PlatformTextSystem, PlatformWindow, Point, Priority, PromptButton, PromptLevel,
    Render, RequestFrameOptions, RunnableVariant, Scene, Size, Styled, Task, ThermalState, Window,
    WindowAppearance, WindowBackgroundAppearance, WindowBounds, WindowControlArea, WindowOptions,
    WindowParams, WindowVisibility,
    accesskit::{
        Action as A11yAction, ActionData, ActionRequest, Node, NodeId, Role, TreeId, TreeUpdate,
    },
    div, px, size,
};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use std::{
    ffi::OsString,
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
use yard_ui::{TextArea, bind_text_area_keys, v_flex};

const RUN_TIMEOUT: Duration = Duration::from_secs(10);

type SharedCallbacks = Arc<Mutex<Option<A11yCallbacks>>>;
type SharedTree = Arc<Mutex<Option<TreeUpdate>>>;
type HeightLog = Arc<Mutex<Vec<Pixels>>>;
type FailureSlot = Arc<Mutex<Option<String>>>;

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
            Bounds::new(Point::default(), size(px(480.), px(900.)))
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

struct GrowA11yView {
    ref_1: Entity<TextArea>,
    ref_4: Entity<TextArea>,
    ref_5: Entity<TextArea>,
    editable: Entity<TextArea>,
    read_only: Entity<TextArea>,
    editable_heights: HeightLog,
    read_only_heights: HeightLog,
}

impl Render for GrowA11yView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let editable_heights = self.editable_heights.clone();
        let read_only_heights = self.read_only_heights.clone();
        v_flex()
            .w(px(240.))
            .gap_2()
            .child(self.ref_1.clone())
            .child(self.ref_4.clone())
            .child(self.ref_5.clone())
            .child(
                div()
                    .w(px(240.))
                    .on_children_prepainted(move |children, _, _| {
                        if let Some(first) = children.first() {
                            editable_heights
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .push(first.size.height);
                        }
                    })
                    .child(self.editable.clone()),
            )
            .child(
                div()
                    .w(px(240.))
                    .on_children_prepainted(move |children, _, _| {
                        if let Some(first) = children.first() {
                            read_only_heights
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .push(first.size.height);
                        }
                    })
                    .child(self.read_only.clone()),
            )
    }
}

fn find_multiline(tree: &TreeUpdate, label: &str) -> (NodeId, Node) {
    tree.nodes
        .iter()
        .find(|(_, node)| node.role() == Role::MultilineTextInput && node.label() == Some(label))
        .map(|(id, node)| (*id, node.clone()))
        .unwrap_or_else(|| {
            let summary: Vec<_> = tree
                .nodes
                .iter()
                .map(|(id, node)| (id, node.role(), node.label().map(str::to_owned)))
                .collect();
            panic!("missing MultilineTextInput node {label:?} in {summary:#?}")
        })
}

fn node_height(node: &Node) -> Pixels {
    let rect = node.bounds().expect("MultilineTextInput node has bounds");
    px((rect.y1 - rect.y0) as f32)
}

fn approx(actual: Pixels, expected: Pixels) -> bool {
    (f32::from(actual) - f32::from(expected)).abs() <= 0.5
}

fn check_height(actual: Pixels, expected: Pixels, label: &str) -> Result<(), String> {
    if approx(actual, expected) {
        Ok(())
    } else {
        Err(format!(
            "{label}: expected height {expected:?}, got {actual:?}"
        ))
    }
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

// TODO(gpui-deprecations): https://github.com/Riso-platform-factory/YARD/issues/199
#[allow(deprecated)]
#[test]
fn accesskit_set_value_resizes_auto_height_text_area_in_the_same_draw() {
    let dispatcher = TestA11yDispatcher::new();
    let done = Arc::new(AtomicBool::new(false));
    let a11y_callbacks: SharedCallbacks = Arc::new(Mutex::new(None));
    let latest_tree: SharedTree = Arc::new(Mutex::new(None));
    let editable_heights: HeightLog = Arc::new(Mutex::new(Vec::new()));
    let read_only_heights: HeightLog = Arc::new(Mutex::new(Vec::new()));
    let failure: FailureSlot = Arc::new(Mutex::new(None));

    let platform = Rc::new(A11yPlatform {
        background_executor: BackgroundExecutor::new(dispatcher.clone()),
        foreground_executor: ForegroundExecutor::new(dispatcher.clone()),
        text_system: Arc::new(NoopTextSystem),
        dispatcher,
        done,
        a11y_callbacks: a11y_callbacks.clone(),
        latest_tree: latest_tree.clone(),
    });

    let callbacks_for_app = a11y_callbacks.clone();
    let tree_for_app = latest_tree.clone();
    let editable_log = editable_heights.clone();
    let read_only_log = read_only_heights.clone();
    let failure_slot = failure.clone();

    Application::with_platform(platform).run(move |cx| {
        yard_ui::init(cx);
        bind_text_area_keys(cx);
        let editable_for_view = editable_log.clone();
        let read_only_for_view = read_only_log.clone();
        let open_task = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    Point::default(),
                    size(px(480.), px(900.)),
                ))),
                ..Default::default()
            },
            |window, cx| {
                let ref_1 = cx.new(|cx| TextArea::new(window, cx).label("Ref 1").rows(1));
                let ref_4 = cx.new(|cx| TextArea::new(window, cx).label("Ref 4").rows(4));
                let ref_5 = cx.new(|cx| TextArea::new(window, cx).label("Ref 5").rows(5));
                let editable = cx.new(|cx| {
                    let area: TextArea = TextArea::new(window, cx)
                        .label("Auto Message")
                        .auto_height(1, Some(5));
                    area
                });
                let read_only = cx.new(|cx| {
                    let area: TextArea = TextArea::new(window, cx)
                        .label("Read-only Auto")
                        .auto_height(1, Some(5))
                        .read_only(true);
                    area
                });
                cx.new(|_| GrowA11yView {
                    ref_1,
                    ref_4,
                    ref_5,
                    editable,
                    read_only,
                    editable_heights: editable_for_view,
                    read_only_heights: read_only_for_view,
                })
            },
        );

        cx.spawn(async move |cx| {
            let window = open_task.await.expect("open test a11y window");

            {
                let guard = callbacks_for_app.lock().unwrap_or_else(|e| e.into_inner());
                let callbacks = guard
                    .as_ref()
                    .expect("a11y_init called when opening window");
                let _ = (callbacks.activation)();
            }

            let handle = AnyWindowHandle::from(window);
            let (editable_entity, read_only_entity) = window
                .read_with(cx, |view, _| {
                    (view.editable.clone(), view.read_only.clone())
                })
                .expect("read GrowA11yView entities");

            let _ = handle.update(cx, |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });

            let run = async {
                let initial_tree = tree_for_app
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone()
                    .ok_or_else(|| "expected initial AccessKit tree".to_owned())?;
                let (_, ref_1_node) = find_multiline(&initial_tree, "Ref 1");
                let (_, ref_4_node) = find_multiline(&initial_tree, "Ref 4");
                let (_, ref_5_node) = find_multiline(&initial_tree, "Ref 5");
                let (editable_id, editable_node) = find_multiline(&initial_tree, "Auto Message");
                let (read_only_id, read_only_node) =
                    find_multiline(&initial_tree, "Read-only Auto");

                let h1 = node_height(&ref_1_node);
                let h4 = node_height(&ref_4_node);
                let h5 = node_height(&ref_5_node);
                check_height(node_height(&editable_node), h1, "initial editable node")?;
                check_height(node_height(&read_only_node), h1, "initial read-only node")?;
                if !editable_node.supports_action(A11yAction::SetValue) {
                    return Err("editable TextArea must support Action::SetValue".into());
                }
                if read_only_node.supports_action(A11yAction::SetValue) {
                    return Err("read-only TextArea must not support Action::SetValue".into());
                }

                let dispatch = |target_node: NodeId, value: &str| {
                    let guard = callbacks_for_app.lock().unwrap_or_else(|e| e.into_inner());
                    let callbacks = guard.as_ref().expect("a11y callbacks present");
                    (callbacks.action)(ActionRequest {
                        action: A11yAction::SetValue,
                        target_tree: TreeId::ROOT,
                        target_node,
                        data: Some(ActionData::Value(value.into())),
                    });
                };

                // 1. SetValue with 4 lines grows to 4 rows in a single draw.
                // 2. SetValue with 8 lines clamps at max_rows=5 in a single draw.
                // 3. SetValue with "" clears back to min_rows=1 in a single draw.
                for (step, value, expected_height) in [
                    ("SetValue 4 lines", "a\nb\nc\nd", h4),
                    ("SetValue 8 lines clamped", "1\n2\n3\n4\n5\n6\n7\n8", h5),
                    ("SetValue empty clears to min_rows", "", h1),
                ] {
                    // Settle and draw before clearing so only frames painted
                    // after SetValue starts are recorded.
                    yield_turns(cx, 4).await;
                    cx.update(|cx| {
                        let _ = handle.update(cx, |_, window, cx| {
                            window.refresh();
                            window.draw(cx).clear(cx);
                        });
                    });
                    editable_log
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clear();
                    dispatch(editable_id, value);
                    yield_turns(cx, 16).await;

                    let actual_text = cx.update(|cx| editable_entity.read(cx).text().to_owned());
                    if actual_text != value {
                        return Err(format!(
                            "{step}: expected text {value:?}, got {actual_text:?}"
                        ));
                    }

                    cx.update(|cx| {
                        let _ = handle.update(cx, |_, window, cx| {
                            window.refresh();
                            window.draw(cx).clear(cx);
                        });
                    });

                    let painted = editable_log
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    if painted.is_empty() {
                        return Err(format!("{step}: expected painted frame after SetValue"));
                    }
                    for (index, &height) in painted.iter().enumerate() {
                        check_height(
                            height,
                            expected_height,
                            &format!("{step} frame {index} (all frames: {painted:?})"),
                        )?;
                    }

                    let tree = tree_for_app
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone()
                        .ok_or_else(|| format!("{step}: missing tree update"))?;
                    let (_, updated) = find_multiline(&tree, "Auto Message");
                    if updated.value() != Some(value) {
                        return Err(format!(
                            "{step}: expected a11y value {value:?}, got {:?}",
                            updated.value()
                        ));
                    }
                    check_height(
                        node_height(&updated),
                        expected_height,
                        &format!("{step} a11y node bounds"),
                    )?;
                }

                // Read-only refuses SetValue and stays at min_rows=1.
                yield_turns(cx, 4).await;
                cx.update(|cx| {
                    let _ = handle.update(cx, |_, window, cx| {
                        window.refresh();
                        window.draw(cx).clear(cx);
                    });
                });
                read_only_log
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clear();
                dispatch(read_only_id, "blocked\nsecond\nthird");
                yield_turns(cx, 16).await;
                let ro_text = cx.update(|cx| read_only_entity.read(cx).text().to_owned());
                if !ro_text.is_empty() {
                    return Err(format!(
                        "read-only TextArea must refuse SetValue, got {ro_text:?}"
                    ));
                }
                cx.update(|cx| {
                    let _ = handle.update(cx, |_, window, cx| {
                        window.refresh();
                        window.draw(cx).clear(cx);
                    });
                });
                let ro_painted = read_only_log
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                for (index, &height) in ro_painted.iter().enumerate() {
                    check_height(height, h1, &format!("read-only frame {index}"))?;
                }

                Ok::<(), String>(())
            }
            .await;

            if let Err(error) = run {
                *failure_slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(error);
            }
            cx.update(|cx| cx.quit());
        })
        .detach();
    });

    if let Some(error) = failure.lock().unwrap_or_else(|e| e.into_inner()).take() {
        panic!("{error}");
    }
}
