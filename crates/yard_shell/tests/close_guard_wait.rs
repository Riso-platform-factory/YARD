#[allow(dead_code)]
#[path = "../../yard_ui/tests/support/a11y.rs"]
mod a11y;

use futures::{FutureExt as _, channel::oneshot};
use gpui::{
    AnyWindowHandle, App, Bounds, DevicePixels, Font, FontId, FontMetrics, FontRun, GlyphId,
    LineLayout, Modifiers, NoopTextSystem, Pixels, PlatformTextSystem, PromptLevel,
    RenderGlyphParams, Result, Role, Size, TestAppContext, TestDispatcher, TextRenderingMode,
    VisualTestContext, WindowHandle, WindowOptions, point, px, size,
};
use serde_json::json;
use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    collections::BTreeMap,
    fs,
    rc::Rc,
    sync::{Arc, Mutex},
    time::Duration,
};
use yard_log_capture::Trace;
use yard_settings::WriteOutcome;
use yard_shell::{
    CloseDecision, CloseOutcome, Extension, FocusToast, Prompt, Quit, Shell, bind_default_keys,
    handle_quit, has_toast, new_shell, toast_waiting_count,
};
use yard_ui::{Toast, ToastKind};

yard_log_capture::install_before_main!();

const WAIT_NOTICE_DELAY: Duration = Duration::from_secs(5);
const TOAST_LIFETIME: Duration = Duration::from_secs(10);

const CLOSE_TEXT_EN: &str = "notes has not finished yet. The window closes when it has.";
const QUIT_TEXT_EN: &str = "notes has not finished yet. The application quits when it has.";
const CLOSE_BUTTON_EN: &str = "Close Anyway";
const QUIT_BUTTON_EN: &str = "Quit Anyway";

const CLOSE_TEXT_VI: &str = "notes chưa xong. Cửa sổ sẽ đóng khi xong.";
const QUIT_TEXT_VI: &str = "notes chưa xong. Ứng dụng sẽ thoát khi xong.";
const CLOSE_BUTTON_VI: &str = "Vẫn đóng";
const QUIT_BUTTON_VI: &str = "Vẫn thoát";

#[derive(Clone, Default)]
struct RecordingTextSystem {
    lines: Arc<Mutex<Vec<String>>>,
}

impl RecordingTextSystem {
    fn clear(&self, cx: &TestAppContext) {
        self.lines.lock().unwrap_or_else(|e| e.into_inner()).clear();
        cx.read(|cx| cx.text_system().add_fonts(vec![]).unwrap());
    }

