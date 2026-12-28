use gpui::{
    AnyWindowHandle, Bounds, DevicePixels, Font, FontId, FontMetrics, FontRun, GlyphId, LineLayout,
    NoopTextSystem, Pixels, PlatformTextSystem, RenderGlyphParams, Result, Role, Size,
    TestAppContext, TestDispatcher, TextRenderingMode, VisualTestContext, WindowHandle,
    WindowOptions,
};
use std::{
    borrow::Cow,
    fs,
    sync::{Arc, Mutex},
};
use yard_keymap::{KeymapProblem, KeymapProblems};
use yard_shell::{
    ExternalOpenCall, Shell, has_toast, install_keymap_notice, take_external_open_calls,
    toast_waiting_count,
};

fn setup_shell_env(cx: &mut TestAppContext) {
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_i18n::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, None);
        yard_ui::init(cx);
        yard_shell::init(cx);
        yard_shell::bind_default_keys(cx);
        // ExternalOpenCalls is currently registered only by Extension::new_for_startup.
        let _ = yard_shell::Extension::new(cx, "notice_test");
    });
}

fn open_shell(cx: &mut TestAppContext) -> (WindowHandle<Shell>, VisualTestContext) {
    let open = cx.update(|cx| cx.open_window(WindowOptions::default(), yard_shell::new_shell));
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(open.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let window = slot
        .borrow_mut()
        .take()
        .expect("window open task completed")
        .unwrap();
    let mut visual = VisualTestContext::from_window(AnyWindowHandle::from(window), cx);
    visual.update(|window, cx| {
        window.activate_window();
        yard_ui::debug_enable_production_a11y(window, cx);
    });
    draw(&mut visual);
    (window, visual)
}

fn draw(visual: &mut VisualTestContext) {
    for _ in 0..3 {
        visual.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
            let _ = window.draw(cx);
        });
        visual.run_until_parked();
    }
}

fn alert_texts(visual: &mut VisualTestContext) -> Vec<String> {
    let tree = visual.update(|window, cx| yard_ui::debug_production_a11y_snapshot(window, cx));
    tree.nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::Alert)
        .filter_map(|(_, node)| node.label().or(node.value()).map(str::to_owned))
        .collect()
}

#[derive(Clone, Default)]
struct RecordingTextSystem {
    lines: Arc<Mutex<Vec<String>>>,
}

impl RecordingTextSystem {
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

#[test]
fn keymap_problem_at_startup_shows_warning_toast_reveals_folder_and_hides_when_cleared() {
    let text = RecordingTextSystem::default();
    let mut cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(text.clone()),
    );
    let cx = &mut cx;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keymap.json");
    fs::write(&path, b"{ broken").unwrap();

    setup_shell_env(cx);
    cx.update(|cx| {
        cx.set_global(KeymapProblems {
            file: Some("syntax error".into()),
            entries: Vec::new(),
        });
        install_keymap_notice(cx, path.clone());
    });

    let (_window, mut visual) = open_shell(cx);
    visual.update(|window, cx| {
        assert!(has_toast(window, cx));
        assert_eq!(toast_waiting_count(window, cx), 0);
    });
    assert_eq!(
        alert_texts(&mut visual),
        vec!["keymap.json could not be read. Only the default shortcuts are in use."]
    );

    assert!(
        text.snapshot().iter().any(|line| line == "Show folder"),
        "expected toast action button text \"Show folder\", got: {:?}",
        text.snapshot()
    );

    let bounds = visual
        .debug_bounds("TOAST-ACTION")
        .expect("TOAST-ACTION bounds");
    visual.simulate_click(bounds.center(), Default::default());
    draw(&mut visual);
    assert_eq!(
        cx.read(take_external_open_calls),
        vec![ExternalOpenCall::Reveal(dir.path().to_path_buf())]
    );

    // Re-show by reporting a new error, then clear it and verify the toast hides.
    cx.update(|cx| {
        cx.set_global(KeymapProblems {
            file: Some("still broken".into()),
            entries: Vec::new(),
        });
    });
    draw(&mut visual);
    visual.update(|window, cx| assert!(has_toast(window, cx)));

    cx.update(|cx| {
        cx.set_global(KeymapProblems::default());
    });
    draw(&mut visual);
    visual.update(|window, cx| {
        assert!(!has_toast(window, cx));
        assert_eq!(toast_waiting_count(window, cx), 0);
    });
}

#[gpui::test]
fn unreadable_after_valid_load_reports_last_shortcuts_still_in_use(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keymap.json");
    fs::write(&path, b"[]").unwrap();

    setup_shell_env(cx);
    cx.update(|cx| {
        cx.set_global(KeymapProblems::default());
        install_keymap_notice(cx, path.clone());
    });

    let (_window, mut visual) = open_shell(cx);
    visual.update(|window, cx| assert!(!has_toast(window, cx)));

    cx.update(|cx| {
        cx.set_global(KeymapProblems {
            file: Some("broken later".into()),
            entries: Vec::new(),
        });
    });
    draw(&mut visual);
    visual.update(|window, cx| {
        assert!(has_toast(window, cx));
        assert_eq!(toast_waiting_count(window, cx), 0);
    });
    assert_eq!(
        alert_texts(&mut visual),
        vec!["keymap.json could not be read. Your last shortcuts are still in use."]
    );
}

#[gpui::test]
fn skipped_keymap_entries_report_single_and_multiple_problem_texts(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keymap.json");
    fs::write(&path, b"[]").unwrap();

    setup_shell_env(cx);
    cx.update(|cx| {
        cx.set_global(KeymapProblems {
            file: None,
            entries: vec![KeymapProblem {
                section: 0,
                keys: Some("ctrl-k".into()),
                reason: "unknown action".into(),
            }],
        });
        install_keymap_notice(cx, path.clone());
    });

    let (_window, mut visual) = open_shell(cx);
    visual.update(|window, cx| {
        assert!(has_toast(window, cx));
        assert_eq!(toast_waiting_count(window, cx), 0);
    });
    assert_eq!(
        alert_texts(&mut visual),
        vec!["One entry in keymap.json was skipped: unknown action"]
    );

    cx.update(|cx| {
        cx.set_global(KeymapProblems {
            file: None,
            entries: vec![
                KeymapProblem {
                    section: 0,
                    keys: Some("ctrl-k".into()),
                    reason: "first reason".into(),
                },
                KeymapProblem {
                    section: 1,
                    keys: Some("ctrl-j".into()),
                    reason: "second reason".into(),
                },
            ],
        });
    });
    draw(&mut visual);
    visual.update(|window, cx| {
        assert!(has_toast(window, cx));
        assert_eq!(toast_waiting_count(window, cx), 0);
    });
    assert_eq!(
        alert_texts(&mut visual),
        vec!["2 entries in keymap.json were skipped. The first: first reason"]
    );
}
