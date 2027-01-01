#![cfg(feature = "dev")]

//! Integration and template tests for `examples/undo_stack_tour` (`undo-stack` #73 part D):
//! - unset `UNDO_STACK_TOUR` does nothing, draws nothing, emits no `undo-stack-*` group, and logs
//!   no warning;
//! - unknown `UNDO_STACK_TOUR` logs a `WARN` and draws nothing;
//! - each case (`list`, `groups`, `saved`) draws one card titled `"Undo stack"` on the tour card
//!   template (`docs/src/development/ui-design-rules.md`) with the controls listed in the tour
//!   README (`examples/undo_stack_tour/README.md`);
//! - `list`: adding three items, renaming first, moving down, deleting last; drawn Edit menu names
//!   and enabled states at both ends; keys (`cmd-z`/`cmd-shift-z` on macOS, `ctrl-z`/`ctrl-y`/
//!   `ctrl-shift-z` elsewhere); undo to start and redo to end; the text field beside the list
//!   keeps its own undo and when empty disables Undo without reaching the list;
//! - `groups`: "Add Two Items" undoes in one step; quick "Move Down" presses (< 300 ms on the
//!   fake clock) coalesce (`result=grouped`) and undo together; slow moves (>= 300 ms) undo one
//!   by one; adding an item after undo drops the redo branch;
//! - `saved`: Saved/Unsaved card status and window edited marker follow Save, Undo, and Redo;
//!   "Open a Second Window" opens a second window with its own history and Undo; closing a window
//!   with unsaved changes prompts to save (`Cancel` keeps open, `Save All` runs `undo-stack-save`
//!   with `begun` and `saved` and closes); closing a Saved window closes without prompting;
//! - closing the card (`Close the card`) ends its undo target binding (and in `saved` removes its
//!   tracked document so the edited marker clears);
//! - no item name, typed text, document title, localized Edit menu phrase, or edit label key
//!   appears in any log line; nothing touches the disk outside `YARD_HOME` (and the tour saves
//!   only in memory, writing no files).
//!
//! Assumed seams for `examples/undo_stack_tour`:
//! - Added to workspace `Cargo.toml` members, added as optional dependency `undo_stack_tour` in
//!   `app/yard/Cargo.toml` (enabled by feature `dev`), and registered once in
//!   `app/yard/src/dev/review.rs` as `("undo_stack_tour", undo_stack_tour::init)`.
//! - Card prefix: `undo-stack-tour` (`undo-stack-tour-card`, `undo-stack-tour-title`,
//!   `undo-stack-tour-group-<n>`, `undo-stack-tour-group-<n>-heading`,
//!   `undo-stack-tour-group-<n>-status`), title `"Undo stack"`.
//! - Controls (debug selector, README label):
//!   - Shared across cases:
//!     - `undo-stack-tour-list` (focusable list region inside the bound undo scope, rendering each
//!       item in a `yard_ui::ListItem` with a default-size 14 px `Label`; item names are
//!       descriptive multi-character strings; any empty-state message uses small 12 px muted text)
//!     - `("undo-stack-tour-close-card", "Close the card")` (removes the card view, drops the
//!       `bind_undo_target` subscription, and in `saved` removes the `TrackedDocument`)
//!   - `list`:
//!     - starts with an empty list;
//!     - `("undo-stack-tour-add-item", "Add Item")` (localized `"Undo Add Item"` / `"Redo Add Item"`)
//!     - `("undo-stack-tour-rename-first", "Rename First")` (`"Undo Rename Item"` / `"Redo Rename Item"`)
//!     - `("undo-stack-tour-move-down", "Move Down")` (`"Undo Move Item"` / `"Redo Move Item"`)
//!     - `("undo-stack-tour-delete-last", "Delete Last")` (`"Undo Delete Item"` / `"Redo Delete Item"`)
//!     - `undo-stack-tour-text-field` (a `yard_ui::TextField` / `TextInput` beside the list)
//!   - `groups`:
//!     - starts with at least 4 initial items (selection at index 0, tracked in the undoable model
//!       so 3 consecutive `"Move Down"` presses move index 0 -> 1 -> 2 -> 3 and undoing restores
//!       selection to index 0);
//!     - constructs `UndoStack::with_clock` using GPUI's `cx.background_executor().now()` relative
//!       to stack creation so `cx.executor().advance_clock(...)` drives the 300 ms grouping window;
//!     - `("undo-stack-tour-add-two", "Add Two Items")` (single `stack.edit` adding 2 items;
//!       localized `"Undo Add Two Items"` / `"Redo Add Two Items"`)
//!     - `("undo-stack-tour-move-down", "Move Down")` (`stack.edit_keyed` with a fixed key;
//!       localized `"Undo Move Item"` / `"Redo Move Item"`)
//!     - `("undo-stack-tour-add-item", "Add Item")` (`stack.edit` adding 1 item; localized
//!       `"Undo Add Item"` / `"Redo Add Item"`)
//!   - `saved`:
//!     - starts clean (`Saved`) with an empty list, linked to a `TrackedDocument` in that window
//!       whose save callback saves in memory via `begin_save`, `saved`, `sync` and returns
//!       `SaveResult::Saved`;
//!     - `("undo-stack-tour-add-item", "Add Item")` (`"Undo Add Item"` / `"Redo Add Item"`)
//!     - `("undo-stack-tour-save", "Save")` (in-memory save via `begin_save`, `saved`, `sync`)
//!     - `("undo-stack-tour-open-second-window", "Open a Second Window")` (opens another window
//!       with its own `UndoStack` and `TrackedDocument`)
//!     - status line (`yard_ui::StatusLine`, 12 px) contains `"Saved"` when saved and `"Unsaved"`
//!       when unsaved.
//! - The bound `FocusHandle` encloses both `undo-stack-tour-list` and the list's action buttons so
//!   pressing buttons keeps focus inside the bound scope (preserving open groups across rapid
//!   `"Move Down"` clicks and letting Edit menu / keys target the list immediately).

mod tour_cards_support;

use gpui::{AnyWindowHandle, Modifiers, TestAppContext, VisualTestContext, WindowHandle, px};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    env,
    ffi::OsString,
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::Duration,
};
use tour_cards_support::{
    BootedTour, RenderTrace, TourSpec, approx, contains_rect, lock_tests,
    verify_tour_card_template_with_env,
    window_bars_support::{TextRecorder, bounds, click, draw, resize},
};
use tracing::Level;
use yard_shell::{AutostartBackend, Redo, SecretStore, Shell, TrayBackend, Undo, is_window_edited};
use yard_test::{TestApp, Trace, TraceGroup, capture_logs_on_all_threads, press_key};
use yard_ui::{A11yPreferences, Menu, set_system_a11y_preferences_for_test};

const ENV: &str = "UNDO_STACK_TOUR";
const EXT_NAME: &str = "undo_stack_tour";
const PREFIX: &str = "undo-stack-tour";
const TITLE: &str = "Undo stack";

const LIST: &str = "undo-stack-tour-list";
const TEXT_FIELD: &str = "undo-stack-tour-text-field";

const ADD_ITEM: (&str, &str) = ("undo-stack-tour-add-item", "Add Item");
const RENAME_FIRST: (&str, &str) = ("undo-stack-tour-rename-first", "Rename First");
const MOVE_DOWN: (&str, &str) = ("undo-stack-tour-move-down", "Move Down");
const DELETE_LAST: (&str, &str) = ("undo-stack-tour-delete-last", "Delete Last");
const ADD_TWO: (&str, &str) = ("undo-stack-tour-add-two", "Add Two Items");
const SAVE: (&str, &str) = ("undo-stack-tour-save", "Save");
const OPEN_SECOND_WINDOW: (&str, &str) =
    ("undo-stack-tour-open-second-window", "Open a Second Window");
const CLOSE_CARD: (&str, &str) = ("undo-stack-tour-close-card", "Close the card");

const ALL_BUTTONS: [(&str, &str); 8] = [
    ADD_ITEM,
    RENAME_FIRST,
    MOVE_DOWN,
    DELETE_LAST,
    ADD_TWO,
    SAVE,
    OPEN_SECOND_WINDOW,
    CLOSE_CARD,
];

const CLOSE_PROMPT_TITLE: &str = "Save changes to these documents before closing?";
const SAVE_ALL: &str = "Save All";
const CANCEL: &str = "Cancel";

const TEXT_FIELD_CANARY: &str = "scratch-note-canary-7f3a";

#[cfg(target_os = "macos")]
const UNDO_KEY: &str = "cmd-z";
#[cfg(not(target_os = "macos"))]
const UNDO_KEY: &str = "ctrl-z";

#[cfg(target_os = "macos")]
const REDO_KEYS: &[&str] = &["cmd-shift-z"];
#[cfg(not(target_os = "macos"))]
const REDO_KEYS: &[&str] = &["ctrl-y", "ctrl-shift-z"];

const REDIRECTED_ENV_VARS: [&str; 12] = [
    "HOME",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_CACHE_HOME",
    "XDG_STATE_HOME",
    "XDG_RUNTIME_DIR",
    "TMPDIR",
    "TMP",
    "TEMP",
];