    fn snapshot(&self) -> Vec<String> {
        self.lines.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl PlatformTextSystem for RecordingTextSystem {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> Result<()> {
        NoopTextSystem.add_fonts(fonts)
    }

    fn all_font_names(&self) -> Vec<String> {
        NoopTextSystem.all_font_names()
    }

    fn font_id(&self, descriptor: &Font) -> Result<FontId> {
        NoopTextSystem.font_id(descriptor)
    }

    fn font_metrics(&self, font_id: FontId) -> FontMetrics {
        NoopTextSystem.font_metrics(font_id)
    }

    fn typographic_bounds(&self, font_id: FontId, glyph_id: GlyphId) -> Result<Bounds<f32>> {
        NoopTextSystem.typographic_bounds(font_id, glyph_id)
    }

    fn advance(&self, font_id: FontId, glyph_id: GlyphId) -> Result<Size<f32>> {
        NoopTextSystem.advance(font_id, glyph_id)
    }

    fn glyph_for_char(&self, font_id: FontId, ch: char) -> Option<GlyphId> {
        NoopTextSystem.glyph_for_char(font_id, ch)
    }

    fn glyph_raster_bounds(&self, params: &RenderGlyphParams) -> Result<Bounds<DevicePixels>> {
        NoopTextSystem.glyph_raster_bounds(params)
    }

    fn rasterize_glyph(
        &self,
        params: &RenderGlyphParams,
        raster_bounds: Bounds<DevicePixels>,
    ) -> Result<(Size<DevicePixels>, Vec<u8>)> {
        NoopTextSystem.rasterize_glyph(params, raster_bounds)
    }

    fn layout_line(&self, text: &str, font_size: Pixels, runs: &[FontRun]) -> LineLayout {
        self.lines
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(text.to_owned());
        NoopTextSystem.layout_line(text, font_size, runs)
    }

    fn recommended_rendering_mode(&self, font_id: FontId, font_size: Pixels) -> TextRenderingMode {
        NoopTextSystem.recommended_rendering_mode(font_id, font_size)
    }
}

fn app_quit_completed(trace: &Trace) -> bool {
    let groups: BTreeMap<u64, String> = trace
        .groups()
        .into_iter()
        .map(|group| (group.id, group.name))
        .collect();
    let last = trace.lines().into_iter().rev().find(|line| {
        line.target.starts_with("yard_shell")
            && line.level != tracing::Level::TRACE
            && line
                .group
                .and_then(|id| groups.get(&id))
                .is_some_and(|name| name == "app-quit")
    });
    last.is_some_and(|line| {
        matches!(line.level, tracing::Level::DEBUG | tracing::Level::INFO)
            && line.message == "quitting"
    })
}

fn app_quit_lines(trace: &Trace) -> Vec<String> {
    let groups: BTreeMap<u64, String> = trace
        .groups()
        .into_iter()
        .map(|group| (group.id, group.name))
        .collect();
    trace
        .lines()
        .iter()
        .filter(|line| {
            line.target.starts_with("yard_shell")
                && line.level != tracing::Level::TRACE
                && line
                    .group
                    .and_then(|id| groups.get(&id))
                    .is_some_and(|name| name == "app-quit")
        })
        .map(|line| format!("{} {}", line.level, line.message))
        .collect()
}

struct Harness {
    cx: TestAppContext,
    recorder: RecordingTextSystem,
    _settings_dir: Option<tempfile::TempDir>,
}

impl Harness {
    fn new() -> Self {
        Self::build(false)
    }

    fn with_settings() -> Self {
        Self::build(true)
    }

    fn build(load_settings: bool) -> Self {
        let recorder = RecordingTextSystem::default();
        let cx = TestAppContext::build_with_text_system(
            TestDispatcher::new(0),
            None,
            Arc::new(recorder.clone()),
        );
        let settings_dir = if load_settings {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("settings.json");
            fs::write(&path, "{}\n").unwrap();
            cx.update(|cx| {
                yard_settings::init(cx);
                yard_settings::load(cx, path);
            });
            Some(dir)
        } else {
            cx.update(yard_settings::init);
            None
        };
        cx.update(move |cx| {
            yard_i18n::init(cx);
            yard_i18n::set_system_locale_for_tests(cx, Some("en"));
            yard_ui::init(cx);
            cx.set_reduce_motion(true);
            bind_default_keys(cx);
            handle_quit(cx);
        });
        Self {
            cx,
            recorder,
            _settings_dir: settings_dir,
        }
    }

    fn open_window(&mut self) -> (WindowHandle<Shell>, VisualTestContext) {
        let open = self
            .cx
            .update(|cx| cx.open_window(WindowOptions::default(), new_shell));
        let slot = Rc::new(RefCell::new(None));
        let out = slot.clone();
        self.cx.update(|cx| {
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(open.await);
            })
            .detach();
        });
        self.cx.run_until_parked();
        let window = slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap();
        self.cx
            .simulate_window_resize(window.into(), size(px(800.), px(600.)));
        let mut visual = VisualTestContext::from_window(window.into(), &self.cx);
        visual.simulate_accessibility_activation();
        visual.update(|window, _| window.activate_window());
        // Keep the pointer away from the bottom-centered toast so hover never pauses its timer.
        visual.simulate_mouse_move(point(px(10.), px(10.)), None, Modifiers::default());
        self.draw(window);
        (window, visual)
    }

    fn draw(&mut self, window: WindowHandle<Shell>) {
        if AnyWindowHandle::from(window)
            .update(&mut self.cx, |_, window, cx| {
                window.simulate_next_frame(cx);
                window.refresh();
                let _ = window.draw(cx);
            })
            .is_ok()
        {
            self.cx.run_until_parked();
        }
    }

    fn snapshot_text(&mut self, window: WindowHandle<Shell>) -> Vec<String> {
        self.recorder.clear(&self.cx);
        self.draw(window);
        self.recorder.snapshot()
    }

