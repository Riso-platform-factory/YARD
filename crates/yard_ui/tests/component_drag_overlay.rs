//! Standalone window (without YARD's shell) with two `ComponentDragSource`s.
//!
//! Exercises replacing the first source's open move menu with the second source's
//! move menu via GPUI's real `Window::handle_a11y_action` path (`Action::Click`),
//! and then via keyboard (`enter` on the second source's move button).

use futures::channel::oneshot;
use gpui::{
    A11yCallbacks, Action, ActivityGuard, AnyWindowHandle, AppContext as _, Application, Bounds,
    Capslock, ClipboardItem, Context, CursorStyle, DispatchEventResult, Entity, ForegroundExecutor,
    GpuSpecs, HeadlessAtlas, InteractiveElement, IntoElement, KeyDownEvent, KeyUpEvent, Keymap,
    Keystroke, MenuItem, Modifiers, NoopTextSystem, OperatingSystem, ParentElement,
    PathPromptOptions, Pixels, Platform, PlatformAtlas, PlatformDispatcher, PlatformDisplay,
    PlatformInfo, PlatformInput, PlatformInputHandler, PlatformKeyboardLayout, PlatformTarget,
    PlatformTextSystem, PlatformWindow, Point, Priority, PromptButton, PromptLevel, Render,
    RequestFrameOptions, Role, RunnableVariant, Scene, Size, Styled, Task, ThermalState, Window,
    WindowAppearance, WindowBackgroundAppearance, WindowBounds, WindowControlArea, WindowOptions,
    WindowParams, WindowVisibility,
    accesskit::{Action as A11yAction, ActionRequest, NodeId, TreeId, TreeUpdate},
    div, px, size,
};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use std::{
    collections::VecDeque,
    ffi::OsString,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};
use yard_ui::{
    Menu,
    drag_drop::{ComponentDragSource, ComponentDropTarget, DragPayload},
};

struct Card;

const FIRST_TARGET_LABEL: &str = "First destination";
const SECOND_TARGET_LABEL: &str = "Second destination";

type SharedCallbacks = Arc<Mutex<Option<A11yCallbacks>>>;
type SharedTree = Arc<Mutex<Option<TreeUpdate>>>;

struct InlineDispatcher {
    ui_thread: thread::ThreadId,
    queue: Mutex<VecDeque<RunnableVariant>>,
}

impl InlineDispatcher {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            ui_thread: thread::current().id(),
            queue: Mutex::new(VecDeque::new()),
        })
    }

    fn drain(&self, done: &AtomicBool) {
        let mut steps = 0usize;
        while !done.load(Ordering::Acquire) {
            let next = self
                .queue
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .pop_front();
            let Some(runnable) = next else {
                break;
            };
            steps += 1;
            assert!(steps < 100_000, "dispatcher exceeded step limit");
            let _ = runnable.run();
        }
    }
}

impl PlatformDispatcher for InlineDispatcher {
    fn is_main_thread(&self) -> bool {
        thread::current().id() == self.ui_thread
    }

    fn dispatch(&self, runnable: RunnableVariant, _priority: Priority) {
        self.queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push_back(runnable);
    }

    fn dispatch_on_main_thread(&self, runnable: RunnableVariant, _priority: Priority) {
        self.queue
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push_back(runnable);
    }

