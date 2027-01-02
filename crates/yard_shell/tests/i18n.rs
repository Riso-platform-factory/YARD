//! Acceptance tests for `yard_shell`'s localized strings in English and Vietnamese.
//!
//! These tests leave accessibility inactive. A recording `PlatformTextSystem`
//! captures the item tabs `+` button's tooltip. The label check uses `yard_i18n`
//! translation events during tab bar render and the resolved catalog text.

use futures::FutureExt as _;
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, DevicePixels, Font, FontId, FontMetrics, FontRun,
    GlyphId, IntoElement, LineLayout, Modifiers, NoopTextSystem, Pixels, PlatformTextSystem,
    RenderGlyphParams, Result, SharedString, Size, Styled, TestAppContext, TestDispatcher,
    TextRenderingMode, VisualTestContext, WindowHandle, WindowOptions, point, px, size,
};
use serde_json::json;
use std::{
    borrow::Cow,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_log_capture::Trace;
use yard_settings::WriteOutcome;
use yard_shell as shell;

yard_log_capture::install_before_main!();

const TOOLTIP_DELAY: Duration = Duration::from_millis(600);

fn i18n_warnings(trace: &Trace) -> Vec<String> {
    trace
        .records()
        .into_iter()
        .filter(|record| record.target.starts_with("yard_i18n") && record.level <= log::Level::Warn)
        .map(|record| record.message)
        .collect()
}

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-shell-i18n-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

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

#[derive(Clone, Debug, PartialEq, Eq)]
enum TraceEvent {
    Translated { key: String },
    IconButtonRendered { id: String },
}

fn render_events_since(trace: &Trace, from: usize) -> Vec<TraceEvent> {
    let mut events = Vec::new();
    for line in &trace.lines()[from..] {
        if line.target.starts_with("yard_i18n")
            && line.message == "translated"
            && let Some(key) = line.fields.get("key")
        {
            events.push(TraceEvent::Translated {
                key: key.trim_matches('"').to_owned(),
            });
        } else if line.target.starts_with("yard_ui")
            && line.message == "rendering icon button"
            && let Some(id) = line.fields.get("id")
        {
            events.push(TraceEvent::IconButtonRendered {
                id: id.trim_matches('"').to_owned(),
            });
        }
    }
    events
}

struct Names {
    names: Vec<SharedString>,
}

impl shell::Items for Names {
    fn items(&self) -> Vec<SharedString> {
        self.names.clone()
    }
}

impl shell::ItemTabs for Names {
    fn close_item(
        &mut self,
        key: &SharedString,
        _: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.names.retain(|name| name != key);
        cx.notify();
    }

    fn new_item(&mut self, _: &mut gpui::Window, cx: &mut gpui::Context<Self>) {
        self.names.push("extra".into());
        cx.notify();
    }
}

struct Card;

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div().size_full()
    }
}

fn setup_item_tabs(cx: &mut gpui::App) {
    let host = shell::Extension::new(cx, "tour").unwrap();
    let model = cx.new(|_| Names {
        names: vec!["ada".into(), "bob".into()],
    });
    host.provide_window(cx, model);
    host.register(cx, "tour.card", &[], |_, _, _, cx| cx.new(|_| Card).into());
    host.place_root(cx, "root", "yard.row");
    host.place(cx, "tabs", "yard.tabs", "root", "children");
    host.item_tabs::<Names>(cx, "tabs");
    host.place(cx, "name", "tour.card", "tabs", "children");
}