    fn alert_texts(&mut self, visual: &mut VisualTestContext) -> Vec<String> {
        let tree = a11y::draw_active_tree(visual);
        tree.nodes
            .iter()
            .filter(|(_, node)| node.role() == Role::Alert)
            .filter_map(|(_, node)| node.label().or(node.value()).map(str::to_owned))
            .collect()
    }

    fn assert_wait_toast(
        &mut self,
        window: WindowHandle<Shell>,
        visual: &mut VisualTestContext,
        message: &str,
        button: &str,
    ) {
        self.draw(window);
        assert!(self.has_toast(window), "expected close-wait toast");
        assert_eq!(self.waiting_count(window), 0);
        assert_eq!(self.alert_texts(visual), vec![message]);
        let drawn = self.snapshot_text(window);
        assert!(
            drawn.iter().any(|line| line == button),
            "expected button {button:?} in drawn text {drawn:?}"
        );
    }

    fn has_toast(&mut self, window: WindowHandle<Shell>) -> bool {
        AnyWindowHandle::from(window)
            .update(&mut self.cx, |_, window, cx| has_toast(window, cx))
            .unwrap()
    }

    fn waiting_count(&mut self, window: WindowHandle<Shell>) -> usize {
        AnyWindowHandle::from(window)
            .update(&mut self.cx, |_, window, cx| {
                toast_waiting_count(window, cx)
            })
            .unwrap()
    }

    fn activate(&mut self, window: WindowHandle<Shell>) {
        window
            .update(&mut self.cx, |_, window, _| window.activate_window())
            .unwrap();
        self.cx.run_until_parked();
    }

    fn active_window(&self) -> Option<AnyWindowHandle> {
        self.cx.read(|cx| cx.active_window())
    }

    fn window_count(&self) -> usize {
        self.cx.read(|cx| cx.windows().len())
    }

    fn advance(&mut self, duration: Duration) {
        self.cx.executor().advance_clock(duration);
        self.cx.run_until_parked();
    }

    fn request_close(&self, window: WindowHandle<Shell>) {
        let mut visual = VisualTestContext::from_window(window.into(), &self.cx);
        assert!(!visual.simulate_close());
        visual.run_until_parked();
    }

    fn dispatch_quit(&self) {
        self.cx.update(|cx| cx.dispatch_action(&Quit));
        self.cx.run_until_parked();
    }

    fn click_selector(
        &mut self,
        window: WindowHandle<Shell>,
        visual: &mut VisualTestContext,
        selector: &'static str,
    ) {
        self.draw(window);
        let bounds = visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing selector {selector}"));
        visual.simulate_click(bounds.center(), Modifiers::default());
        self.cx.run_until_parked();
    }

    fn press_toast_action(&mut self, window: WindowHandle<Shell>, visual: &mut VisualTestContext) {
        assert!(
            self.has_toast(window),
            "expected toast before pressing action"
        );
        self.draw(window);
        visual.update(|window, cx| {
            window.dispatch_action(Box::new(FocusToast), cx);
        });
        self.draw(window);
        visual.simulate_keystrokes("enter");
        self.cx.run_until_parked();
    }

    fn set_locale(&mut self, tag: &str) {
        let task = self
            .cx
            .update(|cx| yard_settings::write_value(cx, "language", "locale", json!(tag)));
        self.cx.run_until_parked();
        assert_eq!(task.now_or_never(), Some(WriteOutcome::Written));
        self.cx
            .read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), tag));
    }

    fn update_app<R>(&mut self, f: impl FnOnce(&mut App) -> R) -> R {
        self.cx.update(f)
    }
}

#[derive(Clone, Default)]
struct WaitQueue {
    senders: Rc<RefCell<Vec<oneshot::Sender<bool>>>>,
    after_await: Rc<Cell<usize>>,
}

impl WaitQueue {
    fn next_wait(&self, cx: &App) -> gpui::Task<bool> {
        let (tx, rx) = oneshot::channel::<bool>();
        self.senders.borrow_mut().push(tx);
        let after = self.after_await.clone();
        cx.spawn(async move |_| {
            let result = rx.await.unwrap_or(false);
            after.set(after.get() + 1);
            result
        })
    }