    fn dispatch_after(&self, duration: Duration, runnable: RunnableVariant) {
        if duration.is_zero() {
            self.queue
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push_back(runnable);
        }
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

struct StubWindow {
    bounds: Bounds<Pixels>,
    atlas: Arc<dyn PlatformAtlas>,
    a11y_callbacks: SharedCallbacks,
    latest_tree: SharedTree,
    input_handler: Option<PlatformInputHandler>,
}

impl HasWindowHandle for StubWindow {
    fn window_handle(
        &self,
    ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        Err(raw_window_handle::HandleError::NotSupported)
    }
}

impl HasDisplayHandle for StubWindow {
    fn display_handle(
        &self,
    ) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
        Err(raw_window_handle::HandleError::NotSupported)
    }
}

impl PlatformWindow for StubWindow {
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
        self.atlas.clone()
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
    foreground_executor: ForegroundExecutor,
    text_system: Arc<dyn PlatformTextSystem>,
    dispatcher: Arc<InlineDispatcher>,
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
    fn foreground_executor(&self) -> ForegroundExecutor {
        self.foreground_executor.clone()
    }
    fn text_system(&self) -> Arc<dyn PlatformTextSystem> {
        self.text_system.clone()
    }
    fn run(&self, on_finish_launching: Box<dyn 'static + FnOnce()>) {
        on_finish_launching();
        self.dispatcher.drain(&self.done);
        assert!(
            self.done.load(Ordering::Acquire),
            "test body did not complete"
        );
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
        Ok(Box::new(StubWindow {
            bounds: options.window_bounds.get_bounds(),
            atlas: Arc::new(HeadlessAtlas::default()),
            a11y_callbacks: self.a11y_callbacks.clone(),
            latest_tree: self.latest_tree.clone(),
            input_handler: None,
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
        unimplemented!()
    }
    fn path_for_auxiliary_executable(&self, _name: &str) -> gpui::Result<PathBuf> {
        unimplemented!()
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

struct TwoSources {
    first: Entity<ComponentDragSource<Card>>,
    second: Entity<ComponentDragSource<Card>>,
    first_target: Entity<ComponentDropTarget>,
    second_target: Entity<ComponentDropTarget>,
}

impl Render for TwoSources {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("two-sources-board")
            .size_full()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(div().w(px(180.)).h(px(80.)).child(self.first.clone()))
            .child(div().w(px(180.)).h(px(80.)).child(self.second.clone()))
            .child(self.first_target.clone())
            .child(self.second_target.clone())
    }
}

fn move_button_ids(tree: &TreeUpdate) -> Vec<NodeId> {
    tree.nodes
        .iter()
        .filter_map(|(id, node)| {
            (node.role() == Role::Button && node.label() == Some("Move to…")).then_some(*id)
        })
        .collect()
}

fn is_expanded(
    source: &Entity<ComponentDragSource<Card>>,
    window: &Window,
    cx: &gpui::App,
) -> bool {
    source
        .read(cx)
        .debug_a11y_snapshot(window, cx)
        .nodes
        .iter()
        .any(|(_, node)| {
            node.role() == Role::Button
                && node.label() == Some("Move to…")
                && node.is_expanded() == Some(true)
        })
}

fn tree_has_menu_item(tree: &TreeUpdate, label: &str) -> bool {
    tree.nodes
        .iter()
        .any(|(_, node)| node.role() == Role::MenuItem && node.label() == Some(label))
}

async fn yield_turns(cx: &mut gpui::AsyncApp, count: usize) {
    for _ in 0..count {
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

#[test]
fn standalone_two_component_drag_sources_replace_move_menu_via_a11y_and_keyboard() {
    let dispatcher = InlineDispatcher::new();
    let done = Arc::new(AtomicBool::new(false));
    let a11y_callbacks: SharedCallbacks = Arc::new(Mutex::new(None));
    let latest_tree: SharedTree = Arc::new(Mutex::new(None));

    let platform = Rc::new(A11yPlatform {
        foreground_executor: ForegroundExecutor::new(dispatcher.clone()),
        text_system: Arc::new(NoopTextSystem),
        dispatcher: dispatcher.clone(),
        done: done.clone(),
        a11y_callbacks: a11y_callbacks.clone(),
        latest_tree: latest_tree.clone(),
    });

    let failure: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let failure_out = failure.clone();
    let callbacks_for_app = a11y_callbacks.clone();
    let tree_for_app = latest_tree.clone();

    Application::with_platform(platform).run(move |cx| {
        yard_settings::init(cx);
        yard_i18n::init(cx);
        yard_ui::init(cx);

        let first_target = cx.new(|_| {
            ComponentDropTarget::new("first-dest", FIRST_TARGET_LABEL).accepts::<Card>()
        });
        let second_target = cx.new(|_| {
            ComponentDropTarget::new("second-dest", SECOND_TARGET_LABEL).accepts::<Card>()
        });
        let first = cx.new(|_| {
            ComponentDragSource::new(DragPayload::<Card>::new("card-1", "card"), |_, _, cx| {
                cx.new(|_| div_preview()).into()
            })
            .with_move_targets([first_target.clone()])
        });
        let second = cx.new(|_| {
            ComponentDragSource::new(DragPayload::<Card>::new("card-2", "card"), |_, _, cx| {
                cx.new(|_| div_preview()).into()
            })
            .with_move_targets([second_target.clone()])
        });
        let (f_src, s_src, f_tgt, s_tgt) = (
            first.clone(),
            second.clone(),
            first_target.clone(),
            second_target.clone(),
        );
        let open_task = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    Point::default(),
                    size(px(460.), px(400.)),
                ))),
                ..Default::default()
            },
            move |_, cx| {
                cx.new(|_| TwoSources {
                    first: f_src,
                    second: s_src,
                    first_target: f_tgt,
                    second_target: s_tgt,
                })
            },
        );
        cx.spawn(async move |cx| {
            let window = open_task.await.unwrap();
            let handle = AnyWindowHandle::from(window);
            let result: Result<(), String> = async {
                {
                    let guard = callbacks_for_app.lock().unwrap_or_else(|e| e.into_inner());
                    let callbacks = guard.as_ref().expect("a11y_init called");
                    let _ = (callbacks.activation)();
                }
                let draw_and_settle = async |cx: &mut gpui::AsyncApp| {
                    for _ in 0..3 {
                        cx.update(|cx| {
                            handle
                                .update(cx, |_, window, cx| {
                                    window.simulate_next_frame(cx);
                                    window.refresh();
                                    window.draw(cx).clear(cx);
                                })
                                .unwrap();
                        });
                        yield_turns(cx, 4).await;
                    }
                };
                draw_and_settle(cx).await;

                let initial_tree = tree_for_app
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone()
                    .expect("initial a11y tree");
                let buttons = move_button_ids(&initial_tree);
                if buttons.len() != 2 {
                    return Err(format!("expected 2 Move to… buttons, got {}", buttons.len()));
                }
                let (first_btn_id, second_btn_id) = (buttons[0], buttons[1]);

                let click_a11y = |target_node: NodeId| {
                    let guard = callbacks_for_app.lock().unwrap_or_else(|e| e.into_inner());
                    let callbacks = guard.as_ref().expect("a11y callbacks");
                    (callbacks.action)(ActionRequest {
                        action: A11yAction::Click,
                        target_tree: TreeId::ROOT,
                        target_node,
                        data: None,
                    });
                };

                // 1. Open first source's move menu via its accessibility action.
                click_a11y(first_btn_id);
                yield_turns(cx, 8).await;
                draw_and_settle(cx).await;
                cx.update(|cx| {
                    handle
                        .update(cx, |_, window, cx| {
                            assert!(
                                is_expanded(&first, window, cx),
                                "precondition: first move menu must be open"
                            );
                            assert!(!is_expanded(&second, window, cx));
                        })
                        .unwrap();
                });

                // 2. Open second source's move menu by accessibility action in one update.
                click_a11y(second_btn_id);
                yield_turns(cx, 8).await;
                draw_and_settle(cx).await;
                let after_a11y = tree_for_app
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone()
                    .expect("tree after a11y open");
                let check_second = |phase: &str, tree: &TreeUpdate, cx: &mut gpui::AsyncApp| {
                    let mut err = None;
                    cx.update(|cx| {
                        handle
                            .update(cx, |_, window, cx| {
                                if is_expanded(&first, window, cx) {
                                    err = Some(format!("{phase}: first move menu is still expanded"));
                                } else if !is_expanded(&second, window, cx) {
                                    err = Some(format!("{phase}: second move menu is not expanded"));
                                } else if !tree_has_menu_item(tree, SECOND_TARGET_LABEL) {
                                    err = Some(format!(
                                        "{phase}: second menu ({SECOND_TARGET_LABEL}) is not drawn in the a11y tree"
                                    ));
                                } else if tree_has_menu_item(tree, FIRST_TARGET_LABEL) {
                                    err = Some(format!(
                                        "{phase}: first menu ({FIRST_TARGET_LABEL}) is still drawn in the a11y tree"
                                    ));
                                } else if Menu::a11y_nodes(window, cx).is_none() {
                                    err = Some(format!("{phase}: Menu::a11y_nodes is None"));
                                } else if window.focused(cx).is_none() {
                                    err = Some(format!("{phase}: second menu did not receive focus"));
                                }
                            })
                            .unwrap();
                    });
                    err
                };
                if let Some(err) = check_second("a11y", &after_a11y, cx) {
                    return Err(err);
                }

                // 3. Reopen first source's menu, then open second source's menu by keyboard (tab + enter).
                click_a11y(first_btn_id);
                yield_turns(cx, 8).await;
                draw_and_settle(cx).await;
                cx.update(|cx| {
                    handle
                        .update(cx, |_, window, cx| {
                            let escape = Keystroke::parse("escape").unwrap();
                            window.dispatch_event(
                                PlatformInput::KeyDown(KeyDownEvent {
                                    keystroke: escape.clone(),
                                    is_held: false,
                                    prefer_character_input: false,
                                }),
                                cx,
                            );
                            window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke: escape }), cx);
                        })
                        .unwrap();
                });
                draw_and_settle(cx).await;
                cx.update(|cx| {
                    handle
                        .update(cx, |_, window, cx| {
                            let tab = Keystroke::parse("tab").unwrap();
                            window.dispatch_event(
                                PlatformInput::KeyDown(KeyDownEvent {
                                    keystroke: tab.clone(),
                                    is_held: false,
                                    prefer_character_input: false,
                                }),
                                cx,
                            );
                            window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke: tab }), cx);
                        })
                        .unwrap();
                });
                draw_and_settle(cx).await;
                // Close the first menu with escape, tab to the second trigger, and open it with enter.
                let press = |key: &'static str, cx: &mut gpui::AsyncApp| {
                    cx.update(|cx| {
                        handle
                            .update(cx, |_, window, cx| {
                                let stroke = Keystroke::parse(key).unwrap();
                                window.dispatch_event(
                                    PlatformInput::KeyDown(KeyDownEvent {
                                        keystroke: stroke.clone(),
                                        is_held: false,
                                        prefer_character_input: false,
                                    }),
                                    cx,
                                );
                                window.dispatch_event(
                                    PlatformInput::KeyUp(KeyUpEvent { keystroke: stroke }),
                                    cx,
                                );
                            })
                            .unwrap();
                    });
                };
                press("enter", cx);
                draw_and_settle(cx).await;
                let after_kb = tree_for_app
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone()
                    .expect("tree after keyboard open");
                if let Some(err) = check_second("keyboard", &after_kb, cx) {
                    return Err(err);
                }
                Ok(())
            }
            .await;
            if let Err(err) = result {
                *failure_out.lock().unwrap_or_else(|e| e.into_inner()) = Some(err);
            }
            cx.update(|cx| cx.quit());
        })
        .detach();
    });

    if let Some(err) = failure.lock().unwrap_or_else(|e| e.into_inner()).take() {
        panic!("{err}");
    }
}