const LOCALIZED_MENU_TITLES: [&str; 10] = [
    "Undo Add Item",
    "Redo Add Item",
    "Undo Rename Item",
    "Redo Rename Item",
    "Undo Move Item",
    "Redo Move Item",
    "Undo Delete Item",
    "Redo Delete Item",
    "Undo Add Two Items",
    "Redo Add Two Items",
];

const FORBIDDEN_LABEL_KEYS: [&str; 10] = [
    "add_item",
    "add-item",
    "rename_item",
    "rename-item",
    "move_item",
    "move-item",
    "delete_item",
    "delete-item",
    "add_two_items",
    "add-two-items",
];

const FORBIDDEN_FIELD_KEYS: [&str; 10] = [
    "label", "title", "item", "items", "name", "text", "content", "state", "path", "file",
];

fn registered_extensions() -> &'static [(&'static str, yard_app::Init)] {
    static EXTENSIONS: OnceLock<Vec<(&'static str, yard_app::Init)>> = OnceLock::new();
    EXTENSIONS.get_or_init(|| {
        let registered: Vec<_> = yard::dev::extensions()
            .into_iter()
            .filter(|(name, _)| *name == EXT_NAME)
            .collect();
        assert_eq!(
            registered.len(),
            1,
            "register examples/undo_stack_tour as \"undo_stack_tour\" exactly once in app/yard/src/dev/review.rs"
        );
        registered
    })
}

fn spec() -> TourSpec {
    TourSpec::simple(EXT_NAME, PREFIX, ENV, "list", registered_extensions())
        .with_expected_titles(&[TITLE])
}

// All tests in this binary hold `lock_tests()` while mutating process environment variables or cwd.
struct Environment {
    saved: Vec<(&'static str, Option<OsString>)>,
    working_directory: Option<PathBuf>,
}

impl Environment {
    fn new() -> Self {
        Self {
            saved: Vec::new(),
            working_directory: None,
        }
    }

    fn set(&mut self, key: &'static str, value: Option<&std::ffi::OsStr>) {
        self.saved.push((key, env::var_os(key)));
        // SAFETY: every test in this binary holds `lock_tests()` while mutating env vars.
        unsafe {
            match value {
                Some(value) => env::set_var(key, value),
                None => env::remove_var(key),
            }
        }
    }

    fn set_str(&mut self, key: &'static str, value: Option<&str>) {
        self.set(key, value.map(std::ffi::OsStr::new));
    }

    fn set_cwd(&mut self, dir: &Path) {
        if self.working_directory.is_none() {
            self.working_directory = Some(env::current_dir().unwrap());
        }
        env::set_current_dir(dir).unwrap();
    }
}

impl Drop for Environment {
    fn drop(&mut self) {
        if let Some(dir) = &self.working_directory {
            env::set_current_dir(dir).expect("restore working directory");
        }
        // SAFETY: caller still holds `lock_tests()`.
        unsafe {
            for (key, value) in self.saved.drain(..).rev() {
                match value {
                    Some(value) => env::set_var(key, value),
                    None => env::remove_var(key),
                }
            }
        }
    }
}

struct Sandbox {
    // Drop `_env` before `home_owner` so cwd is restored before TempDir deletes it.
    _env: Environment,
    home_owner: TestApp,
    home: PathBuf,
    outside: PathBuf,
    working_directory: PathBuf,
}

impl Sandbox {
    fn new(case: Option<&str>) -> Self {
        let mut bootstrap_cx = TestAppContext::single();
        let home_owner = TestApp::builder().boot(&mut bootstrap_cx);
        let home = home_owner
            .paths()
            .config_dir()
            .parent()
            .unwrap()
            .to_path_buf();
        bootstrap_cx.quit();
        bootstrap_cx.run_until_parked();
        drop(bootstrap_cx);

        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(&home).unwrap();

        let outside = home.with_file_name("outside-yard-home");
        let mut env = Environment::new();
        for &var in tour_cards_support::ALL_TOUR_ENV_VARS {
            env.set_str(var, None);
        }
        env.set_str(ENV, case);
        env.set("YARD_HOME", Some(home.as_os_str()));
        for key in REDIRECTED_ENV_VARS {
            let dir = outside.join(key);
            fs::create_dir_all(&dir).unwrap();
            env.set(key, Some(dir.as_os_str()));
        }
        let working_directory = outside.join("working-directory");
        fs::create_dir_all(&working_directory).unwrap();
        env.set_cwd(&working_directory);

        Self {
            _env: env,
            home_owner,
            home,
            outside,
            working_directory,
        }
    }

    fn boot(&self) -> Session {
        let extensions = tour_cards_support::instrument_extensions(registered_extensions());
        let text = Arc::new(TextRecorder::default());
        let mut cx = TestAppContext::build_with_text_system(
            gpui::TestDispatcher::new(0),
            None,
            text.clone(),
        );
        cx.update(|cx| {
            set_system_a11y_preferences_for_test(
                cx,
                A11yPreferences {
                    high_contrast: None,
                    reduce_motion: None,
                    text_scale: Some(1.0),
                },
            );
        });
        let paths = self.home_owner.paths();
        let pending = cx.update(|cx| {
            let app = yard::startup::application();
            cx.set_app_identity(app.product.identifier, app.product.name);
            yard::menus::register_catalogs(cx);
            yard_i18n::set_system_locale_for_tests(cx, Some("en"));
            yard_app::init_with_backends(
                cx,
                app,
                paths,
                &extensions,
                yard::menus::menus,
                &RefCell::new(yard_app::OpenUrls::default()),
                yard_app::Backends {
                    tray_backend: Some(TrayBackend::memory()),
                    secret_store: Some(SecretStore::memory()),
                    autostart_backend: Some(AutostartBackend::memory()),
                },
            );
            yard_app::open_window(cx, app, None, None)
        });
        cx.run_until_parked();
        let window: WindowHandle<Shell> = futures::FutureExt::now_or_never(pending)
            .expect("window open completed")
            .downcast::<Shell>()
            .expect("application opened a Shell window");
        cx.update(|cx| {
            yard_shell::files_ready(cx);
            #[cfg(target_os = "macos")]
            yard_shell::force_menu_bar(cx, true);
        });
        let first = AnyWindowHandle::from(window);
        tour_cards_support::open_requested_tour_pages(first, &mut cx);
        resize(first, &mut cx, 960., 780.);
        let mut session = Session { cx, first, text };
        session.activate(first);
        session
    }

    fn assert_nothing_written_outside_home(&self, context: &str) {
        let expected: BTreeSet<_> = REDIRECTED_ENV_VARS
            .into_iter()
            .map(|key| self.outside.join(key))
            .chain([self.working_directory.clone()])
            .collect();
        let actual = dir_entries(&self.outside);
        assert_eq!(actual, expected, "{context}: wrote outside YARD_HOME");
        for dir in actual {
            assert!(
                dir_entries(&dir).is_empty(),
                "{context}: wrote to {dir:?} outside YARD_HOME"
            );
        }
        assert_eq!(
            dir_entries(self.home.parent().unwrap()),
            BTreeSet::from([self.home.clone(), self.outside.clone()]),
            "{context}: wrote next to YARD_HOME"
        );
    }

    fn assert_no_tour_files_on_disk(&self, context: &str) {
        self.assert_nothing_written_outside_home(context);
        let files = tour_files_under(&self.home);
        assert!(
            files.is_empty(),
            "{context}: undo_stack_tour saves only in memory and must write no files, found {files:?}"
        );
    }
}

struct Session {
    cx: TestAppContext,
    first: AnyWindowHandle,
    text: Arc<TextRecorder>,
}

impl Session {
    fn visual(&self, window: AnyWindowHandle) -> VisualTestContext {
        VisualTestContext::from_window(window, &self.cx)
    }

    fn redraw(&mut self, window: AnyWindowHandle) {
        if self.cx.windows().contains(&window) {
            draw(window, &mut self.cx);
        } else {
            self.cx.run_until_parked();
        }
    }

    fn activate(&mut self, window: AnyWindowHandle) {
        self.visual(window)
            .update(|window, _| window.activate_window());
        self.cx.run_until_parked();
        self.redraw(window);
    }

    fn press(&mut self, window: AnyWindowHandle, selector: &'static str) {
        self.activate(window);
        click(&mut self.visual(window), selector);
        self.cx.run_until_parked();
        self.redraw(window);
        self.assert_no_host_side_effects(selector);
    }

    fn click_text_field(&mut self, window: AnyWindowHandle) {
        self.activate(window);
        let mut visual = self.visual(window);
        let field_rect = bounds(&mut visual, TEXT_FIELD);
        let target = visual
            .debug_bounds("text-field-box")
            .filter(|box_rect| contains_rect(field_rect, *box_rect))
            .unwrap_or(field_rect);
        visual.simulate_click(target.center(), Modifiers::default());
        drop(visual);
        self.cx.run_until_parked();
        self.redraw(window);
        let is_text_input = self.visual(window).update(|window, _| {
            window
                .context_stack()
                .iter()
                .any(|ctx| ctx.primary().is_some_and(|entry| entry.key == "TextInput"))
        });
        assert!(
            is_text_input,
            "clicking {TEXT_FIELD} must focus a TextInput control"
        );
    }

    fn type_text(&mut self, window: AnyWindowHandle, input: &str) {
        let mut visual = self.visual(window);
        visual.simulate_input(input);
        drop(visual);
        self.cx.run_until_parked();
        self.redraw(window);
    }

    fn send_key(&mut self, window: AnyWindowHandle, key: &str) {
        let mut visual = self.visual(window);
        press_key(&mut visual, key);
        drop(visual);
        self.cx.run_until_parked();
        self.redraw(window);
    }

    fn advance_clock(&mut self, window: AnyWindowHandle, duration: Duration) {
        self.cx.executor().advance_clock(duration);
        self.cx.run_until_parked();
        self.redraw(window);
    }

    fn action_availability(&mut self, window: AnyWindowHandle) -> (bool, bool) {
        self.redraw(window);
        self.visual(window).update(|window, cx| {
            (
                window.is_action_available(&Undo, cx),
                window.is_action_available(&Redo, cx),
            )
        })
    }

    /// Opens the drawn Edit menu (`app-menu-2`) in `window` and returns `((undo_label, undo_enabled), (redo_label, redo_enabled))`.
    fn open_edit_menu(&mut self, window: AnyWindowHandle) -> ((String, bool), (String, bool)) {
        self.activate(window);
        let mut visual = self.visual(window);
        click(&mut visual, "app-menu-2");
        let (_, _, rows) = visual.update(|window, cx| {
            Menu::a11y_nodes(window, cx).expect("open Edit menu accessibility nodes")
        });
        assert!(rows.len() >= 2, "Edit menu must have Undo and Redo rows");
        (
            (
                rows[0].1.label().unwrap_or_default().to_owned(),
                !rows[0].1.is_disabled(),
            ),
            (
                rows[1].1.label().unwrap_or_default().to_owned(),
                !rows[1].1.is_disabled(),
            ),
        )
    }

    fn close_menu(&mut self, window: AnyWindowHandle) {
        let mut visual = self.visual(window);
        if visual.debug_bounds("menu-surface").is_some() {
            press_key(&mut visual, "escape");
            drop(visual);
            self.redraw(window);
            let mut visual = self.visual(window);
            press_key(&mut visual, "escape");
            drop(visual);
            self.redraw(window);
        }
        assert!(
            self.visual(window).debug_bounds("menu-surface").is_none(),
            "Edit menu must close cleanly"
        );
    }

    fn choose_edit_undo(&mut self, window: AnyWindowHandle) -> ((String, bool), (String, bool)) {
        let state = self.open_edit_menu(window);
        assert!(state.0.1, "expected Edit Undo to be enabled: {state:?}");
        click(&mut self.visual(window), "menu-row-0");
        self.cx.run_until_parked();
        self.redraw(window);
        state
    }

    fn choose_edit_redo(&mut self, window: AnyWindowHandle) -> ((String, bool), (String, bool)) {
        let state = self.open_edit_menu(window);
        assert!(state.1.1, "expected Edit Redo to be enabled: {state:?}");
        click(&mut self.visual(window), "menu-row-1");
        self.cx.run_until_parked();
        self.redraw(window);
        state
    }

    fn peek_edit_menu(&mut self, window: AnyWindowHandle) -> ((String, bool), (String, bool)) {
        let state = self.open_edit_menu(window);
        self.close_menu(window);
        state
    }

    /// Shapes only `window` in isolation so multi-window tests never mix text from another window.
    fn shaped_sized_in(&mut self, window: AnyWindowHandle) -> Vec<(String, gpui::Pixels)> {
        self.cx.run_until_parked();
        self.text.lines.lock().unwrap().clear();
        self.text.sized.lock().unwrap().clear();
        self.cx
            .read(|cx| cx.text_system().add_fonts(vec![]).unwrap());
        window
            .update(&mut self.cx, |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            })
            .unwrap();
        self.text.sized.lock().unwrap().clone()
    }

    fn lines_at_size(&mut self, window: AnyWindowHandle, size_px: f32) -> Vec<String> {
        self.shaped_sized_in(window)
            .into_iter()
            .filter(|(text, sz)| !text.is_empty() && approx(*sz, px(size_px)))
            .map(|(text, _)| text)
            .collect()
    }

    fn all_lines_in(&mut self, window: AnyWindowHandle) -> Vec<String> {
        self.shaped_sized_in(window)
            .into_iter()
            .map(|(text, _)| text)
            .collect()
    }

    fn is_edited(&mut self, window: AnyWindowHandle) -> bool {
        self.redraw(window);
        self.visual(window)
            .update(|window, cx| is_window_edited(window, cx))
    }

    fn request_close(&mut self, window: AnyWindowHandle) {
        self.activate(window);
        let mut visual = self.visual(window);
        // The test platform otherwise keeps a closed window as its active window.
        visual.deactivate_window();
        let closed_immediately = visual.simulate_close();
        drop(visual);
        assert!(
            !closed_immediately,
            "YARD close guard owns the window close commit"
        );
        self.cx.run_until_parked();
        self.redraw(window);
    }

    fn answer_prompt(&mut self, label: &str) {
        self.cx.simulate_prompt_answer(label);
        self.cx.run_until_parked();
    }

    fn assert_no_host_side_effects(&self, context: &str) {
        assert!(
            !self.cx.did_prompt_for_paths(),
            "{context}: tour must never open a system open-file dialog"
        );
        assert!(
            !self.cx.did_prompt_for_new_path(),
            "{context}: tour must never open a system save-file dialog"
        );
        assert_eq!(
            self.cx.opened_url(),
            None,
            "{context}: tour must never open an external URL"
        );
    }

    fn shutdown(self) {
        self.assert_no_host_side_effects("shutdown");
        self.cx.quit();
        self.cx.run_until_parked();
    }
}

fn dir_entries(path: &Path) -> BTreeSet<PathBuf> {
    fs::read_dir(path)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect()
}

/// Collects any regular files outside YARD's own config/logs/cache/themes/shell-state paths.
fn tour_files_under(home: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(home: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let rel = path.strip_prefix(home).unwrap_or(&path);
            let mut comps = rel.components();
            let first = comps.next().and_then(|c| c.as_os_str().to_str());
            if matches!(first, Some("config" | "logs" | "cache" | "themes")) {
                continue;
            }
            if first == Some("data") {
                let second = comps.next().and_then(|c| c.as_os_str().to_str());
                if matches!(second, Some("store")) {
                    continue;
                }
                if let Some(name) = second
                    && (name.starts_with("data.sqlite")
                        || matches!(
                            name,
                            "layout.json" | "state.json" | "session.json" | "window.json"
                        ))
                {
                    continue;
                }
            }
            if path.is_dir() {
                walk(home, &path, out);
            } else if path.is_file()
                && let Ok(bytes) = fs::read(&path)
            {
                out.insert(path, bytes);
            }
        }
    }
    let mut files = BTreeMap::new();
    walk(home, home, &mut files);
    files
}