    fn resolve_next(&self, allow: bool, h: &mut Harness) {
        let tx = self.senders.borrow_mut().remove(0);
        tx.send(allow).expect("wait task was dropped");
        h.cx.run_until_parked();
    }

    fn has_pending(&self) -> bool {
        !self.senders.borrow().is_empty()
    }

    fn after_await_count(&self) -> usize {
        self.after_await.get()
    }
}

fn register_waiting_guard(h: &mut Harness, name: &'static str) -> WaitQueue {
    let queue = WaitQueue::default();
    let in_guard = queue.clone();
    h.update_app(move |cx| {
        let ext = Extension::new(cx, name).unwrap();
        ext.on_close_request(cx, move |_, _, cx| {
            CloseDecision::Wait(in_guard.next_wait(cx))
        });
    });
    queue
}

fn save_prompt() -> Prompt {
    Prompt::new(
        PromptLevel::Warning,
        "Save changes?",
        &["Save", "Don't Save", "Cancel"],
    )
}

#[test]
fn close_wait_shows_toast_after_five_seconds_and_keeps_window_open() {
    let mut h = Harness::new();
    let waits = register_waiting_guard(&mut h, "notes");
    let (window, mut visual) = h.open_window();

    h.request_close(window);
    assert!(waits.has_pending());
    assert!(!h.has_toast(window));

    h.advance(WAIT_NOTICE_DELAY - Duration::from_millis(1));
    h.draw(window);
    assert!(!h.has_toast(window));
    assert_eq!(h.window_count(), 1);

    h.advance(Duration::from_millis(1));
    h.assert_wait_toast(window, &mut visual, CLOSE_TEXT_EN, CLOSE_BUTTON_EN);
    assert_eq!(h.window_count(), 1);

    waits.resolve_next(false, &mut h);
}

#[test]
fn prompt_answer_wait_shows_toast_after_five_seconds() {
    let mut h = Harness::new();
    let waits = WaitQueue::default();
    let in_guard = waits.clone();
    h.update_app(move |cx| {
        let ext = Extension::new(cx, "notes").unwrap();
        ext.on_close_request(cx, move |_, _, _| {
            let waits = in_guard.clone();
            CloseDecision::prompt(save_prompt(), move |answer, _, cx| match answer {
                Some(0) => CloseOutcome::Wait(waits.next_wait(cx)),
                _ => CloseOutcome::Cancel,
            })
        });
    });
    let (window, mut visual) = h.open_window();

    h.request_close(window);
    assert!(h.cx.has_pending_prompt());
    assert!(!h.has_toast(window));

    h.cx.simulate_prompt_answer("Save");
    h.cx.run_until_parked();
    assert!(!h.cx.has_pending_prompt());
    assert!(waits.has_pending());

    h.advance(WAIT_NOTICE_DELAY - Duration::from_millis(1));
    h.draw(window);
    assert!(!h.has_toast(window));
    assert_eq!(h.window_count(), 1);

    h.advance(Duration::from_millis(1));
    h.assert_wait_toast(window, &mut visual, CLOSE_TEXT_EN, CLOSE_BUTTON_EN);
    assert_eq!(h.window_count(), 1);

    waits.resolve_next(false, &mut h);
}

#[test]
fn quit_wait_shows_quit_toast_and_button() {
    yard_log_capture::capture_logs(|trace| {
        let mut h = Harness::new();
        let waits = register_waiting_guard(&mut h, "notes");
        let (window, mut visual) = h.open_window();

        h.dispatch_quit();
        assert!(waits.has_pending());
        assert!(!h.has_toast(window));

        h.advance(WAIT_NOTICE_DELAY - Duration::from_millis(1));
        h.draw(window);
        assert!(!h.has_toast(window));

        h.advance(Duration::from_millis(1));
        h.assert_wait_toast(window, &mut visual, QUIT_TEXT_EN, QUIT_BUTTON_EN);
        assert!(
            !app_quit_completed(trace),
            "quit must not complete while waiting: {:?}",
            app_quit_lines(trace)
        );
        assert_eq!(h.window_count(), 1);

        waits.resolve_next(false, &mut h);
    });
}