fn draw(window: WindowHandle<shell::Shell>, cx: &mut TestAppContext) {
    AnyWindowHandle::from(window)
        .update(cx, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
}

fn open_shell(cx: &mut TestAppContext) -> WindowHandle<shell::Shell> {
    let window = {
        let __yard_open =
            cx.update(|cx| cx.open_window(WindowOptions::default(), shell::new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        cx.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        cx.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    cx.simulate_window_resize(window.into(), size(px(900.), px(600.)));
    draw(window, cx);
    window
}

fn set_locale(cx: &mut TestAppContext, tag: &str) {
    let task = cx.update(|cx| yard_settings::write_value(cx, "language", "locale", json!(tag)));
    cx.run_until_parked();
    assert_eq!(task.now_or_never(), Some(WriteOutcome::Written));
    cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), tag));
}

fn hover_new_button_and_snapshot(
    window: WindowHandle<shell::Shell>,
    visual: &mut VisualTestContext,
    cx: &mut TestAppContext,
    recorder: &RecordingTextSystem,
) -> Vec<String> {
    // Move pointer away first so any previous tooltip closes cleanly.
    visual.simulate_mouse_move(point(px(850.), px(550.)), None, Modifiers::default());
    draw(window, cx);

    let button_center = visual
        .debug_bounds("NEW-tabs")
        .expect("item tabs new-item '+' button bounds")
        .center();
    visual.simulate_mouse_move(button_center, None, Modifiers::default());
    visual.executor().advance_clock(TOOLTIP_DELAY);
    visual.run_until_parked();

    recorder.clear(cx);
    draw(window, cx);
    recorder.snapshot()
}

#[test]
fn item_tabs_new_button_aria_label_and_tooltip_follow_language() {
    yard_log_capture::capture_logs(|trace| {
        let recorder = RecordingTextSystem::default();
        let mut cx = TestAppContext::build_with_text_system(
            TestDispatcher::new(0),
            None,
            Arc::new(recorder.clone()),
        );
        let dir = TempDir::new();
        let settings_path = dir.path().join("settings.json");
        fs::write(&settings_path, "{}\n").unwrap();

        cx.update(|cx| {
            yard_settings::init(cx);
            yard_settings::load(cx, settings_path);
            yard_i18n::init(cx);
            yard_i18n::set_system_locale_for_tests(cx, None);
            yard_ui::init(cx);
            shell::init(cx);
            setup_item_tabs(cx);
        });

        let window = open_shell(&mut cx);
        let mut visual = VisualTestContext::from_window(window.into(), &cx);

        // Without VisualTestContext::simulate_accessibility_activation
        // (gpui/src/app/test_context.rs), the window starts without a tree.
        visual.update(|window, _| {
            assert!(!window.is_a11y_active());
            assert!(window.debug_a11y_tree_json().is_none());
        });

        for (locale, expected, unexpected) in
            [("vi", "Mục mới", "New Item"), ("en", "New Item", "Mục mới")]
        {
            // Keep the pointer away so no tooltip renders during the unhovered draw.
            visual.simulate_mouse_move(point(px(850.), px(550.)), None, Modifiers::default());
            draw(window, &mut cx);

            set_locale(&mut cx, locale);
            let mark = trace.lines().len();
            recorder.clear(&cx);
            draw(window, &mut cx);

            let unhovered_lines = recorder.snapshot();
            assert!(
                !unhovered_lines.iter().any(|line| line == expected
                    || line == unexpected
                    || line == "yard_shell.new_item"),
                "unhovered draw in {locale:?} must not render the '+' tooltip, got {unhovered_lines:?}"
            );

            let events = render_events_since(trace, mark);
            let translated_index = events
                .iter()
                .position(|event| {
                    matches!(
                        event,
                        TraceEvent::Translated { key } if key == "yard_shell.new_item"
                    )
                })
                .unwrap_or_else(|| {
                    panic!(
                        "unhovered item tabs draw must look up yard_shell.new_item in {locale:?} for the '+' button, got {events:#?}"
                    )
                });
            let button_index = events
                .iter()
                .position(|event| {
                    matches!(
                        event,
                        TraceEvent::IconButtonRendered { id } if id == "new item"
                    )
                })
                .unwrap_or_else(|| {
                    panic!(
                        "unhovered item tabs draw must render the \"new item\" IconButton in {locale:?}, got {events:#?}"
                    )
                });
            assert!(
                translated_index < button_index,
                "yard_shell.new_item lookup (index {translated_index}) must precede rendering the \"new item\" IconButton (index {button_index}) in {locale:?}: {events:#?}"
            );
            cx.read(|cx| {
                assert_eq!(
                    yard_i18n::t(cx, "yard_shell.new_item").as_str(),
                    expected,
                    "yard_shell.new_item must resolve to {expected:?} in {locale:?}"
                );
            });

            let lines = hover_new_button_and_snapshot(window, &mut visual, &mut cx, &recorder);
            assert!(
                lines.iter().any(|line| line == expected),
                "item tabs '+' button tooltip must show {expected:?} in {locale:?}, got {lines:?}"
            );
            assert!(
                !lines
                    .iter()
                    .any(|line| line == unexpected || line == "yard_shell.new_item"),
                "item tabs '+' button tooltip in {locale:?} must not show {unexpected:?} or raw key, got {lines:?}"
            );
        }

        assert!(
            i18n_warnings(trace).is_empty(),
            "no missing-translation warnings expected, got {:?}",
            i18n_warnings(trace)
        );
    });
}

#[test]
fn non_item_tabs_do_not_render_new_item_button_or_lookup() {
    yard_log_capture::capture_logs(|trace| {
        let mut cx = TestAppContext::build(TestDispatcher::new(0), None);
        let dir = TempDir::new();
        let settings_path = dir.path().join("settings.json");
        fs::write(&settings_path, "{}\n").unwrap();

        cx.update(|cx| {
            yard_settings::init(cx);
            yard_settings::load(cx, settings_path);
            yard_i18n::init(cx);
            yard_i18n::set_system_locale_for_tests(cx, None);
            yard_ui::init(cx);
            shell::init(cx);

            let host = shell::Extension::new(cx, "tour").unwrap();
            host.register(cx, "tour.card", &[], |_, _, _, cx| cx.new(|_| Card).into());
            host.place_root(cx, "root", "yard.row");
            host.place(cx, "tabs", "yard.tabs", "root", "children");
            host.place(cx, "first", "tour.card", "tabs", "children");
        });

        let window = open_shell(&mut cx);
        let mut visual = VisualTestContext::from_window(window.into(), &cx);
        assert!(
            visual.debug_bounds("NEW-tabs").is_none(),
            "ordinary non-item tabs have no '+' button"
        );

        let mark = trace.lines().len();
        draw(window, &mut cx);
        let events = render_events_since(trace, mark);
        assert!(
            !events.iter().any(|event| {
                matches!(
                    event,
                    TraceEvent::Translated { key } if key == "yard_shell.new_item"
                )
            }),
            "non-item tabs must not look up yard_shell.new_item, got {events:#?}"
        );
        assert!(
            !events.iter().any(|event| {
                matches!(
                    event,
                    TraceEvent::IconButtonRendered { id } if id == "new item"
                )
            }),
            "non-item tabs must not render the \"new item\" IconButton, got {events:#?}"
        );
    });
}

#[test]
fn shell_without_yard_app_registers_yard_shell_catalogs() {
    yard_log_capture::capture_logs(|trace| {
        // 1. Direct shell setup with yard_settings + yard_i18n + yard_ui (no yard_app, no shell::init).
        {
            let recorder = RecordingTextSystem::default();
            let mut cx = TestAppContext::build_with_text_system(
                TestDispatcher::new(0),
                None,
                Arc::new(recorder.clone()),
            );
            let dir = TempDir::new();
            let settings_path = dir.path().join("settings.json");
            fs::write(&settings_path, "{}\n").unwrap();

            cx.update(|cx| {
                yard_settings::init(cx);
                yard_settings::load(cx, settings_path);
                yard_i18n::init(cx);
                yard_i18n::set_system_locale_for_tests(cx, None);
                yard_ui::init(cx);
                setup_item_tabs(cx);
            });

            let window = open_shell(&mut cx);
            let mut visual = VisualTestContext::from_window(window.into(), &cx);

            for (
                locale,
                expected_new_item,
                expected_window,
                expected_tray_show,
                expected_tray_quit,
                expected_wait_close,
                expected_wait_quit,
                expected_wait_close_now,
                expected_wait_quit_now,
            ) in [
                (
                    "en",
                    "New Item",
                    "Window",
                    "Show Notes",
                    "Quit",
                    "Notes has not finished yet. The window closes when it has.",
                    "Notes has not finished yet. The application quits when it has.",
                    "Close Anyway",
                    "Quit Anyway",
                ),
                (
                    "vi",
                    "Mục mới",
                    "Cửa sổ",
                    "Hiện Notes",
                    "Thoát",
                    "Notes chưa xong. Cửa sổ sẽ đóng khi xong.",
                    "Notes chưa xong. Ứng dụng sẽ thoát khi xong.",
                    "Vẫn đóng",
                    "Vẫn thoát",
                ),
            ] {
                set_locale(&mut cx, locale);
                draw(window, &mut cx);
                cx.read(|cx| {
                    assert_eq!(
                        yard_i18n::t(cx, "yard_shell.new_item").as_str(),
                        expected_new_item,
                        "yard_shell.new_item must be available without yard_app in {locale:?}"
                    );
                    assert_eq!(
                        yard_i18n::t(cx, "yard_shell.window").as_str(),
                        expected_window,
                        "yard_shell.window must be available without yard_app in {locale:?}"
                    );
                    assert_eq!(
                        yard_i18n::t_with(cx, "yard_shell.tray.show", &[("name", "Notes")])
                            .as_str(),
                        expected_tray_show,
                        "yard_shell.tray.show must format the application name in {locale:?}"
                    );
                    assert_eq!(
                        yard_i18n::t(cx, "yard_shell.tray.quit").as_str(),
                        expected_tray_quit,
                        "yard_shell.tray.quit must be available without yard_app in {locale:?}"
                    );
                    assert_eq!(
                        yard_i18n::t_with(
                            cx,
                            "yard_shell.close_wait.close",
                            &[("extension", "Notes")],
                        )
                        .as_str(),
                        expected_wait_close,
                        "yard_shell.close_wait.close must format the extension name in {locale:?}"
                    );
                    assert_eq!(
                        yard_i18n::t_with(
                            cx,
                            "yard_shell.close_wait.quit",
                            &[("extension", "Notes")],
                        )
                        .as_str(),
                        expected_wait_quit,
                        "yard_shell.close_wait.quit must format the extension name in {locale:?}"
                    );
                    assert_eq!(
                        yard_i18n::t(cx, "yard_shell.close_wait.close_now").as_str(),
                        expected_wait_close_now,
                        "yard_shell.close_wait.close_now must be available in {locale:?}"
                    );
                    assert_eq!(
                        yard_i18n::t(cx, "yard_shell.close_wait.quit_now").as_str(),
                        expected_wait_quit_now,
                        "yard_shell.close_wait.quit_now must be available in {locale:?}"
                    );
                });

                let lines = hover_new_button_and_snapshot(window, &mut visual, &mut cx, &recorder);
                assert!(
                    lines.iter().any(|line| line == expected_new_item),
                    "without yard_app, '+' button tooltip in {locale:?} must show {expected_new_item:?}, got {lines:?}"
                );
                assert!(
                    !lines.iter().any(|line| line == "yard_shell.new_item"),
                    "without yard_app, '+' button tooltip must not fall back to raw key, got {lines:?}"
                );
            }
        }

        // 2. Minimal shell setup (yard_ui::init + Extension + new_shell, matching item_tabs tests).
        {
            let recorder = RecordingTextSystem::default();
            let mut cx = TestAppContext::build_with_text_system(
                TestDispatcher::new(0),
                None,
                Arc::new(recorder.clone()),
            );
            cx.update(|cx| {
                yard_ui::init(cx);
                setup_item_tabs(cx);
            });
            let window = open_shell(&mut cx);
            let mut visual = VisualTestContext::from_window(window.into(), &cx);

            cx.read(|cx| {
                assert_eq!(
                    yard_i18n::t(cx, "yard_shell.new_item").as_str(),
                    "New Item",
                    "minimal shell setup must register yard_shell English catalog"
                );
            });
            let lines = hover_new_button_and_snapshot(window, &mut visual, &mut cx, &recorder);
            assert!(
                lines.iter().any(|line| line == "New Item"),
                "minimal shell setup '+' button tooltip must show \"New Item\", got {lines:?}"
            );
        }

        assert!(
            i18n_warnings(trace).is_empty(),
            "creating a shell without yard_app must not emit yard_i18n missing-key warnings, got {:?}",
            i18n_warnings(trace)
        );
    });
}
