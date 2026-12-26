//! Shared headless harness for Pocket Tasks integration tests.
//!
//! Drives the running `pocket_tasks` application through `yard_test::TestApp`
//! (and `yard_app::init_with_backends` on a shared `TempDir` for restart tests),
//! GPUI input/pointer events, `settings.json`, `<data>/data.sqlite`, and a
//! recording `PlatformTextSystem`.

use gpui::{
    AnyWindowHandle, Bounds, DevicePixels, FocusHandle, Font, FontId, FontMetrics, FontRun,
    GlyphId, LineLayout, Modifiers, MouseButton, NoopTextSystem, Pixels, PlatformTextSystem,
    RenderGlyphParams, Result, Size, TestAppContext, TestDispatcher, TextRenderingMode,
    VisualTestContext, WindowHandle, px, size,
};
use serde_json::{Map, Value, json};
use std::{
    borrow::Cow,
    cell::RefCell,
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;
use yard_app::{Backends, OpenUrls};
use yard_paths::Paths;
use yard_shell::{
    AutostartBackend, NewWindow, Quit, SecretStore, Shell, TrayBackend, dispatch_action,
    files_ready, is_window_edited, rusqlite,
};
use yard_test::{TestApp, press_key};

pub const VIEWPORT_WIDTH: f32 = 900.;
pub const VIEWPORT_HEIGHT: f32 = 640.;
pub const WAIT_TIMEOUT: Duration = Duration::from_secs(5);
pub const TOOLTIP_DELAY: Duration = Duration::from_millis(600);

pub const SEL_INPUT: &str = "tasks-input";
pub const SEL_ADD: &str = "tasks-add";
pub const SEL_FILTER: &str = "tasks-filter";
pub const SEL_CLEAR_DONE: &str = "tasks-clear-done";
pub const SEL_STATUS: &str = "tasks-status";

pub const FILTER_ALL: usize = 0;
pub const FILTER_OPEN: usize = 1;
pub const FILTER_DONE: usize = 2;

#[cfg(target_os = "macos")]
const SELECT_ALL_KEY: &str = "cmd-a";
#[cfg(not(target_os = "macos"))]
const SELECT_ALL_KEY: &str = "ctrl-a";

#[derive(Clone, Default)]
pub struct RecordingTextSystem {
    lines: Arc<Mutex<Vec<String>>>,
}

impl RecordingTextSystem {
    pub fn clear(&self, cx: &TestAppContext) {
        self.lines.lock().unwrap_or_else(|e| e.into_inner()).clear();
        cx.read(|cx| cx.text_system().add_fonts(vec![]).unwrap());
    }

    pub fn snapshot(&self) -> Vec<String> {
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
pub struct StoredTask {
    pub id: i64,
    pub title: String,
    pub done: bool,
    pub position: i64,
    pub created: String,
}

/// Holds a SQLite `BEGIN IMMEDIATE` write lock on `<data>/data.sqlite` from a
/// second connection so tests can deterministically overlap writes or pause
/// in-flight writes across close/quit guards.
pub struct SqliteWriteLock {
    conn: rusqlite::Connection,
    held: bool,
}

impl SqliteWriteLock {
    pub fn acquire(data_file: &Path) -> Self {
        let conn = rusqlite::Connection::open(data_file)
            .expect("open second SQLite connection for write lock");
        conn.busy_timeout(WAIT_TIMEOUT)
            .expect("configure busy_timeout on SQLite write lock connection");
        conn.execute_batch("BEGIN IMMEDIATE;")
            .expect("acquire SQLite BEGIN IMMEDIATE write lock");
        Self { conn, held: true }
    }

    pub fn release(mut self) {
        if self.held {
            self.held = false;
            self.conn
                .execute_batch("ROLLBACK;")
                .expect("release SQLite write lock with ROLLBACK");
        }
    }
}

impl Drop for SqliteWriteLock {
    fn drop(&mut self) {
        if self.held {
            self.held = false;
            let _ = self.conn.execute_batch("ROLLBACK;");
        }
    }
}

pub struct RunningApp {
    pub cx: TestAppContext,
    pub window: WindowHandle<Shell>,
    pub paths: Paths,
    pub tray_backend: TrayBackend,
    pub recorder: RecordingTextSystem,
    test_app: Option<TestApp>,
}

impl RunningApp {
    /// Boots Pocket Tasks with a fresh temporary home via `yard_test::TestApp`.
    pub fn boot() -> Self {
        Self::boot_with_settings(json!({}))
    }

    /// Boots Pocket Tasks with initial `settings.json` content on a fresh temporary home.
    pub fn boot_with_settings(settings: Value) -> Self {
        let recorder = RecordingTextSystem::default();
        let mut cx = TestAppContext::build_with_text_system(
            TestDispatcher::new(0),
            None,
            Arc::new(recorder.clone()),
        );
        cx.executor().allow_parking();
        cx.update(pocket_tasks::menus::register_catalogs);

        let mut builder = TestApp::builder()
            .application(pocket_tasks::startup::application())
            .menus(pocket_tasks::menus::menus)
            .settings(settings);
        for &(name, init) in pocket_tasks::startup::EXTENSIONS {
            builder = builder.extension(name, init);
        }
        let app = builder.boot(&mut cx);
        let window = app.window();
        let paths = app.paths().clone();
        let tray_backend = app.tray_backend().clone();

        cx.simulate_window_resize(window.into(), size(px(VIEWPORT_WIDTH), px(VIEWPORT_HEIGHT)));
        app.draw(&mut cx);

        let mut running = Self {
            cx,
            window,
            paths,
            tray_backend,
            recorder,
            test_app: Some(app),
        };
        running.wait_for_schema();
        running
    }

    /// Boots Pocket Tasks against a caller-owned home directory (for restart tests).
    pub fn boot_on_home(home: &TempDir) -> Self {
        let paths = Paths::under(home.path());
        if !paths.settings_file().exists() {
            let mut bytes = serde_json::to_vec_pretty(&json!({})).expect("encode empty settings");
            bytes.push(b'\n');
            yard_paths::write_atomic(&paths.settings_file(), &bytes)
                .expect("write initial settings");
        }

        let recorder = RecordingTextSystem::default();
        let cx = TestAppContext::build_with_text_system(
            TestDispatcher::new(0),
            None,
            Arc::new(recorder.clone()),
        );
        cx.executor().allow_parking();
        cx.update(pocket_tasks::menus::register_catalogs);

        let application = pocket_tasks::startup::application();
        let tray_backend = TrayBackend::memory();
        let opened = std::rc::Rc::new(RefCell::new(None));
        let slot = opened.clone();
        cx.update(|cx| {
            let product = application.product;
            cx.set_app_identity(product.identifier, product.name);
            yard_app::init_with_backends(
                cx,
                application,
                &paths,
                pocket_tasks::startup::EXTENSIONS,
                pocket_tasks::menus::menus,
                &RefCell::new(OpenUrls::default()),
                Backends {
                    secret_store: Some(SecretStore::memory()),
                    tray_backend: Some(tray_backend.clone()),
                    autostart_backend: Some(AutostartBackend::memory()),
                },
            );
            let pending = yard_app::open_window(cx, application, None, None);
            cx.spawn(async move |_| {
                *slot.borrow_mut() = Some(pending.await);
            })
            .detach();
        });
        cx.run_until_parked();
        let window = opened
            .borrow_mut()
            .take()
            .expect("application opened a window")
            .downcast::<Shell>()
            .expect("application opened a Shell window");
        cx.update(files_ready);

        cx.simulate_window_resize(window.into(), size(px(VIEWPORT_WIDTH), px(VIEWPORT_HEIGHT)));
        let mut running = Self {
            cx,
            window,
            paths,
            tray_backend,
            recorder,
            test_app: None,
        };
        running.draw();
        running.wait_for_schema();
        running
    }

    pub fn visual(&self) -> VisualTestContext {
        VisualTestContext::from_window(self.window.into(), &self.cx)
    }

    pub fn draw(&mut self) {
        self.draw_window(self.window);
    }

    pub fn draw_window(&mut self, window: WindowHandle<Shell>) {
        AnyWindowHandle::from(window)
            .update(&mut self.cx, |_, window, cx| {
                window.refresh();
                let _ = window.draw(cx);
            })
            .expect("draw application window");
        self.cx.run_until_parked();
    }

    pub fn open_second_window(&mut self) -> WindowHandle<Shell> {
        let before: HashSet<AnyWindowHandle> = self.cx.windows().into_iter().collect();
        self.cx.update(|cx| dispatch_action(cx, &NewWindow));
        self.cx.run_until_parked();
        let created = self
            .cx
            .windows()
            .into_iter()
            .find(|handle| !before.contains(handle))
            .expect("NewWindow must open a second window")
            .downcast::<Shell>()
            .expect("second window must be a Shell");
        self.cx.simulate_window_resize(
            created.into(),
            size(px(VIEWPORT_WIDTH), px(VIEWPORT_HEIGHT)),
        );
        self.draw_window(created);
        created
    }

    pub fn activate_window(&mut self, window: WindowHandle<Shell>) {
        AnyWindowHandle::from(window)
            .update(&mut self.cx, |_, window, _| window.activate_window())
            .expect("activate window");
        self.cx.run_until_parked();
    }

    pub fn click_in(&mut self, window: WindowHandle<Shell>, selector: &str) {
        let mut visual = VisualTestContext::from_window(window.into(), &self.cx);
        let center = visual
            .debug_bounds(intern_selector(selector))
            .unwrap_or_else(|| panic!("expected debug selector {selector:?} to be drawn"))
            .center();
        visual.simulate_click(center, Modifiers::default());
        self.cx.run_until_parked();
        self.draw_window(window);
    }

    pub fn press_key_in(&mut self, window: WindowHandle<Shell>, key: &str) {
        let mut visual = VisualTestContext::from_window(window.into(), &self.cx);
        press_key(&mut visual, key);
        self.cx.run_until_parked();
        self.draw_window(window);
    }

    pub fn focused_handle(&mut self, window: WindowHandle<Shell>) -> Option<FocusHandle> {
        AnyWindowHandle::from(window)
            .update(&mut self.cx, |_, window, cx| window.focused(cx))
            .expect("query focused handle")
    }

    pub fn has_active_prompt(&mut self) -> bool {
        AnyWindowHandle::from(self.window)
            .update(&mut self.cx, |_, window, _| window.has_active_prompt())
            .expect("query active rendered prompt")
    }

    pub fn step_frames(&mut self, frames: usize) {
        for _ in 0..frames {
            self.cx.run_until_parked();
            AnyWindowHandle::from(self.window)
                .update(&mut self.cx, |_, window, cx| {
                    window.simulate_next_frame(cx);
                    window.refresh();
                    let _ = window.draw(cx);
                })
                .expect("step frame");
            self.cx.run_until_parked();
        }
    }

    pub fn rendered_lines(&mut self) -> Vec<String> {
        self.recorder.clear(&self.cx);
        self.draw();
        self.recorder.snapshot()
    }

    pub fn try_bounds(&mut self, selector: &str) -> Option<Bounds<Pixels>> {
        let mut visual = self.visual();
        visual.debug_bounds(intern_selector(selector))
    }

    pub fn bounds(&mut self, selector: &str) -> Bounds<Pixels> {
        self.try_bounds(selector)
            .unwrap_or_else(|| panic!("expected debug selector {selector:?} to be drawn"))
    }

    pub fn click(&mut self, selector: &str) {
        let center = self.bounds(selector).center();
        let mut visual = self.visual();
        visual.simulate_click(center, Modifiers::default());
        self.cx.run_until_parked();
        self.draw();
    }

    pub fn hover_past_tooltip_delay(&mut self, selector: &str) -> Vec<String> {
        let center = self.bounds(selector).center();
        let mut visual = self.visual();
        visual.simulate_mouse_move(center, None::<MouseButton>, Modifiers::default());
        self.cx.executor().advance_clock(TOOLTIP_DELAY);
        self.cx.run_until_parked();
        self.rendered_lines()
    }

    /// Moves the pointer away from task controls so no hover tooltip stays open.
    pub fn park_pointer(&mut self) {
        let mut visual = self.visual();
        visual.simulate_mouse_move(
            gpui::point(px(VIEWPORT_WIDTH - 10.), px(VIEWPORT_HEIGHT - 10.)),
            None::<MouseButton>,
            Modifiers::default(),
        );
        self.cx.run_until_parked();
        self.draw();
    }

    /// Snapshots the accessibility nodes recorded by `yard_ui::feedback` components in the window.
    pub fn a11y_feedback_snapshot(&mut self) -> gpui::accesskit::TreeUpdate {
        AnyWindowHandle::from(self.window)
            .update(&mut self.cx, |_, window, cx| {
                yard_ui::feedback::debug_a11y_snapshot(window, cx)
            })
            .expect("snapshot feedback accessibility tree")
    }

    pub fn focus_input(&mut self) {
        self.click(SEL_INPUT);
    }

    pub fn clear_input(&mut self) {
        self.focus_input();
        let mut visual = self.visual();
        press_key(&mut visual, SELECT_ALL_KEY);
        press_key(&mut visual, "backspace");
        self.cx.run_until_parked();
        self.draw();
    }

    pub fn type_input(&mut self, text: &str) {
        self.focus_input();
        let mut visual = self.visual();
        visual.simulate_input(text);
        self.cx.run_until_parked();
        self.draw();
    }

    pub fn press_enter(&mut self) {
        let mut visual = self.visual();
        press_key(&mut visual, "enter");
        self.cx.run_until_parked();
        self.draw();
    }

    pub fn visible_row_count(&mut self) -> usize {
        let mut count = 0;
        while self.try_bounds(&format!("tasks-row-{count}")).is_some() {
            count += 1;
        }
        count
    }

    pub fn add_by_button(&mut self, title: &str) {
        let db_before = self.db_tasks().len();
        let rows_before = self.visible_row_count();
        self.type_input(title);
        self.click(SEL_ADD);
        let expected = title.trim().to_owned();
        self.wait_until(&format!("task {expected:?} added via button"), |app| {
            app.db_tasks().len() == db_before + 1
                && app.visible_row_count() == rows_before + 1
                && app.rendered_lines().iter().any(|line| line == &expected)
        });
    }

    pub fn add_by_enter(&mut self, title: &str) {
        let db_before = self.db_tasks().len();
        let rows_before = self.visible_row_count();
        self.type_input(title);
        self.press_enter();
        let expected = title.trim().to_owned();
        self.wait_until(&format!("task {expected:?} added via enter"), |app| {
            app.db_tasks().len() == db_before + 1
                && app.visible_row_count() == rows_before + 1
                && app.rendered_lines().iter().any(|line| line == &expected)
        });
    }

    pub fn toggle_row(&mut self, index: usize) {
        let selector = format!("tasks-toggle-{index}");
        self.click(&selector);
    }

    pub fn toggle_row_and_wait(&mut self, index: usize, title: &str, expected_done: bool) {
        self.toggle_row(index);
        let expected_title = title.to_owned();
        self.wait_until(
            &format!("task {expected_title:?} toggled to done={expected_done}"),
            |app| {
                app.db_tasks()
                    .iter()
                    .any(|task| task.title == expected_title && task.done == expected_done)
            },
        );
        self.settle_briefly();
    }

    pub fn delete_row(&mut self, index: usize) {
        let selector = format!("tasks-delete-{index}");
        self.click(&selector);
    }

    pub fn delete_row_and_wait(&mut self, index: usize, title: &str) {
        let db_before = self.db_tasks().len();
        let rows_before = self.visible_row_count();
        self.delete_row(index);
        let removed = title.to_owned();
        self.wait_until(&format!("task {removed:?} deleted"), |app| {
            app.db_tasks().len() == db_before.saturating_sub(1)
                && app.visible_row_count() == rows_before.saturating_sub(1)
                && !app.rendered_lines().iter().any(|line| line == &removed)
        });
    }

    pub fn select_filter(&mut self, index: usize) {
        self.click(SEL_FILTER);
        self.step_frames(3);
        let option = format!("menu-row-{index}");
        let center = self.bounds(&option).center();
        let mut visual = self.visual();
        visual.simulate_click(center, Modifiers::default());
        self.step_frames(2);
    }

    pub fn click_clear_done(&mut self) {
        self.click(SEL_CLEAR_DONE);
    }

    pub fn clear_done_and_wait(&mut self, expected_remaining_rows: usize) {
        self.click_clear_done();
        self.wait_until("done tasks cleared", |app| {
            !app.db_tasks().iter().any(|task| task.done)
                && app.visible_row_count() == expected_remaining_rows
        });
    }

    pub fn write_settings(&mut self, settings: Value) {
        if let Some(app) = &self.test_app {
            app.write_settings(&mut self.cx, settings);
        } else {
            let mut bytes = serde_json::to_vec_pretty(&settings).expect("encode settings");
            bytes.push(b'\n');
            yard_paths::write_atomic(&self.paths.settings_file(), &bytes)
                .expect("write settings file");
            self.cx.executor().advance_clock(Duration::from_secs(1));
            self.cx.run_until_parked();
        }
        self.draw();
    }

    pub fn is_edited(&mut self) -> bool {
        AnyWindowHandle::from(self.window)
            .update(&mut self.cx, |_, window, cx| is_window_edited(window, cx))
            .expect("query window edited flag")
    }

    pub fn request_close(&mut self) {
        let mut visual = self.visual();
        assert!(
            !visual.simulate_close(),
            "the shell intercepts close so guards can run"
        );
        self.cx.run_until_parked();
    }

    pub fn dispatch_quit(&mut self) {
        self.cx.update(|cx| dispatch_action(cx, &Quit));
        self.cx.run_until_parked();
    }

    pub fn answer_prompt(&mut self, label: &str) {
        self.cx.simulate_prompt_answer(label);
        self.cx.run_until_parked();
    }

    /// Rebinds `self.window` after reopening a closed window (for example via the tray).
    pub fn attach_reopened_window(&mut self) {
        let windows = self.cx.windows();
        assert_eq!(windows.len(), 1, "expected exactly one reopened window");
        self.window = windows[0]
            .downcast::<Shell>()
            .expect("reopened window is a Shell");
        self.cx.simulate_window_resize(
            self.window.into(),
            size(px(VIEWPORT_WIDTH), px(VIEWPORT_HEIGHT)),
        );
        AnyWindowHandle::from(self.window)
            .update(&mut self.cx, |_, window, cx| {
                window.refresh();
                let _ = window.draw(cx);
            })
            .expect("draw reopened window");
        self.cx.run_until_parked();
    }

    /// Waits for background database work and UI updates until `predicate` holds.
    pub fn wait_until(&mut self, description: &str, mut predicate: impl FnMut(&mut Self) -> bool) {
        let deadline = Instant::now() + WAIT_TIMEOUT;
        loop {
            self.cx.run_until_parked();
            if !self.cx.windows().is_empty() {
                AnyWindowHandle::from(self.window)
                    .update(&mut self.cx, |_, window, cx| {
                        window.refresh();
                        let _ = window.draw(cx);
                    })
                    .ok();
            }
            if predicate(self) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "timed out after {WAIT_TIMEOUT:?} waiting for: {description}"
            );
            thread::sleep(Duration::from_millis(2));
        }
    }

    /// Briefly pumps the background DB thread and UI loop to confirm an action did nothing.
    pub fn settle_briefly(&mut self) {
        for _ in 0..15 {
            self.cx.run_until_parked();
            if !self.cx.windows().is_empty() {
                self.draw();
            }
            thread::sleep(Duration::from_millis(2));
        }
    }

    /// Pumps the foreground executor briefly while holding an external SQLite write lock,
    /// staying well below the database's 1-second busy timeout.
    pub fn pump_while_locked(&mut self) {
        for _ in 0..5 {
            self.cx.run_until_parked();
            thread::sleep(Duration::from_millis(2));
        }
    }

    /// Waits until the `"tasks.items"` table exists on disk and initial load has settled.
    pub fn wait_for_schema(&mut self) {
        let file = self.paths.data_file();
        self.wait_until("tasks.items table created by migration", |_| {
            if !file.exists() {
                return false;
            }
            let Ok(conn) = rusqlite::Connection::open(&file) else {
                return false;
            };
            conn.prepare(r#"SELECT id, title, done, position, created FROM "tasks.items" LIMIT 1"#)
                .is_ok()
        });
        self.settle_briefly();
    }

    /// Reads every row from `"tasks.items"` directly from `<data>/data.sqlite`.
    pub fn db_tasks(&self) -> Vec<StoredTask> {
        let conn = rusqlite::Connection::open(self.paths.data_file())
            .expect("open pocket_tasks data.sqlite");
        let mut stmt = conn
            .prepare(
                r#"SELECT id, title, done, position, CAST(created AS TEXT)
                   FROM "tasks.items"
                   ORDER BY position ASC, id ASC"#,
            )
            .expect("query tasks.items with contract columns (id, title, done, position, created)");
        stmt.query_map([], |row| {
            Ok(StoredTask {
                id: row.get(0)?,
                title: row.get(1)?,
                done: row.get::<_, i64>(2)? != 0,
                position: row.get(3)?,
                created: row.get(4)?,
            })
        })
        .expect("map tasks.items rows")
        .map(|row| row.expect("decode tasks.items row"))
        .collect()
    }

    /// Installs a SQLite trigger that aborts subsequent inserts into `"tasks.items"`.
    pub fn install_fail_insert_trigger(&self) {
        let conn = rusqlite::Connection::open(self.paths.data_file())
            .expect("open pocket_tasks data.sqlite");
        conn.execute_batch(
            r#"CREATE TRIGGER "tasks.test_fail_insert"
               BEFORE INSERT ON "tasks.items"
               BEGIN
                   SELECT RAISE(ABORT, 'simulated write failure');
               END;"#,
        )
        .expect("install BEFORE INSERT abort trigger");
    }

    /// Removes the `BEFORE INSERT` abort trigger installed by [`Self::install_fail_insert_trigger`].
    pub fn remove_fail_insert_trigger(&self) {
        let conn = rusqlite::Connection::open(self.paths.data_file())
            .expect("open pocket_tasks data.sqlite");
        conn.execute_batch(r#"DROP TRIGGER IF EXISTS "tasks.test_fail_insert";"#)
            .expect("drop BEFORE INSERT abort trigger");
    }

    /// Acquires a SQLite write lock from a second connection until dropped or released.
    pub fn hold_write_lock(&self) -> SqliteWriteLock {
        SqliteWriteLock::acquire(&self.paths.data_file())
    }

    /// Flushes queued DB work via `cx.quit()` before dropping the app or home directory.
    pub fn quit_cleanly(self) {
        self.cx.quit();
        self.cx.run_until_parked();
    }
}

pub fn assert_titles_in_order(app: &mut RunningApp, expected: &[&str]) {
    let lines = app.rendered_lines();
    let mut previous_pos = None;
    for (index, &title) in expected.iter().enumerate() {
        let row_selector = format!("tasks-row-{index}");
        let bounds = app.bounds(&row_selector);
        if index > 0 {
            let prev_row = app.bounds(&format!("tasks-row-{}", index - 1));
            assert!(
                prev_row.top() < bounds.top(),
                "row {index} ({title:?}) must render below row {} (prev top {:?}, cur top {:?})",
                index - 1,
                prev_row.top(),
                bounds.top(),
            );
        }
        let pos = lines
            .iter()
            .position(|line| line == title)
            .unwrap_or_else(|| {
                panic!("expected task title {title:?} in rendered lines: {lines:#?}")
            });
        if let Some(prev) = previous_pos {
            assert!(
                prev < pos,
                "task title {title:?} at text index {pos} must appear after previous index {prev}: {lines:#?}"
            );
        }
        previous_pos = Some(pos);
    }
    let extra_row = format!("tasks-row-{}", expected.len());
    assert!(
        app.try_bounds(&extra_row).is_none(),
        "expected exactly {} visible task rows, but {extra_row:?} was also drawn",
        expected.len(),
    );
}

pub fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

pub fn read_catalog(rel_dir: &str, locale: &str) -> (PathBuf, String, Map<String, Value>) {
    let path = manifest_dir()
        .join(rel_dir)
        .join("locales")
        .join(format!("{locale}.json"));
    let source = fs::read_to_string(&path).unwrap_or_else(|err| {
        panic!(
            "catalog {} must exist and be readable: {err}",
            path.display()
        )
    });
    let value: Value = serde_json::from_str(&source)
        .unwrap_or_else(|err| panic!("catalog {} must be valid JSON: {err}", path.display()));
    let object = value
        .as_object()
        .unwrap_or_else(|| panic!("catalog {} must be a JSON object", path.display()))
        .clone();
    (path, source, object)
}

pub fn intern_selector(selector: &str) -> &'static str {
    static SELECTORS: LazyLock<Mutex<HashSet<&'static str>>> = LazyLock::new(Mutex::default);
    let mut set = SELECTORS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(&existing) = set.get(selector) {
        return existing;
    }
    let leaked: &'static str = Box::leak(selector.to_owned().into_boxed_str());
    set.insert(leaked);
    leaked
}

pub fn assert_catalog_dir_exists(rel_dir: &str) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(rel_dir)
        .join("locales");
    assert!(
        dir.is_dir(),
        "expected locales directory at {}",
        dir.display()
    );
}