#[test]
fn wait_ending_before_five_seconds_never_shows_toast() {
    let mut h = Harness::new();
    let waits = register_waiting_guard(&mut h, "notes");
    let (window, _) = h.open_window();

    h.request_close(window);
    h.advance(Duration::from_secs(4));
    h.draw(window);
    assert!(!h.has_toast(window));

    waits.resolve_next(false, &mut h);
    assert_eq!(h.window_count(), 1);
    assert!(!h.has_toast(window));

    h.advance(Duration::from_secs(2));
    h.draw(window);
    assert!(!h.has_toast(window));

    h.request_close(window);
    h.advance(Duration::from_secs(4));
    h.draw(window);
    assert!(!h.has_toast(window));

    waits.resolve_next(true, &mut h);
    assert_eq!(h.window_count(), 0);
    h.advance(Duration::from_secs(2));
    assert_eq!(h.window_count(), 0);
}

#[test]
fn task_ending_true_while_toast_shown_closes_window() {
    let mut h = Harness::new();
    let waits = register_waiting_guard(&mut h, "notes");
    let (window, mut visual) = h.open_window();

    h.request_close(window);
    h.advance(WAIT_NOTICE_DELAY);
    h.assert_wait_toast(window, &mut visual, CLOSE_TEXT_EN, CLOSE_BUTTON_EN);

    waits.resolve_next(true, &mut h);
    assert_eq!(h.window_count(), 0);
}

#[test]
fn task_ending_false_while_toast_shown_keeps_window_and_hides_toast() {
    let mut h = Harness::new();
    let waits = register_waiting_guard(&mut h, "notes");
    let (window, mut visual) = h.open_window();

    h.request_close(window);
    h.advance(WAIT_NOTICE_DELAY);
    h.assert_wait_toast(window, &mut visual, CLOSE_TEXT_EN, CLOSE_BUTTON_EN);

    waits.resolve_next(false, &mut h);
    h.draw(window);
    assert_eq!(h.window_count(), 1);
    assert!(!h.has_toast(window));
}

#[test]
fn task_ending_while_toast_queued_removes_it_so_it_does_not_appear_later() {
    let mut h = Harness::new();
    let waits = register_waiting_guard(&mut h, "notes");
    let other = h.update_app(|cx| Extension::new(cx, "other").unwrap());
    let (window, mut visual) = h.open_window();

    AnyWindowHandle::from(window)
        .update(&mut h.cx, |_, window, cx| {
            other.show_toast(Toast::new(ToastKind::Info, "blocking toast"), window, cx);
        })
        .unwrap();
    h.draw(window);
    assert!(h.has_toast(window));
    assert_eq!(h.waiting_count(window), 0);

    h.request_close(window);
    h.advance(WAIT_NOTICE_DELAY);
    h.draw(window);
    assert!(h.has_toast(window));
    assert_eq!(
        h.waiting_count(window),
        1,
        "close-wait toast must be queued behind the visible toast"
    );
    assert!(
        h.alert_texts(&mut visual).is_empty(),
        "blocking info toast must remain visible"
    );

    waits.resolve_next(false, &mut h);
    h.draw(window);
    assert_eq!(h.window_count(), 1);
    assert_eq!(
        h.waiting_count(window),
        0,
        "queued close-wait toast must be dropped when the wait ends"
    );
    assert!(h.has_toast(window));

    h.click_selector(window, &mut visual, "TOAST-DISMISS");
    h.draw(window);
    assert!(!h.has_toast(window));
    assert_eq!(h.window_count(), 1);
}

#[test]
fn close_anyway_button_closes_window_and_keeps_task_running() {
    let mut h = Harness::new();
    let waits = register_waiting_guard(&mut h, "notes");
    let (first, mut first_visual) = h.open_window();
    let (second, _) = h.open_window();

    h.request_close(first);
    h.advance(WAIT_NOTICE_DELAY);
    h.assert_wait_toast(first, &mut first_visual, CLOSE_TEXT_EN, CLOSE_BUTTON_EN);

    h.click_selector(first, &mut first_visual, "TOAST-ACTION");
    assert_eq!(
        h.cx.read(|cx| cx.windows()),
        vec![AnyWindowHandle::from(second)]
    );
    assert_eq!(waits.after_await_count(), 0);

    waits.resolve_next(true, &mut h);
    assert_eq!(waits.after_await_count(), 1);
    assert_eq!(
        h.cx.read(|cx| cx.windows()),
        vec![AnyWindowHandle::from(second)]
    );
}