fn subtract_multiset(lines: &[String], baseline: &[String]) -> Vec<String> {
    let mut remaining: Vec<&str> = baseline.iter().map(String::as_str).collect();
    let mut out = Vec::new();
    for line in lines {
        if let Some(pos) = remaining.iter().position(|&b| b == line.as_str()) {
            remaining.remove(pos);
        } else {
            out.push(line.clone());
        }
    }
    out
}

fn same_multiset(a: &[String], b: &[String]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut sa = a.to_vec();
    let mut sb = b.to_vec();
    sa.sort();
    sb.sort();
    sa == sb
}

fn has_exact_word(text: &str, word: &str) -> bool {
    text.split(|ch: char| !ch.is_ascii_alphabetic())
        .any(|part| part == word)
}

fn changed_lines(before: &[String], after: &[String]) -> Vec<String> {
    after
        .iter()
        .filter(|line| !before.contains(line))
        .cloned()
        .collect()
}

fn groups_named(trace: &Trace, name: &str) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|group| group.name == name)
        .collect()
}

fn debug_results(trace: &Trace, span_name: &str) -> Vec<String> {
    groups_named(trace, span_name)
        .into_iter()
        .map(|group| {
            assert_eq!(group.level, Level::INFO, "{group:#?}");
            let scope = group
                .fields
                .get("scope")
                .map(|v| v.trim_matches('"'))
                .unwrap_or_default();
            assert!(
                !scope.is_empty(),
                "{span_name} must carry a non-empty scope: {group:#?}"
            );
            assert_eq!(
                group.fields.len(),
                1,
                "{span_name} must carry only scope: {group:#?}"
            );
            let lines = trace.lines_in(&group);
            let debug_line = lines
                .iter()
                .rev()
                .find(|line| line.level == Level::DEBUG)
                .unwrap_or_else(|| panic!("{span_name} must emit a DEBUG result line: {lines:#?}"));
            debug_line
                .fields
                .get("result")
                .map(|v| v.trim_matches('"').to_owned())
                .unwrap_or_else(|| panic!("{span_name} DEBUG line missing result: {debug_line:#?}"))
        })
        .collect()
}