struct EmptyPreview;
impl Render for EmptyPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().child("Preview")
    }
}
fn div_preview() -> EmptyPreview {
    EmptyPreview
}

// In a standalone window without YARD's shell, focus on a control outside
// the ComponentDragSource subtree before opening its move menu must be restored
// when the window is deactivated.
#[gpui::test]
fn standalone_drag_source_deactivation_restores_outside_focus(cx: &mut gpui::TestAppContext) {
    struct StandaloneHost {
        outside: gpui::FocusHandle,
        source: Entity<ComponentDragSource<Card>>,
    }
    impl Render for StandaloneHost {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .id("standalone-host")
                .size_full()
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(
                    div()
                        .id("standalone-outside")
                        .debug_selector(|| "standalone-outside".into())
                        .track_focus(&self.outside)
                        .w(px(120.))
                        .h(px(28.))
                        .child("Outside"),
                )
                .child(div().w(px(180.)).h(px(80.)).child(self.source.clone()))
        }
    }

    let (outside, source) = cx.update(|cx| {
        yard_settings::init(cx);
        yard_i18n::init(cx);
        yard_ui::init(cx);
        let target = cx.new(|_| {
            ComponentDropTarget::new("standalone-dest", FIRST_TARGET_LABEL).accepts::<Card>()
        });
        let source = cx.new(|_| {
            ComponentDragSource::new(
                DragPayload::<Card>::new("standalone-card", "card"),
                |_, _, cx| cx.new(|_| div_preview()).into(),
            )
            .with_move_targets([target])
        });
        let outside = cx.focus_handle().tab_stop(true);
        (outside, source)
    });
    let outside_for_view = outside.clone();
    let window = cx.open_window(size(px(460.), px(280.)), move |_, _| StandaloneHost {
        outside: outside_for_view,
        source,
    });
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, cx| {
        window.activate_window();
        outside.focus(window, cx);
        window.refresh();
        window.draw(cx).clear(cx);
    });
    visual.run_until_parked();
    assert_eq!(
        visual.update(|window, cx| window.focused(cx)),
        Some(outside.clone()),
        "precondition: outside control is focused"
    );

    let button_bounds = visual
        .debug_bounds("component-drag-source")
        .expect("drag source drawn");
    // Open the move menu by clicking the left-aligned Move to… button directly below the drag surface.
    let move_btn_pt = gpui::point(
        button_bounds.left() + px(24.),
        button_bounds.bottom() + px(15.),
    );
    visual.simulate_click(move_btn_pt, Modifiers::default());
    visual.run_until_parked();
    visual.update(|window, cx| {
        window.simulate_next_frame(cx);
        window.refresh();
        window.draw(cx).clear(cx);
    });
    visual.run_until_parked();
    assert!(
        visual.update(|window, cx| Menu::a11y_nodes(window, cx).is_some()),
        "precondition: move menu is open"
    );
    assert_ne!(
        visual.update(|window, cx| window.focused(cx)),
        Some(outside.clone()),
        "precondition: focus moved into move menu"
    );

    visual.deactivate_window();
    visual.run_until_parked();
    visual.update(|window, cx| {
        window.simulate_next_frame(cx);
        window.refresh();
        window.draw(cx).clear(cx);
    });
    visual.run_until_parked();
    assert!(
        visual.update(|window, cx| Menu::a11y_nodes(window, cx).is_none()),
        "move menu must close on deactivation"
    );
    assert_eq!(
        visual.update(|window, cx| window.focused(cx)),
        Some(outside),
        "deactivation must restore focus to the control outside the drag source"
    );
}