#[test]
fn quit_anyway_button_via_keyboard_quits_and_keeps_task_running() {
    yard_log_capture::capture_logs(|trace| {
        let mut h = Harness::new();
        let waits = register_waiting_guard(&mut h, "notes");
        let (window, mut visual) = h.open_window();

        h.dispatch_quit();
        h.advance(WAIT_NOTICE_DELAY);
        h.assert_wait_toast(window, &mut visual, QUIT_TEXT_EN, QUIT_BUTTON_EN);

        h.press_toast_action(window, &mut visual);
        assert!(
            app_quit_completed(trace),
            "expected app-quit group to end with quitting, got {:?}",
            app_quit_lines(trace)
        );
        assert_eq!(waits.after_await_count(), 0);

        waits.resolve_next(true, &mut h);
        assert_eq!(waits.after_await_count(), 1);
    });
}

#[test]
fn close_anyway_runs_second_guard_and_respects_cancel() {
    let mut h = Harness::new();
    let waits = register_waiting_guard(&mut h, "notes");
    let second_calls = Rc::new(Cell::new(0));
    let second_in_guard = second_calls.clone();
    h.update_app(move |cx| {
        let ext = Extension::new(cx, "blocker").unwrap();
        ext.on_close_request(cx, move |_, _, _| {
            second_in_guard.set(second_in_guard.get() + 1);
            CloseDecision::Cancel
        });
    });
    let (window, mut visual) = h.open_window();

    h.request_close(window);
    h.advance(WAIT_NOTICE_DELAY);
    h.assert_wait_toast(window, &mut visual, CLOSE_TEXT_EN, CLOSE_BUTTON_EN);

    h.click_selector(window, &mut visual, "TOAST-ACTION");
    h.draw(window);
    assert_eq!(second_calls.get(), 1);
    assert_eq!(h.window_count(), 1);
    assert!(!h.has_toast(window));

    waits.resolve_next(false, &mut h);
}

#[test]
fn dismissing_or_timing_out_toast_keeps_waiting_for_task() {
    for timeout in [false, true] {
        let mut h = Harness::new();
        let waits = register_waiting_guard(&mut h, "notes");
        let (window, mut visual) = h.open_window();

        h.request_close(window);
        h.advance(WAIT_NOTICE_DELAY);
        h.assert_wait_toast(window, &mut visual, CLOSE_TEXT_EN, CLOSE_BUTTON_EN);

        if timeout {
            h.advance(TOAST_LIFETIME);
        } else {
            h.click_selector(window, &mut visual, "TOAST-DISMISS");
        }
        h.draw(window);
        assert!(!h.has_toast(window));
        assert_eq!(h.window_count(), 1);

        waits.resolve_next(true, &mut h);
        assert_eq!(h.window_count(), 0);
    }
}

#[test]
fn repeated_close_shows_toast_at_once_keeps_single_and_reshows_after_dismiss() {
    let mut h = Harness::new();
    let waits = register_waiting_guard(&mut h, "notes");
    let (window, mut visual) = h.open_window();

    h.request_close(window);
    h.advance(Duration::from_secs(1));
    h.draw(window);
    assert!(!h.has_toast(window));

    h.request_close(window);
    h.assert_wait_toast(window, &mut visual, CLOSE_TEXT_EN, CLOSE_BUTTON_EN);

    h.request_close(window);
    h.request_close(window);
    h.assert_wait_toast(window, &mut visual, CLOSE_TEXT_EN, CLOSE_BUTTON_EN);

    h.click_selector(window, &mut visual, "TOAST-DISMISS");
    h.draw(window);
    assert!(!h.has_toast(window));

    h.request_close(window);
    h.assert_wait_toast(window, &mut visual, CLOSE_TEXT_EN, CLOSE_BUTTON_EN);

    waits.resolve_next(false, &mut h);
    assert!(!h.has_toast(window));
    assert_eq!(h.window_count(), 1);
}