fn is_undo_span(name: &str) -> bool {
    matches!(
        name,
        "undo-stack-edit"
            | "undo-stack-undo"
            | "undo-stack-redo"
            | "undo-stack-reset"
            | "undo-stack-save"
    )
}

fn is_undo_or_tour_target(target: &str) -> bool {
    target.starts_with(EXT_NAME) || target.contains("undo_stack")
}

/// Checks that:
/// - no item name, typed text, document title, or localized Edit menu phrase appears in ANY log
///   line (trace group, trace line, or diagnostic record) across the entire app;
/// - no edit label key, forbidden field key, or `YARD_HOME` path leaks in any `undo-stack-*` or
///   `undo_stack_tour` log line.
fn assert_no_sensitive_data_in_logs(
    trace: &Trace,
    context: &str,
    forbidden_everywhere: &[String],
    home: &Path,
) {
    let mut global_dump = String::new();
    for group in trace.groups() {
        let _ = write!(global_dump, "group({} {:?}) ", group.name, group.fields);
    }
    for line in trace.lines() {
        let _ = write!(global_dump, "line({:?} {:?}) ", line.message, line.fields);
    }
    for record in trace.records() {
        let _ = write!(global_dump, "record({:?}) ", record.message);
    }

    for needle in forbidden_everywhere
        .iter()
        .map(String::as_str)
        .chain(LOCALIZED_MENU_TITLES)
    {
        assert!(
            needle.chars().count() >= 2,
            "{context}: privacy check needle {needle:?} is too short to be meaningful"
        );
        assert!(
            !global_dump.contains(needle),
            "{context}: forbidden text {needle:?} leaked into logs:\n{global_dump}"
        );
    }

    let undo_group_ids: Vec<u64> = trace
        .groups()
        .into_iter()
        .filter(|group| is_undo_span(&group.name) || is_undo_or_tour_target(&group.target))
        .map(|group| group.id)
        .collect();

    let mut undo_dump = String::new();
    for group in trace.groups() {
        if undo_group_ids.contains(&group.id) {
            for key in group.fields.keys() {
                assert!(
                    !FORBIDDEN_FIELD_KEYS.contains(&key.as_str()),
                    "{context}: forbidden field {key:?} in group {group:#?}"
                );
            }
            let _ = write!(undo_dump, "group({} {:?}) ", group.name, group.fields);
        }
    }
    for line in trace.lines() {
        let in_undo_group = line.group.is_some_and(|id| undo_group_ids.contains(&id));
        if in_undo_group || is_undo_or_tour_target(&line.target) {
            for key in line.fields.keys() {
                assert!(
                    !FORBIDDEN_FIELD_KEYS.contains(&key.as_str()),
                    "{context}: forbidden field {key:?} in line {line:#?}"
                );
            }
            let _ = write!(undo_dump, "line({:?} {:?}) ", line.message, line.fields);
        }
    }
    for record in trace.records() {
        if is_undo_or_tour_target(&record.target) {
            let _ = write!(undo_dump, "record({:?}) ", record.message);
        }
    }

    for label_key in FORBIDDEN_LABEL_KEYS {
        assert!(
            !undo_dump.contains(label_key),
            "{context}: edit label key {label_key:?} leaked into undo/tour logs:\n{undo_dump}"
        );
    }
    let home_str = home.to_string_lossy();
    assert!(
        !undo_dump.contains(home_str.as_ref()),
        "{context}: YARD_HOME leaked into undo/tour logs:\n{undo_dump}"
    );
}

fn assert_no_network_or_file_dialog_spans(trace: &Trace, context: &str) {
    for group in trace.groups() {
        assert!(
            !matches!(
                group.name.as_str(),
                "http-request"
                    | "sse-stream"
                    | "sse-connect"
                    | "websocket-connection"
                    | "file-dialog-open"
                    | "file-dialog-save"
                    | "external-reveal"
                    | "external-open-path"
                    | "external-open-url"
            ),
            "{context}: tour must never perform network or system file dialog work, saw {group:#?}"
        );
    }
}

fn known_chrome_and_buttons() -> Vec<&'static str> {
    let mut known: Vec<&'static str> = ALL_BUTTONS.iter().map(|(_, label)| *label).collect();
    known.extend([
        "Yard", "YARD", "File", "Edit", "View", "Window", TITLE, "list", "groups", "saved",
    ]);
    known
}

fn collect_non_chrome_items(lines_14: &[String], out: &mut BTreeSet<String>, root_tab_title: &str) {
    let known = known_chrome_and_buttons();
    for line in lines_14 {
        let trimmed = line.trim();
        if trimmed.chars().count() >= 2 && trimmed != root_tab_title && !known.contains(&trimmed) {
            out.insert(trimmed.to_owned());
        }
    }
}

// ---------------------------------------------------------------------------
// 1. Unset & unknown UNDO_STACK_TOUR cases.
// ---------------------------------------------------------------------------

#[test]
fn unset_draws_nothing_unknown_draws_one_refusal_card_and_warns() {
    let _lock = lock_tests();
    let mut env = Environment::new();
    env.set_str(ENV, None);

    let spec = spec();
    let baseline = BootedTour::open_custom(&[], None, &[], 16., 960., 780.).shaped_lines();

    for case in [None, Some("not-an-undo-stack-case")] {
        env.set_str(ENV, None);
        capture_logs_on_all_threads(|trace| {
            let mut tour = BootedTour::open_with_env(spec, case, 16., 960., 780.);
            let render = RenderTrace::default();
            tour.redraw_capturing_in(trace, &render);

            assert_eq!(
                render.snapshot().cards,
                usize::from(case.is_some()),
                "case={case:?}"
            );
            assert!(
                tour.visual().debug_bounds(spec.card_selector()).is_none(),
                "case={case:?} must not draw a card"
            );
            tour_cards_support::assert_refused_page(
                &mut tour,
                &baseline,
                "undo_stack_tour",
                case.is_some(),
            );
            assert_eq!(tour.cx.windows().len(), 1);
            assert!(
                groups_named(trace, "undo-stack-edit").is_empty()
                    && groups_named(trace, "undo-stack-undo").is_empty()
                    && groups_named(trace, "undo-stack-redo").is_empty()
                    && groups_named(trace, "undo-stack-save").is_empty(),
                "case={case:?} must emit no undo-stack operation groups"
            );

            assert_no_network_or_file_dialog_spans(trace, "unset-or-unknown");
            trace.assert_no_errors();

            let warned = trace.records().iter().any(|record| {
                record.level == log::Level::Warn
                    && (record.target.starts_with(EXT_NAME) || record.message.contains(ENV))
            }) || trace.lines().iter().any(|line| {
                line.level == Level::WARN
                    && (line.target.starts_with(EXT_NAME)
                        || line.message.contains(ENV)
                        || line.fields.values().any(|value| value == ENV))
            });
            assert_eq!(
                warned,
                case.is_some(),
                "only an unknown {ENV} case must emit a WARN (case={case:?}, records={:#?}, lines={:#?})",
                trace.records(),
                trace.lines()
            );

            assert!(!tour.cx.did_prompt_for_paths());
            assert!(!tour.cx.did_prompt_for_new_path());
            assert_eq!(tour.cx.opened_url(), None);

            tour.cx.quit();
            tour.cx.run_until_parked();
        });
    }
}

// ---------------------------------------------------------------------------
// 2. Tour card template and per-case controls.
// ---------------------------------------------------------------------------

