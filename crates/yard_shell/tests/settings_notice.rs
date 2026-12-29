use gpui::{
    AnyWindowHandle, Bounds, DevicePixels, Font, FontId, FontMetrics, FontRun, GlyphId, LineLayout,
    NoopTextSystem, Pixels, PlatformTextSystem, RenderGlyphParams, Result, Role, Size,
    TestAppContext, TestDispatcher, TextRenderingMode, VisualTestContext, WindowHandle,
    WindowOptions,
};
use std::{
    borrow::Cow,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use yard_keymap::KeymapProblems;
use yard_settings::{FileProblem, SettingsFileProblem};
use yard_shell::{
    ExternalOpenCall, Shell, has_toast, install_keymap_notice, install_settings_notice,
    take_external_open_calls, toast_waiting_count,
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

fn canonical(path: &Path) -> PathBuf {
    let canonical = fs::canonicalize(path).unwrap();
    #[cfg(windows)]
    let canonical = PathBuf::from(canonical.to_str().unwrap().trim_start_matches(r"\\?\"));
    canonical
}

fn alert_texts(visual: &mut VisualTestContext) -> Vec<String> {
    let tree = visual.update(|window, cx| yard_ui::debug_production_a11y_snapshot(window, cx));
    tree.nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::Alert)
        .filter_map(|(_, node)| node.label().or(node.value()).map(str::to_owned))
        .collect()
}

fn parse_error(bytes: &[u8]) -> FileProblem {
    let err = yard_settings::edit::parse_object(bytes)
        .expect_err("fixture bytes must be invalid settings JSON");
    FileProblem::Parse(err)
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
fn broken_file_at_startup_shows_one_warning_toast_opens_file_replaces_and_hides() {
    let text = RecordingTextSystem::default();
    let mut cx = TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(text.clone()),
    );
    let cx = &mut cx;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let first_broken = b"{\n  \"a\": ?\n}";
    fs::write(&path, first_broken).unwrap();

    setup_shell_env(cx);
    cx.update(|cx| {
        cx.set_global(SettingsFileProblem(Some(parse_error(first_broken))));
        install_settings_notice(cx, path.clone());
    });

    let (_window, mut visual) = open_shell(cx);
    visual.update(|window, cx| {
        assert!(has_toast(window, cx));
        assert_eq!(toast_waiting_count(window, cx), 0);
    });
    assert_eq!(
        alert_texts(&mut visual),
        vec!["settings.json has an error at line 2, column 8. Your settings are not applied."]
    );

    assert!(
        text.snapshot().iter().any(|line| line == "Open file"),
        "expected toast action button text \"Open file\", got: {:?}",
        text.snapshot()
    );

    let bounds = visual
        .debug_bounds("TOAST-ACTION")
        .expect("TOAST-ACTION bounds");
    visual.simulate_click(bounds.center(), Default::default());
    draw(&mut visual);
    assert_eq!(
        cx.read(take_external_open_calls),
        vec![ExternalOpenCall::Open(canonical(&path))]
    );

    // Moving the error to another position replaces the toast without queuing a second one.
    let second_broken = b"{\n  \"a\": 1,\n  \"b\": ?\n}";
    fs::write(&path, second_broken).unwrap();
    cx.update(|cx| {
        cx.set_global(SettingsFileProblem(Some(parse_error(second_broken))));
    });
    draw(&mut visual);
    visual.update(|window, cx| {
        assert!(has_toast(window, cx));
        assert_eq!(toast_waiting_count(window, cx), 0);
    });
    assert_eq!(
        alert_texts(&mut visual),
        vec!["settings.json has an error at line 3, column 8. Your settings are not applied."]
    );

    // Clearing the problem hides the toast.
    cx.update(|cx| {
        cx.set_global(SettingsFileProblem(None));
    });
    draw(&mut visual);
    visual.update(|window, cx| {
        assert!(!has_toast(window, cx));
        assert_eq!(toast_waiting_count(window, cx), 0);
    });
}

#[gpui::test]
fn settings_notice_uses_configured_file_name_and_handles_unreadable(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("prefs.json");
    let broken = b"\n  [1, 2]";
    fs::write(&path, broken).unwrap();

    setup_shell_env(cx);
    cx.update(|cx| {
        cx.set_global(SettingsFileProblem(Some(parse_error(broken))));
        install_settings_notice(cx, path.clone());
    });

    let (_window, mut visual) = open_shell(cx);
    assert_eq!(
        alert_texts(&mut visual),
        vec!["prefs.json has an error at line 2, column 3. Your settings are not applied."]
    );

    cx.update(|cx| {
        cx.set_global(SettingsFileProblem(Some(FileProblem::Unreadable)));
    });
    draw(&mut visual);
    visual.update(|window, cx| {
        assert!(has_toast(window, cx));
        assert_eq!(toast_waiting_count(window, cx), 0);
    });
    assert_eq!(
        alert_texts(&mut visual),
        vec!["prefs.json cannot be read. Your settings are not applied."]
    );

    // Default settings.json name with Unreadable.
    let mut app2 = cx.new_app();
    let default_path = dir.path().join("settings.json");
    setup_shell_env(&mut app2);
    app2.update(|cx| {
        cx.set_global(SettingsFileProblem(Some(FileProblem::Unreadable)));
        install_settings_notice(cx, default_path);
    });
    let (_window2, mut visual2) = open_shell(&mut app2);
    assert_eq!(
        alert_texts(&mut visual2),
        vec!["settings.json cannot be read. Your settings are not applied."]
    );
}

#[gpui::test]
fn settings_notice_handles_parse_error_without_position(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let invalid_utf8 = b"\xff\xfe";
    fs::write(&path, invalid_utf8).unwrap();

    setup_shell_env(cx);
    cx.update(|cx| {
        cx.set_global(SettingsFileProblem(Some(parse_error(invalid_utf8))));
        install_settings_notice(cx, path);
    });

    let (_window, mut visual) = open_shell(cx);
    visual.update(|window, cx| {
        assert!(has_toast(window, cx));
        assert_eq!(toast_waiting_count(window, cx), 0);
    });
    assert_eq!(
        alert_texts(&mut visual),
        vec!["settings.json has an error. Your settings are not applied."]
    );
}

#[gpui::test]
fn keymap_and_settings_notices_coexist_without_replacing_each_other(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let keymap_path = dir.path().join("keymap.json");
    let settings_path = dir.path().join("settings.json");
    let broken_settings = b"{\n  \"a\": ?\n}";
    fs::write(&keymap_path, b"{ broken").unwrap();
    fs::write(&settings_path, broken_settings).unwrap();

    setup_shell_env(cx);
    cx.update(|cx| {
        cx.set_global(KeymapProblems {
            file: Some("syntax error".into()),
            entries: Vec::new(),
        });
        cx.set_global(SettingsFileProblem(Some(parse_error(broken_settings))));
        install_keymap_notice(cx, keymap_path);
        install_settings_notice(cx, settings_path);
    });

    let (_window, mut visual) = open_shell(cx);
    visual.update(|window, cx| {
        assert!(has_toast(window, cx));
        assert_eq!(
            toast_waiting_count(window, cx),
            1,
            "both keyed notices must stay queued without replacing each other"
        );
    });

    let keymap_text = "keymap.json could not be read. Only the default shortcuts are in use.";
    let settings_text =
        "settings.json has an error at line 2, column 8. Your settings are not applied.";
    let first = alert_texts(&mut visual);
    assert!(
        first == vec![keymap_text] || first == vec![settings_text],
        "unexpected first toast: {first:?}"
    );

    // Clearing whichever notice is currently shown reveals the other notice.
    let clearing_keymap = first == vec![keymap_text];
    cx.update(|cx| {
        if clearing_keymap {
            cx.set_global(KeymapProblems::default());
        } else {
            cx.set_global(SettingsFileProblem(None));
        }
    });
    draw(&mut visual);
    visual.update(|window, cx| {
        assert!(has_toast(window, cx));
        assert_eq!(toast_waiting_count(window, cx), 0);
    });
    let expected_remaining = if clearing_keymap {
        settings_text
    } else {
        keymap_text
    };
    assert_eq!(alert_texts(&mut visual), vec![expected_remaining]);
}