#[test]
fn quit_from_other_window_shows_toast_in_waiting_window_and_activates_it() {
    let mut h = Harness::new();
    let waits = register_waiting_guard(&mut h, "notes");
    let (first, mut first_visual) = h.open_window();
    let (second, _) = h.open_window();
    let first_handle = AnyWindowHandle::from(first);
    let second_handle = AnyWindowHandle::from(second);

    h.request_close(first);
    h.activate(second);
    assert_eq!(h.active_window(), Some(second_handle));
    assert!(!h.has_toast(first));
    assert!(!h.has_toast(second));

    h.dispatch_quit();
    assert_eq!(h.active_window(), Some(first_handle));
    h.assert_wait_toast(first, &mut first_visual, CLOSE_TEXT_EN, CLOSE_BUTTON_EN);
    assert!(!h.has_toast(second));

    waits.resolve_next(false, &mut h);
}

#[test]
fn second_quit_during_quit_shows_toast_in_waiting_window() {
    let mut h = Harness::new();
    let waits = WaitQueue::default();
    let (first, _) = h.open_window();
    let (second, mut second_visual) = h.open_window();
    let first_handle = AnyWindowHandle::from(first);
    let second_handle = AnyWindowHandle::from(second);

    let in_guard = waits.clone();
    h.update_app(move |cx| {
        let ext = Extension::new(cx, "notes").unwrap();
        ext.on_close_request(cx, move |_, window, cx| {
            if window.window_handle() == second_handle {
                CloseDecision::Wait(in_guard.next_wait(cx))
            } else {
                CloseDecision::Allow
            }
        });
    });

    h.activate(first);
    h.dispatch_quit();
    assert!(waits.has_pending());
    assert!(!h.has_toast(first));
    assert!(!h.has_toast(second));

    h.activate(first);
    assert_eq!(h.active_window(), Some(first_handle));

    h.dispatch_quit();
    assert_eq!(h.active_window(), Some(second_handle));
    h.assert_wait_toast(second, &mut second_visual, QUIT_TEXT_EN, QUIT_BUTTON_EN);
    assert!(!h.has_toast(first));

    waits.resolve_next(false, &mut h);
}

#[test]
fn late_result_after_close_anyway_changes_nothing_and_next_close_reruns_guards() {
    for late_allow in [true, false] {
        let mut h = Harness::new();
        let waits = WaitQueue::default();
        let first_calls = Rc::new(Cell::new(0));
        let second_calls = Rc::new(Cell::new(0));
        let waits_in_guard = waits.clone();
        let first_in_guard = first_calls.clone();
        let second_in_guard = second_calls.clone();
        h.update_app(move |cx| {
            let alpha = Extension::new(cx, "notes").unwrap();
            let beta = Extension::new(cx, "blocker").unwrap();
            alpha.on_close_request(cx, move |_, _, cx| {
                let n = first_in_guard.get() + 1;
                first_in_guard.set(n);
                if n == 1 {
                    CloseDecision::Wait(waits_in_guard.next_wait(cx))
                } else {
                    CloseDecision::Allow
                }
            });
            beta.on_close_request(cx, move |_, _, _| {
                let n = second_in_guard.get() + 1;
                second_in_guard.set(n);
                if n == 1 {
                    CloseDecision::Cancel
                } else {
                    CloseDecision::Allow
                }
            });
        });
        let (window, mut visual) = h.open_window();

        h.request_close(window);
        h.advance(WAIT_NOTICE_DELAY);
        h.assert_wait_toast(window, &mut visual, CLOSE_TEXT_EN, CLOSE_BUTTON_EN);

        h.click_selector(window, &mut visual, "TOAST-ACTION");
        h.draw(window);
        assert_eq!(first_calls.get(), 1);
        assert_eq!(second_calls.get(), 1);
        assert_eq!(h.window_count(), 1);
        assert!(!h.has_toast(window));

        waits.resolve_next(late_allow, &mut h);
        h.draw(window);
        assert_eq!(h.window_count(), 1);
        assert!(!h.has_toast(window));

        h.request_close(window);
        assert_eq!(first_calls.get(), 2);
        assert_eq!(second_calls.get(), 2);
        assert_eq!(h.window_count(), 0);
    }
}