#[test]
fn each_case_draws_one_template_card_with_its_controls() {
    let _lock = lock_tests();
    let mut env = Environment::new();
    env.set_str(ENV, None);

    const LIST_EXTRA: [&str; 7] = [
        LIST,
        ADD_ITEM.0,
        RENAME_FIRST.0,
        MOVE_DOWN.0,
        DELETE_LAST.0,
        TEXT_FIELD,
        CLOSE_CARD.0,
    ];
    const GROUPS_EXTRA: [&str; 5] = [LIST, ADD_TWO.0, MOVE_DOWN.0, ADD_ITEM.0, CLOSE_CARD.0];
    const SAVED_EXTRA: [&str; 5] = [LIST, ADD_ITEM.0, SAVE.0, OPEN_SECOND_WINDOW.0, CLOSE_CARD.0];

    struct CaseCheck {
        case: &'static str,
        spec: TourSpec,
        expected_buttons: &'static [(&'static str, &'static str)],
        expected_regions: &'static [&'static str],
        forbidden_selectors: &'static [&'static str],
    }

    let cases = [
        CaseCheck {
            case: "list",
            spec: spec().with_extra_children(&LIST_EXTRA),
            expected_buttons: &[ADD_ITEM, RENAME_FIRST, MOVE_DOWN, DELETE_LAST, CLOSE_CARD],
            expected_regions: &[LIST, TEXT_FIELD],
            forbidden_selectors: &[ADD_TWO.0, SAVE.0, OPEN_SECOND_WINDOW.0],
        },
        CaseCheck {
            case: "groups",
            spec: spec().with_extra_children(&GROUPS_EXTRA),
            expected_buttons: &[ADD_TWO, MOVE_DOWN, ADD_ITEM, CLOSE_CARD],
            expected_regions: &[LIST],
            forbidden_selectors: &[
                RENAME_FIRST.0,
                DELETE_LAST.0,
                TEXT_FIELD,
                SAVE.0,
                OPEN_SECOND_WINDOW.0,
            ],
        },
        CaseCheck {
            case: "saved",
            spec: spec().with_extra_children(&SAVED_EXTRA),
            expected_buttons: &[ADD_ITEM, SAVE, OPEN_SECOND_WINDOW, CLOSE_CARD],
            expected_regions: &[LIST],
            forbidden_selectors: &[
                RENAME_FIRST.0,
                MOVE_DOWN.0,
                DELETE_LAST.0,
                TEXT_FIELD,
                ADD_TWO.0,
            ],
        },
    ];

    for CaseCheck {
        case,
        spec: case_spec,
        expected_buttons,
        expected_regions,
        forbidden_selectors,
    } in cases
    {
        env.set_str(ENV, None);
        verify_tour_card_template_with_env(case_spec, case);

        env.set_str(ENV, None);
        let mut tour = BootedTour::open_with_env(case_spec, Some(case), 16., 960., 780.);
        let render = RenderTrace::default();
        tour.redraw_capturing(&render);
        assert_eq!(
            render.snapshot().cards,
            1,
            "{case}: expected exactly one yard_ui::Card"
        );

        let lines = tour.shaped_lines();
        assert_eq!(
            lines.iter().filter(|line| line.as_str() == TITLE).count(),
            2,
            "{case}: expected exactly one {TITLE:?} card title; shaped={lines:?}"
        );

        let mut visual = tour.visual();
        let card = bounds(&mut visual, case_spec.card_selector());
        for &(selector, label) in expected_buttons {
            let rect = bounds(&mut visual, selector);
            assert!(
                contains_rect(card, rect),
                "{case}: button {selector} ({rect:?}) must sit inside card ({card:?})"
            );
            assert!(
                lines.iter().any(|line| line == label),
                "{case}: expected button label {label:?} for {selector}; shaped={lines:?}"
            );
        }
        for &selector in expected_regions {
            let rect = bounds(&mut visual, selector);
            assert!(
                contains_rect(card, rect),
                "{case}: control {selector} ({rect:?}) must sit inside card ({card:?})"
            );
        }
        for &selector in forbidden_selectors {
            assert!(
                visual.debug_bounds(selector).is_none(),
                "{case}: must not draw another case's control {selector}"
            );
        }
        assert!(
            !visual.update(|window, cx| is_window_edited(window, cx)),
            "{case}: window must start clean"
        );

        drop(visual);
        tour.cx.quit();
        tour.cx.run_until_parked();
    }
}

// ---------------------------------------------------------------------------
// 3. `list`: Add x3, Rename First, Move Down, Delete Last; Edit menu names and
//    enabled states to both ends; keys; text field isolation; log redaction.
// ---------------------------------------------------------------------------