#[test]
fn new_wait_after_refused_close_uses_its_own_five_seconds() {
    let mut h = Harness::new();
    let waits = register_waiting_guard(&mut h, "notes");
    let (window, mut visual) = h.open_window();

    h.request_close(window);
    h.advance(Duration::from_secs(4));
    waits.resolve_next(false, &mut h);
    assert_eq!(h.window_count(), 1);
    assert!(!h.has_toast(window));

    h.request_close(window);
    h.advance(Duration::from_secs(1));
    h.draw(window);
    assert!(
        !h.has_toast(window),
        "elapsed time from the first wait must not carry over"
    );

    h.advance(WAIT_NOTICE_DELAY - Duration::from_secs(1) - Duration::from_millis(1));
    h.draw(window);
    assert!(!h.has_toast(window));

    h.advance(Duration::from_millis(1));
    h.assert_wait_toast(window, &mut visual, CLOSE_TEXT_EN, CLOSE_BUTTON_EN);

    waits.resolve_next(false, &mut h);
}

#[test]
fn live_language_switch_updates_close_and_quit_toast_text_and_button() {
    let mut h = Harness::with_settings();
    let waits = register_waiting_guard(&mut h, "notes");
    let (window, mut visual) = h.open_window();

    h.request_close(window);
    h.advance(WAIT_NOTICE_DELAY);
    h.assert_wait_toast(window, &mut visual, CLOSE_TEXT_EN, CLOSE_BUTTON_EN);

    h.set_locale("vi");
    h.assert_wait_toast(window, &mut visual, CLOSE_TEXT_VI, CLOSE_BUTTON_VI);

    waits.resolve_next(false, &mut h);
    assert!(!h.has_toast(window));

    h.set_locale("en");
    h.dispatch_quit();
    h.advance(WAIT_NOTICE_DELAY);
    h.assert_wait_toast(window, &mut visual, QUIT_TEXT_EN, QUIT_BUTTON_EN);

    h.set_locale("vi");
    h.assert_wait_toast(window, &mut visual, QUIT_TEXT_VI, QUIT_BUTTON_VI);

    waits.resolve_next(false, &mut h);
}

// Once a repeated request has shown the toast, the five-second timer adds nothing.
#[test]
fn repeated_request_toast_is_not_shown_again_or_replaced_at_five_seconds() {
    // Part 1: dismissed after repeated close at 1 s; stays hidden at and after 5 s; repeat shows it.
    let mut h = Harness::new();
    let waits = register_waiting_guard(&mut h, "notes");
    let (window, mut visual) = h.open_window();

    h.request_close(window);
    h.advance(Duration::from_secs(1));
    h.request_close(window);
    h.assert_wait_toast(window, &mut visual, CLOSE_TEXT_EN, CLOSE_BUTTON_EN);

    h.click_selector(window, &mut visual, "TOAST-DISMISS");
    h.draw(window);
    assert!(!h.has_toast(window));

    h.advance(WAIT_NOTICE_DELAY - Duration::from_secs(1));
    h.draw(window);
    assert!(
        !h.has_toast(window),
        "five-second mark must not re-show a toast already shown by a repeated request"
    );
    h.advance(Duration::from_secs(2));
    h.draw(window);
    assert!(!h.has_toast(window));

    h.request_close(window);
    h.assert_wait_toast(window, &mut visual, CLOSE_TEXT_EN, CLOSE_BUTTON_EN);
    waits.resolve_next(false, &mut h);

    // Part 2: focused button keeps focus past 5 s, and Enter closes the window.
    let mut h = Harness::new();
    let waits = register_waiting_guard(&mut h, "notes");
    let (window, mut visual) = h.open_window();

    h.request_close(window);
    h.advance(Duration::from_secs(1));
    h.request_close(window);
    h.assert_wait_toast(window, &mut visual, CLOSE_TEXT_EN, CLOSE_BUTTON_EN);

    visual.update(|window, cx| {
        window.dispatch_action(Box::new(FocusToast), cx);
    });
    h.draw(window);
    let focused_before = visual.update(|window, cx| window.focused(cx));
    assert!(focused_before.is_some(), "FocusToast must focus the button");

    h.advance(WAIT_NOTICE_DELAY);
    h.draw(window);
    let focused_after = visual.update(|window, cx| window.focused(cx));
    assert_eq!(
        focused_after, focused_before,
        "five-second mark must not replace the visible toast or steal focus from its button"
    );

    visual.simulate_keystrokes("enter");
    h.cx.run_until_parked();
    assert_eq!(h.window_count(), 0);
    waits.resolve_next(true, &mut h);
}