#[test]
fn list_case_exercises_edit_menu_keys_text_field_isolation_and_redacts_logs() {
    let _lock = lock_tests();

    capture_logs_on_all_threads(|trace| {
        let sandbox = Sandbox::new(Some("list"));
        let mut session = sandbox.boot();
        let win = session.first;

        let baseline_14 = session.lines_at_size(win, 14.);
        let mut seen_item_names: BTreeSet<String> = BTreeSet::new();
        let list_items = |session: &mut Session| -> Vec<String> {
            subtract_multiset(&session.lines_at_size(win, 14.), &baseline_14)
        };

        // Click in the list: starts empty with Undo & Redo disabled.
        session.press(win, LIST);
        assert!(
            list_items(&mut session).is_empty(),
            "list case must start with an empty list"
        );
        assert_eq!(
            session.peek_edit_menu(win),
            (("Undo".into(), false), ("Redo".into(), false))
        );
        assert_eq!(session.action_availability(win), (false, false));

        let items_0 = list_items(&mut session);

        // Press "Add Item" three times.
        session.press(win, ADD_ITEM.0);
        let items_1 = list_items(&mut session);
        assert_eq!(
            items_1.len(),
            1,
            "first Add Item must add 1 item: {items_1:?}"
        );
        assert_eq!(
            session.peek_edit_menu(win),
            (("Undo Add Item".into(), true), ("Redo".into(), false))
        );

        session.press(win, ADD_ITEM.0);
        let items_2 = list_items(&mut session);
        assert_eq!(
            items_2.len(),
            2,
            "second Add Item must add a second item: {items_2:?}"
        );
        assert_ne!(items_2[0], items_2[1]);

        session.press(win, ADD_ITEM.0);
        let items_3 = list_items(&mut session);
        assert_eq!(
            items_3.len(),
            3,
            "third Add Item must yield 3 items: {items_3:?}"
        );
        assert_eq!(
            session.peek_edit_menu(win),
            (("Undo Add Item".into(), true), ("Redo".into(), false))
        );

        // Press "Rename First".
        session.press(win, RENAME_FIRST.0);
        let items_4 = list_items(&mut session);
        assert_eq!(
            items_4.len(),
            3,
            "Rename First must keep 3 items: {items_4:?}"
        );
        assert_ne!(
            items_4[0], items_3[0],
            "Rename First must change the first item's name"
        );
        assert_eq!(items_4[1..], items_3[1..]);
        assert_eq!(
            session.peek_edit_menu(win),
            (("Undo Rename Item".into(), true), ("Redo".into(), false))
        );

        // Press "Move Down".
        session.press(win, MOVE_DOWN.0);
        let items_5 = list_items(&mut session);
        assert_eq!(items_5.len(), 3, "Move Down must keep 3 items: {items_5:?}");
        assert_ne!(items_5, items_4, "Move Down must reorder the list");
        assert!(
            same_multiset(&items_5, &items_4),
            "Move Down must keep the same items: before={items_4:?}, after={items_5:?}"
        );
        assert_eq!(
            session.peek_edit_menu(win),
            (("Undo Move Item".into(), true), ("Redo".into(), false))
        );

        // Press "Delete Last".
        session.press(win, DELETE_LAST.0);
        let items_6 = list_items(&mut session);
        assert_eq!(
            items_6,
            items_5[..2],
            "Delete Last must remove the last item: before={items_5:?}, after={items_6:?}"
        );
        assert_eq!(
            session.peek_edit_menu(win),
            (("Undo Delete Item".into(), true), ("Redo".into(), false))
        );
        assert_eq!(session.action_availability(win), (true, false));

        for state in [&items_1, &items_2, &items_3, &items_4, &items_5, &items_6] {
            for item in state {
                seen_item_names.insert(item.clone());
            }
        }

        // Open Edit: Undo all the way to the start, checking names and enabled states at each step.
        assert_eq!(
            session.choose_edit_undo(win),
            (("Undo Delete Item".into(), true), ("Redo".into(), false))
        );
        assert_eq!(list_items(&mut session), items_5);

        assert_eq!(
            session.choose_edit_undo(win),
            (
                ("Undo Move Item".into(), true),
                ("Redo Delete Item".into(), true)
            )
        );
        assert_eq!(list_items(&mut session), items_4);

        assert_eq!(
            session.choose_edit_undo(win),
            (
                ("Undo Rename Item".into(), true),
                ("Redo Move Item".into(), true)
            )
        );
        assert_eq!(list_items(&mut session), items_3);

        assert_eq!(
            session.choose_edit_undo(win),
            (
                ("Undo Add Item".into(), true),
                ("Redo Rename Item".into(), true)
            )
        );
        assert_eq!(list_items(&mut session), items_2);

        assert_eq!(
            session.choose_edit_undo(win),
            (
                ("Undo Add Item".into(), true),
                ("Redo Add Item".into(), true)
            )
        );
        assert_eq!(list_items(&mut session), items_1);

        assert_eq!(
            session.choose_edit_undo(win),
            (
                ("Undo Add Item".into(), true),
                ("Redo Add Item".into(), true)
            )
        );
        assert_eq!(list_items(&mut session), items_0);

        // Start end: Undo disabled, Redo enabled.
        assert_eq!(
            session.peek_edit_menu(win),
            (("Undo".into(), false), ("Redo Add Item".into(), true))
        );
        assert_eq!(session.action_availability(win), (false, true));

        // Open Edit: Redo all the way to the end.
        struct RedoStep<'a> {
            undo: (&'static str, bool),
            redo: (&'static str, bool),
            expected_items: &'a [String],
        }
        let redo_expectations = [
            RedoStep {
                undo: ("Undo", false),
                redo: ("Redo Add Item", true),
                expected_items: &items_1,
            },
            RedoStep {
                undo: ("Undo Add Item", true),
                redo: ("Redo Add Item", true),
                expected_items: &items_2,
            },
            RedoStep {
                undo: ("Undo Add Item", true),
                redo: ("Redo Add Item", true),
                expected_items: &items_3,
            },
            RedoStep {
                undo: ("Undo Add Item", true),
                redo: ("Redo Rename Item", true),
                expected_items: &items_4,
            },
            RedoStep {
                undo: ("Undo Rename Item", true),
                redo: ("Redo Move Item", true),
                expected_items: &items_5,
            },
            RedoStep {
                undo: ("Undo Move Item", true),
                redo: ("Redo Delete Item", true),
                expected_items: &items_6,
            },
        ];
        for step in redo_expectations {
            assert_eq!(
                session.choose_edit_redo(win),
                (
                    (step.undo.0.into(), step.undo.1),
                    (step.redo.0.into(), step.redo.1)
                )
            );
            assert_eq!(list_items(&mut session), step.expected_items);
        }

        // Far end: Undo enabled, Redo disabled.
        assert_eq!(
            session.peek_edit_menu(win),
            (("Undo Delete Item".into(), true), ("Redo".into(), false))
        );
        assert_eq!(session.action_availability(win), (true, false));

        // Keyboard shortcuts do the same on the list.
        session.send_key(win, UNDO_KEY);
        assert_eq!(list_items(&mut session), items_5);
        assert_eq!(
            session.peek_edit_menu(win),
            (
                ("Undo Move Item".into(), true),
                ("Redo Delete Item".into(), true)
            )
        );
        for &redo_key in REDO_KEYS {
            session.send_key(win, redo_key);
            assert_eq!(
                list_items(&mut session),
                items_6,
                "redo key {redo_key} must redo the list"
            );
            session.send_key(win, UNDO_KEY);
            assert_eq!(list_items(&mut session), items_5);
        }
        session.send_key(win, REDO_KEYS[0]);
        assert_eq!(list_items(&mut session), items_6);

        // Text field beside the list: empty text field disables Undo and never reaches the list.
        let undos_before_text = groups_named(trace, "undo-stack-undo").len();
        let redos_before_text = groups_named(trace, "undo-stack-redo").len();

        session.click_text_field(win);
        assert_eq!(
            session.peek_edit_menu(win),
            (("Undo".into(), false), ("Redo".into(), false)),
            "empty text field must show plain disabled Undo/Redo and must not expose list history"
        );
        assert_eq!(session.action_availability(win), (false, false));

        session.send_key(win, UNDO_KEY);
        assert_eq!(
            list_items(&mut session),
            items_6,
            "Undo in an empty text field must not reach the list"
        );
        assert_eq!(
            groups_named(trace, "undo-stack-undo").len(),
            undos_before_text,
            "Undo in an empty text field must not touch the list's UndoStack"
        );

        // Type in text field, then Undo there -> undoes typing only; list stays untouched.
        session.type_text(win, TEXT_FIELD_CANARY);
        assert!(
            session
                .all_lines_in(win)
                .iter()
                .any(|line| line.contains(TEXT_FIELD_CANARY)),
            "typed text must appear in the text field"
        );
        assert_eq!(
            session.peek_edit_menu(win),
            (("Undo".into(), true), ("Redo".into(), false))
        );
        assert_eq!(session.action_availability(win), (true, false));

        session.send_key(win, UNDO_KEY);
        assert!(
            !session
                .all_lines_in(win)
                .iter()
                .any(|line| line.contains(TEXT_FIELD_CANARY)),
            "Undo in the text field must undo the typed text"
        );
        assert_eq!(
            list_items(&mut session),
            items_6,
            "Undo in the text field must leave the list untouched"
        );
        assert_eq!(
            groups_named(trace, "undo-stack-undo").len(),
            undos_before_text
        );

        // Now text field is empty again: Undo is disabled and pressing Undo still does not reach the list.
        assert_eq!(
            session.peek_edit_menu(win),
            (("Undo".into(), false), ("Redo".into(), true))
        );
        assert_eq!(session.action_availability(win), (false, true));
        session.send_key(win, UNDO_KEY);
        assert_eq!(list_items(&mut session), items_6);
        assert_eq!(
            groups_named(trace, "undo-stack-undo").len(),
            undos_before_text
        );

        // Redo in the text field restores the typing only.
        session.send_key(win, REDO_KEYS[0]);
        assert!(
            session
                .all_lines_in(win)
                .iter()
                .any(|line| line.contains(TEXT_FIELD_CANARY))
        );
        assert_eq!(
            groups_named(trace, "undo-stack-redo").len(),
            redos_before_text
        );

        // Clicking back in the list shows its history is completely intact.
        session.press(win, LIST);
        assert_eq!(
            session.peek_edit_menu(win),
            (("Undo Delete Item".into(), true), ("Redo".into(), false))
        );
        assert_eq!(session.action_availability(win), (true, false));

        session.shutdown();

        let edit_results = debug_results(trace, "undo-stack-edit");
        assert_eq!(
            edit_results,
            vec![
                "recorded", "recorded", "recorded", "recorded", "recorded", "recorded"
            ],
            "list case must emit 6 recorded undo-stack-edit groups"
        );
        let undo_results = debug_results(trace, "undo-stack-undo");
        assert!(
            undo_results.len() >= 7 && undo_results.iter().all(|r| r == "undone"),
            "list case undo groups must all report result=undone: {undo_results:?}"
        );
        let redo_results = debug_results(trace, "undo-stack-redo");
        assert!(
            redo_results.len() >= 7 && redo_results.iter().all(|r| r == "redone"),
            "list case redo groups must all report result=redone: {redo_results:?}"
        );

        assert_no_network_or_file_dialog_spans(trace, "list-case");
        trace.assert_no_errors();

        let mut forbidden: Vec<String> = seen_item_names.into_iter().collect();
        forbidden.push(TEXT_FIELD_CANARY.to_owned());
        assert!(
            forbidden.len() >= 4,
            "must have collected all added and renamed item names: {forbidden:?}"
        );
        assert_no_sensitive_data_in_logs(trace, "list-case", &forbidden, &sandbox.home);
        sandbox.assert_no_tour_files_on_disk("list-case");
    });
}

// ---------------------------------------------------------------------------
// 4. `groups`: "Add Two Items" in one step, quick vs slow moves on the fake
//    clock, and a new branch dropping redo.
// ---------------------------------------------------------------------------

#[test]
fn groups_case_exercises_compound_edit_fake_clock_grouping_and_branch_drop() {
    let _lock = lock_tests();

    capture_logs_on_all_threads(|trace| {
        let sandbox = Sandbox::new(Some("groups"));
        let mut session = sandbox.boot();
        let win = session.first;
        // Read chrome independently of shaping caches and font-size collector order.
        let root_tab_title = session
            .visual(win)
            .window_title()
            .expect("root page tab title");

        let mut seen_item_names: BTreeSet<String> = BTreeSet::new();
        session.press(win, LIST);

        let initial_14 = session.lines_at_size(win, 14.);
        collect_non_chrome_items(&initial_14, &mut seen_item_names, &root_tab_title);
        assert!(
            seen_item_names.len() >= 4,
            "groups case must start with at least 4 items so 3 Move Down steps work without hitting the end; initial_14={initial_14:?}"
        );
        assert_eq!(
            session.peek_edit_menu(win),
            (("Undo".into(), false), ("Redo".into(), false))
        );

        // 1. "Add Two Items" adds two items as one undo entry and undoes in one step.
        session.press(win, ADD_TWO.0);
        let after_add_two = session.lines_at_size(win, 14.);
        collect_non_chrome_items(&after_add_two, &mut seen_item_names, &root_tab_title);
        assert_eq!(
            after_add_two.len(),
            initial_14.len() + 2,
            "Add Two Items must add 2 items; before={initial_14:?}, after={after_add_two:?}"
        );
        assert_eq!(
            debug_results(trace, "undo-stack-edit"),
            vec!["recorded"],
            "Add Two Items must record a single undo-stack-edit group"
        );
        assert_eq!(
            session.peek_edit_menu(win),
            (("Undo Add Two Items".into(), true), ("Redo".into(), false))
        );

        session.send_key(win, UNDO_KEY);
        assert_eq!(
            session.lines_at_size(win, 14.),
            initial_14,
            "Undo after Add Two Items must remove both items in one step"
        );
        assert_eq!(
            session.peek_edit_menu(win),
            (("Undo".into(), false), ("Redo Add Two Items".into(), true))
        );

        // 2. Quick moves (< 300 ms apart on the fake clock) coalesce and undo together.
        let edits_before_quick = groups_named(trace, "undo-stack-edit").len();
        session.press(win, MOVE_DOWN.0);
        let quick_1 = session.lines_at_size(win, 14.);
        assert_ne!(
            quick_1, initial_14,
            "first quick Move Down must reorder the list"
        );
        assert!(same_multiset(&quick_1, &initial_14));

        session.advance_clock(win, Duration::from_millis(100));
        session.press(win, MOVE_DOWN.0);
        let quick_2 = session.lines_at_size(win, 14.);
        assert_ne!(quick_2, quick_1, "second quick Move Down must move further");
        assert!(same_multiset(&quick_2, &initial_14));

        session.advance_clock(win, Duration::from_millis(100));
        session.press(win, MOVE_DOWN.0);
        let quick_3 = session.lines_at_size(win, 14.);
        assert_ne!(quick_3, quick_2, "third quick Move Down must move further");
        assert!(same_multiset(&quick_3, &initial_14));

        let quick_results = &debug_results(trace, "undo-stack-edit")[edits_before_quick..];
        assert_eq!(
            quick_results,
            ["recorded", "grouped", "grouped"],
            "quick moves < 300 ms apart must log recorded then grouped"
        );
        assert_eq!(
            session.peek_edit_menu(win),
            (("Undo Move Item".into(), true), ("Redo".into(), false))
        );

        // One Undo reverses all 3 quick moves together.
        session.send_key(win, UNDO_KEY);
        assert_eq!(
            session.lines_at_size(win, 14.),
            initial_14,
            "one Undo must undo all three grouped quick moves together"
        );
        assert_eq!(
            session.peek_edit_menu(win),
            (("Undo".into(), false), ("Redo Move Item".into(), true))
        );

        // 3. Slow moves (>= 300 ms apart on the fake clock) record separately and undo one by one.
        let edits_before_slow = groups_named(trace, "undo-stack-edit").len();
        session.press(win, MOVE_DOWN.0);
        let slow_1 = session.lines_at_size(win, 14.);
        assert_ne!(slow_1, initial_14);

        session.advance_clock(win, Duration::from_millis(350));
        session.press(win, MOVE_DOWN.0);
        let slow_2 = session.lines_at_size(win, 14.);
        assert_ne!(slow_2, slow_1);

        session.advance_clock(win, Duration::from_millis(350));
        session.press(win, MOVE_DOWN.0);
        let slow_3 = session.lines_at_size(win, 14.);
        assert_ne!(slow_3, slow_2);

        let slow_results = &debug_results(trace, "undo-stack-edit")[edits_before_slow..];
        assert_eq!(
            slow_results,
            ["recorded", "recorded", "recorded"],
            "slow moves >= 300 ms apart must each record a separate entry"
        );

        session.send_key(win, UNDO_KEY);
        assert_eq!(
            session.lines_at_size(win, 14.),
            slow_2,
            "first Undo after slow moves must undo only the third move"
        );
        assert_eq!(
            session.peek_edit_menu(win),
            (
                ("Undo Move Item".into(), true),
                ("Redo Move Item".into(), true)
            )
        );

        session.send_key(win, UNDO_KEY);
        assert_eq!(
            session.lines_at_size(win, 14.),
            slow_1,
            "second Undo after slow moves must undo only the second move"
        );
        assert_eq!(
            session.peek_edit_menu(win),
            (
                ("Undo Move Item".into(), true),
                ("Redo Move Item".into(), true)
            )
        );

        session.send_key(win, UNDO_KEY);
        assert_eq!(
            session.lines_at_size(win, 14.),
            initial_14,
            "third Undo after slow moves must return to the start"
        );
        assert_eq!(
            session.peek_edit_menu(win),
            (("Undo".into(), false), ("Redo Move Item".into(), true))
        );

        // 4. Add an item, Undo, then add another item -> Redo is disabled (old branch dropped).
        session.press(win, ADD_ITEM.0);
        let branch_a = session.lines_at_size(win, 14.);
        collect_non_chrome_items(&branch_a, &mut seen_item_names, &root_tab_title);
        assert_eq!(branch_a.len(), initial_14.len() + 1);

        session.send_key(win, UNDO_KEY);
        assert_eq!(session.lines_at_size(win, 14.), initial_14);
        assert_eq!(
            session.peek_edit_menu(win),
            (("Undo".into(), false), ("Redo Add Item".into(), true))
        );
        assert_eq!(session.action_availability(win), (false, true));

        session.press(win, ADD_ITEM.0);
        let branch_b = session.lines_at_size(win, 14.);
        collect_non_chrome_items(&branch_b, &mut seen_item_names, &root_tab_title);
        assert_eq!(branch_b.len(), initial_14.len() + 1);
        assert_eq!(
            session.peek_edit_menu(win),
            (("Undo Add Item".into(), true), ("Redo".into(), false)),
            "a new edit after Undo must drop the redo branch"
        );
        assert_eq!(session.action_availability(win), (true, false));

        // Pressing Redo with dropped branch does nothing.
        session.send_key(win, REDO_KEYS[0]);
        assert_eq!(session.lines_at_size(win, 14.), branch_b);

        session.shutdown();

        assert_no_network_or_file_dialog_spans(trace, "groups-case");
        trace.assert_no_errors();

        let forbidden: Vec<String> = seen_item_names.into_iter().collect();
        assert_no_sensitive_data_in_logs(trace, "groups-case", &forbidden, &sandbox.home);
        sandbox.assert_no_tour_files_on_disk("groups-case");
    });
}

// ---------------------------------------------------------------------------
// 5. `saved`: Saved/Unsaved card status & edited marker across Save/Undo/Redo,
//    second window with its own history, and close prompt with unsaved changes.
// ---------------------------------------------------------------------------

#[test]
fn saved_case_exercises_saved_state_second_window_and_close_prompt() {
    let _lock = lock_tests();

    capture_logs_on_all_threads(|trace| {
        let sandbox = Sandbox::new(Some("saved"));
        let mut session = sandbox.boot();
        let win1 = session.first;

        let baseline_14 = session.lines_at_size(win1, 14.);
        let mut seen_item_names: BTreeSet<String> = BTreeSet::new();
        let mut seen_doc_titles: Vec<String> = Vec::new();

        // Starts Saved & clean.
        assert!(!session.is_edited(win1), "window 1 must start clean");
        let small_initial = session.lines_at_size(win1, 12.);
        assert!(
            small_initial.iter().any(|l| has_exact_word(l, "Saved"))
                && !small_initial.iter().any(|l| has_exact_word(l, "Unsaved")),
            "card must start saying Saved; small_lines={small_initial:?}"
        );
        session.press(win1, LIST);
        assert_eq!(
            session.peek_edit_menu(win1),
            (("Undo".into(), false), ("Redo".into(), false))
        );

        // Add an item -> Unsaved & edited marker on.
        session.press(win1, ADD_ITEM.0);
        let win1_items = subtract_multiset(&session.lines_at_size(win1, 14.), &baseline_14);
        assert_eq!(win1_items.len(), 1, "Add Item must add 1 item in window 1");
        seen_item_names.extend(win1_items.iter().cloned());
        assert!(
            session.is_edited(win1),
            "adding an item must mark window 1 edited"
        );
        let small_dirty = session.lines_at_size(win1, 12.);
        assert!(
            small_dirty.iter().any(|l| has_exact_word(l, "Unsaved")),
            "card must say Unsaved after edit; small_lines={small_dirty:?}"
        );

        // Press "Save" -> Saved & edited marker off; history stays!
        session.press(win1, SAVE.0);
        assert!(
            !session.is_edited(win1),
            "Save must clear window 1's edited marker"
        );
        let small_saved = session.lines_at_size(win1, 12.);
        assert!(
            !small_saved.iter().any(|l| has_exact_word(l, "Unsaved"))
                && changed_lines(&small_dirty, &small_saved)
                    .iter()
                    .any(|l| has_exact_word(l, "Saved")),
            "card must say Saved after Save; before={small_dirty:?}, after={small_saved:?}"
        );
        assert_eq!(
            debug_results(trace, "undo-stack-save"),
            vec!["begun", "saved"],
            "pressing Save must emit undo-stack-save begun and saved"
        );
        assert_eq!(
            session.peek_edit_menu(win1),
            (("Undo Add Item".into(), true), ("Redo".into(), false)),
            "history must remain after Save"
        );

        // Undo away from saved state -> Unsaved & edited marker on.
        session.choose_edit_undo(win1);
        assert!(
            subtract_multiset(&session.lines_at_size(win1, 14.), &baseline_14).is_empty(),
            "Undo in window 1 must remove the added item"
        );
        assert!(
            session.is_edited(win1),
            "Undo away from the saved state must mark window 1 edited"
        );
        let small_after_undo = session.lines_at_size(win1, 12.);
        assert!(
            changed_lines(&small_saved, &small_after_undo)
                .iter()
                .any(|l| has_exact_word(l, "Unsaved")),
            "card must say Unsaved after Undo; small_lines={small_after_undo:?}"
        );
        assert_eq!(
            session.peek_edit_menu(win1),
            (("Undo".into(), false), ("Redo Add Item".into(), true))
        );

        // Redo back to saved state -> Saved & edited marker off again.
        session.choose_edit_redo(win1);
        assert_eq!(
            subtract_multiset(&session.lines_at_size(win1, 14.), &baseline_14),
            win1_items
        );
        assert!(
            !session.is_edited(win1),
            "Redo back to the saved state must clear window 1's edited marker"
        );
        let small_after_redo = session.lines_at_size(win1, 12.);
        assert!(
            !small_after_redo
                .iter()
                .any(|l| has_exact_word(l, "Unsaved"))
                && changed_lines(&small_after_undo, &small_after_redo)
                    .iter()
                    .any(|l| has_exact_word(l, "Saved")),
            "card must say Saved again after Redo; small_lines={small_after_redo:?}"
        );

        // Open a Second Window -> independent history & independent edited state.
        session.press(win1, OPEN_SECOND_WINDOW.0);
        let windows = session.cx.windows();
        assert_eq!(
            windows.len(),
            2,
            "Open a Second Window must open a second window"
        );
        let win2 = windows
            .into_iter()
            .find(|&handle| handle != win1)
            .expect("second window handle");
        tour_cards_support::open_requested_tour_pages(win2, &mut session.cx);
        resize(win2, &mut session.cx, 960., 780.);
        session.activate(win2);

        let win2_baseline_14 = session.lines_at_size(win2, 14.);
        assert!(!session.is_edited(win2), "window 2 must start clean");
        session.press(win2, LIST);
        assert_eq!(
            session.peek_edit_menu(win2),
            (("Undo".into(), false), ("Redo".into(), false)),
            "window 2 must start with its own empty undo history"
        );

        // Edit in window 2 (add two items one by one, then undo once).
        session.press(win2, ADD_ITEM.0);
        session.press(win2, ADD_ITEM.0);
        let win2_two = subtract_multiset(&session.lines_at_size(win2, 14.), &win2_baseline_14);
        assert_eq!(
            win2_two.len(),
            2,
            "window 2 must have 2 items: {win2_two:?}"
        );
        seen_item_names.extend(win2_two.iter().cloned());
        assert!(session.is_edited(win2), "window 2 must be marked edited");
        assert!(
            !session.is_edited(win1),
            "editing window 2 must not mark window 1 edited"
        );

        // Undo once in window 2 -> affects only window 2; window 1 stays Saved with its 1 item.
        session.send_key(win2, UNDO_KEY);
        let win2_one = subtract_multiset(&session.lines_at_size(win2, 14.), &win2_baseline_14);
        assert_eq!(win2_one.len(), 1, "Undo in window 2 must leave 1 item");
        assert!(
            session.is_edited(win2),
            "window 2 must still be edited with 1 unsaved item"
        );
        assert_eq!(
            session.peek_edit_menu(win2),
            (
                ("Undo Add Item".into(), true),
                ("Redo Add Item".into(), true)
            )
        );

        // Verify window 1's list and history were untouched by window 2's edits and undo.
        session.activate(win1);
        assert!(!session.is_edited(win1));
        assert_eq!(
            subtract_multiset(&session.lines_at_size(win1, 14.), &baseline_14),
            win1_items
        );
        assert_eq!(
            session.peek_edit_menu(win1),
            (("Undo Add Item".into(), true), ("Redo".into(), false))
        );

        // Close window 2 with unsaved changes -> prompt appears; Cancel keeps it open.
        session.request_close(win2);
        let (message, detail) = session
            .cx
            .pending_prompt()
            .expect("closing window 2 with unsaved changes must show the close prompt");
        assert_eq!(message, CLOSE_PROMPT_TITLE);
        let titles: Vec<String> = detail
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(ToOwned::to_owned)
            .collect();
        assert_eq!(
            titles.len(),
            1,
            "close prompt must list window 2's unsaved document title: {detail:?}"
        );
        seen_doc_titles.extend(titles);

        session.answer_prompt(CANCEL);
        assert!(
            session.cx.windows().contains(&win2),
            "Cancel must keep window 2 open"
        );
        assert!(
            session.is_edited(win2),
            "Cancel must leave window 2 unsaved"
        );

        // Close window 2 again -> Save All saves through the stack (begun + saved) and closes window 2.
        let saves_before_close = groups_named(trace, "undo-stack-save").len();
        session.request_close(win2);
        assert!(
            session.cx.has_pending_prompt(),
            "closing window 2 while still unsaved must prompt again"
        );
        // The close prompt reactivates its host, so clear test-platform activation before it closes.
        session.visual(win2).deactivate_window();
        session.answer_prompt(SAVE_ALL);
        assert!(
            !session.cx.windows().contains(&win2),
            "Save All must close window 2"
        );
        assert!(
            session.cx.windows().contains(&win1),
            "closing window 2 must keep window 1 open"
        );
        assert_eq!(
            &debug_results(trace, "undo-stack-save")[saves_before_close..],
            ["begun", "saved"],
            "Save All on close must save through the stack (undo-stack-save begun and saved)"
        );

        // Closing window 1 while Saved closes immediately with no prompt.
        session.request_close(win1);
        assert!(
            !session.cx.has_pending_prompt(),
            "closing a Saved window must not prompt"
        );
        assert!(
            session.cx.windows().is_empty(),
            "Saved window 1 must close immediately"
        );

        session.shutdown();

        assert_no_network_or_file_dialog_spans(trace, "saved-case");
        trace.assert_no_errors();

        let mut forbidden: Vec<String> = seen_item_names.into_iter().collect();
        forbidden.extend(seen_doc_titles);
        assert_no_sensitive_data_in_logs(trace, "saved-case", &forbidden, &sandbox.home);
        sandbox.assert_no_tour_files_on_disk("saved-case");
    });
}

// ---------------------------------------------------------------------------
// 6. Closing the card ends its bindings (undo target & tracked document).
// ---------------------------------------------------------------------------

#[test]
fn closing_the_card_ends_its_undo_and_document_bindings() {
    let _lock = lock_tests();
    let card_selector = spec().card_selector();

    // Subcase A: `list` case — closing the card ends the undo target binding.
    capture_logs_on_all_threads(|trace| {
        let sandbox = Sandbox::new(Some("list"));
        let mut session = sandbox.boot();
        let win = session.first;

        let baseline_14 = session.lines_at_size(win, 14.);
        session.press(win, LIST);
        session.press(win, ADD_ITEM.0);
        let added = subtract_multiset(&session.lines_at_size(win, 14.), &baseline_14);
        assert_eq!(added.len(), 1);
        assert_eq!(
            session.peek_edit_menu(win),
            (("Undo Add Item".into(), true), ("Redo".into(), false))
        );
        assert_eq!(session.action_availability(win), (true, false));

        session.press(win, CLOSE_CARD.0);
        assert!(
            session.visual(win).debug_bounds(card_selector).is_none(),
            "list: pressing Close the card must remove the tour card"
        );
        assert_eq!(
            session.peek_edit_menu(win),
            (("Undo".into(), false), ("Redo".into(), false)),
            "list: closing the card must end its undo target binding"
        );
        assert_eq!(session.action_availability(win), (false, false));

        let undos_before = groups_named(trace, "undo-stack-undo").len();
        let redos_before = groups_named(trace, "undo-stack-redo").len();
        session.send_key(win, UNDO_KEY);
        session.send_key(win, REDO_KEYS[0]);
        assert_eq!(
            groups_named(trace, "undo-stack-undo").len(),
            undos_before,
            "list: Undo key must do nothing after the card closes"
        );
        assert_eq!(
            groups_named(trace, "undo-stack-redo").len(),
            redos_before,
            "list: Redo key must do nothing after the card closes"
        );

        session.shutdown();

        assert_no_network_or_file_dialog_spans(trace, "close-card-list");
        trace.assert_no_errors();
        assert_no_sensitive_data_in_logs(trace, "close-card-list", &added, &sandbox.home);
        sandbox.assert_no_tour_files_on_disk("close-card-list");
    });

    // Subcase B: `saved` case — closing the card ends both the undo binding and tracked document.
    capture_logs_on_all_threads(|trace| {
        let sandbox = Sandbox::new(Some("saved"));
        let mut session = sandbox.boot();
        let win = session.first;

        let baseline_14 = session.lines_at_size(win, 14.);
        session.press(win, ADD_ITEM.0);
        let added = subtract_multiset(&session.lines_at_size(win, 14.), &baseline_14);
        assert_eq!(added.len(), 1);
        assert!(session.is_edited(win));
        assert_eq!(
            session.peek_edit_menu(win),
            (("Undo Add Item".into(), true), ("Redo".into(), false))
        );

        session.press(win, CLOSE_CARD.0);
        assert!(
            session.visual(win).debug_bounds(card_selector).is_none(),
            "saved: pressing Close the card must remove the tour card"
        );
        assert_eq!(
            session.peek_edit_menu(win),
            (("Undo".into(), false), ("Redo".into(), false)),
            "saved: closing the card must end its undo target binding"
        );
        assert_eq!(session.action_availability(win), (false, false));
        assert!(
            !session.is_edited(win),
            "saved: closing the card must release its tracked document and clear the edited marker"
        );

        let undos_before = groups_named(trace, "undo-stack-undo").len();
        session.send_key(win, UNDO_KEY);
        assert_eq!(groups_named(trace, "undo-stack-undo").len(), undos_before);

        session.request_close(win);
        assert!(
            !session.cx.has_pending_prompt(),
            "saved: closing the window after closing the card must not prompt"
        );
        assert!(session.cx.windows().is_empty());

        session.shutdown();

        assert_no_network_or_file_dialog_spans(trace, "close-card-saved");
        trace.assert_no_errors();
        assert_no_sensitive_data_in_logs(trace, "close-card-saved", &added, &sandbox.home);
        sandbox.assert_no_tour_files_on_disk("close-card-saved");
    });
}
