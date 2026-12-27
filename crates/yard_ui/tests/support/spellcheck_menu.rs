//! Shared helpers for the `yard_ui` spellcheck context-menu tests (#78 part C).
//!
//! # Assumed API and seams for part C
//!
//! All field and backend APIs come from parts A (`support/spellcheck.rs`) and B
//! (`support/spellcheck_fields.rs`), and menu inspection uses the existing
//! `Menu::a11y_nodes` / `menu-surface` / `menu-row-N` / `render_menu_overlay`
//! seams from `yard_ui/menu`.
//!
//! New behavior assumed for part C:
//! - In `TextInput`, `TextArea`, and `TextField` (via `yard_ui/text_menu` and
//!   `yard_ui/menu`), opening the text context menu with the pointer on a
//!   misspelled word or via keyboard (`shift-f10`, or `menu` on non-macOS) with
//!   the caret in a misspelled word prepends a spelling section:
//!   1. While suggestions load off the UI thread: a disabled loading row.
//!   2. Once suggestions arrive: updates the open menu in place to up to five
//!      enabled suggestion rows in the system's order, or one disabled
//!      `"No suggestions"` row when there are none.
//!   3. Enabled `"Ignore"` and `"Learn in this app"` rows, followed by the
//!      usual six text menu items (`Undo`..`Select All`) and any
//!      `.extend_context_menu(...)` items.
//! - Localized strings in `crates/yard_ui/locales/en.json` and `vi.json` for
//!   `"Ignore"`, `"Learn in this app"`, `"No suggestions"`, and the loading row,
//!   each with a distinct Vietnamese translation.
//! - One small error-reporting seam in `yard_ui` (dev-gated, re-exported from
//!   `yard_ui::dev::spellcheck`, mirroring `yard_ui::set_link_opener`):
//!   `pub fn set_spellcheck_error_handler(cx: &mut App, handler: impl Fn(SpellcheckError, &mut Window, &mut App) + 'static)`
//!   invoked when a menu spelling action fails with a storage error (such as
//!   `SpellcheckError::Storage` from `"Learn in this app"`), and not invoked on
//!   success or stale targets (`SpellcheckError::Stale`).

use gpui::{
    AppContext as _, Bounds, Context, Entity, EntityInputHandler as _, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, Keystroke, Modifiers, MouseButton, PaddedBool32,
    ParentElement as _, Pixels, Point, Render, ScaledPixels, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestAppContext, VisualTestContext, Window,
    accesskit::Role, div, point, px, size,
};
use serde_json::json;
use std::{
    cell::Cell,
    collections::BTreeMap,
    fs,
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;
use yard_settings::WriteOutcome;
use yard_ui::{
    Menu, SPELLCHECK_DELAY, SPELLCHECK_MAX_WAIT, Spellcheck, SpellcheckBackend, SpellcheckOp,
    SpellcheckStatus, TextArea, TextField, TextInput, bind_number_field_keys, bind_text_area_keys,
    bind_text_input_keys, register_text_menu_provider, render_menu_overlay, set_spellcheck_backend,
    set_spellcheck_data_dir,
};

pub const TIMEOUT: Duration = Duration::from_secs(10);
pub const EXPECTED_EN_DEFAULTS: [&str; 6] = ["Undo", "Redo", "Cut", "Copy", "Paste", "Select All"];
pub const MENU_ROW_SELECTORS: [&str; 24] = [
    "menu-row-0",
    "menu-row-1",
    "menu-row-2",
    "menu-row-3",
    "menu-row-4",
    "menu-row-5",
    "menu-row-6",
    "menu-row-7",
    "menu-row-8",
    "menu-row-9",
    "menu-row-10",
    "menu-row-11",
    "menu-row-12",
    "menu-row-13",
    "menu-row-14",
    "menu-row-15",
    "menu-row-16",
    "menu-row-17",
    "menu-row-18",
    "menu-row-19",
    "menu-row-20",
    "menu-row-21",
    "menu-row-22",
    "menu-row-23",
];

#[cfg(target_os = "macos")]
pub const PRIMARY: &str = "cmd";
#[cfg(not(target_os = "macos"))]
pub const PRIMARY: &str = "ctrl";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuItemRow {
    pub index: usize,
    pub label: String,
    pub enabled: bool,
    pub has_shortcut: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PaintedUnderline {
    pub bounds: Bounds<Pixels>,
    pub wavy: bool,
}

pub fn memory(languages: &[&str]) -> SpellcheckBackend {
    let backend = SpellcheckBackend::memory();
    backend.set_languages(languages);
    backend
}

pub fn language(tag: &str) -> Spellcheck {
    Spellcheck::Language(SharedString::from(tag.to_owned()))
}

pub fn available(tag: &str) -> SpellcheckStatus {
    SpellcheckStatus::Available {
        language: SharedString::from(tag.to_owned()),
    }
}

pub fn utf16_range(text: &str, bytes: Range<usize>) -> Range<usize> {
    let start = text[..bytes.start].encode_utf16().count();
    start..start + text[bytes].encode_utf16().count()
}

pub fn word_byte_range(text: &str, needle: &str) -> Range<usize> {
    let start = text
        .find(needle)
        .unwrap_or_else(|| panic!("missing {needle:?} in {text:?}"));
    start..start + needle.len()
}

/// Returns a UTF-16 caret offset strictly inside `needle` within `text`.
pub fn word_middle_utf16(text: &str, needle: &str) -> usize {
    let bytes = word_byte_range(text, needle);
    let utf16 = utf16_range(text, bytes);
    utf16.start + (utf16.len() / 2).max(1).min(utf16.len())
}

pub fn checks(backend: &SpellcheckBackend) -> Vec<(String, String)> {
    backend
        .calls()
        .into_iter()
        .filter_map(|call| match call.op {
            SpellcheckOp::Check { language, text, .. } => Some((language, text)),
            _ => None,
        })
        .collect()
}

pub fn suggest_calls(backend: &SpellcheckBackend) -> Vec<yard_ui::SpellcheckCall> {
    backend
        .calls()
        .into_iter()
        .filter(|call| matches!(call.op, SpellcheckOp::Suggest { .. }))
        .collect()
}

pub fn no_system_dictionary_call(backend: &SpellcheckBackend) {
    let touched: Vec<_> = backend
        .calls()
        .into_iter()
        .filter(|call| matches!(call.op, SpellcheckOp::SystemDictionary))
        .collect();
    assert!(
        touched.is_empty(),
        "the system's dictionary must never be touched: {touched:?}"
    );
}

/// Captures every regular file under `root` as `(relative_path, exact_bytes)`.
pub fn snapshot_files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_dir() {
                walk(base, &path, out);
            } else if file_type.is_file() {
                let rel = path.strip_prefix(base).unwrap().to_path_buf();
                let bytes = fs::read(&path).unwrap();
                out.insert(rel, bytes);
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

pub fn setup_env_with_data_dir(
    cx: &mut TestAppContext,
    backend: &SpellcheckBackend,
    settings_dir: &Path,
    spellcheck_data_dir: &Path,
) {
    cx.executor().allow_parking();
    let settings_path = settings_dir.join("settings.json");
    fs::write(&settings_path, "{}\n").expect("write settings");
    let data_dir = spellcheck_data_dir.to_path_buf();
    let backend = backend.clone();
    cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, settings_path);
        yard_i18n::init(cx);
        yard_i18n::set_system_locale_for_tests(cx, None);
        for locale in ["en", "vi", "fr"] {
            yard_i18n::register(cx, "spellcheck_menu_test", locale, r#"{"k": "v"}"#).unwrap();
        }
        yard_ui::init(cx);
        register_text_menu_provider(cx);
        bind_text_input_keys(cx);
        bind_text_area_keys(cx);
        bind_number_field_keys(cx);
        set_spellcheck_data_dir(cx, data_dir);
        set_spellcheck_backend(cx, backend);
    });
    set_app_locale_in_cx(cx, "en");
}

pub fn setup_env(cx: &mut TestAppContext, backend: &SpellcheckBackend) -> TempDir {
    let data = TempDir::new().expect("create temp spellcheck menu test dir");
    let spellcheck_dir = data.path().join("data");
    fs::create_dir_all(&spellcheck_dir).expect("create spellcheck data dir");
    setup_env_with_data_dir(cx, backend, data.path(), &spellcheck_dir);
    data
}

pub fn set_app_locale_in_cx(cx: &mut TestAppContext, tag: &str) {
    let task = cx.update(|cx| yard_settings::write_value(cx, "language", "locale", json!(tag)));
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let outcome = slot.borrow_mut().take().expect("task did not complete");
    assert_eq!(outcome, WriteOutcome::Written);
    cx.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), tag));
}

pub fn set_app_locale(view: &mut VisualTestContext, tag: &str) {
    let task =
        view.update(|_, cx| yard_settings::write_value(cx, "language", "locale", json!(tag)));
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    view.update(|_, cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    view.run_until_parked();
    let outcome = slot.borrow_mut().take().expect("task did not complete");
    assert_eq!(outcome, WriteOutcome::Written);
    draw_frame(view);
    view.read(|cx| assert_eq!(yard_i18n::locale(cx).as_str(), tag));
}

pub fn draw_frame(view: &mut VisualTestContext) {
    view.run_until_parked();
    view.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    view.run_until_parked();
}

pub fn wait_until_visual(
    view: &mut VisualTestContext,
    what: &str,
    mut done: impl FnMut(&mut VisualTestContext) -> bool,
) {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        draw_frame(view);
        if done(view) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(2));
    }
}

pub fn settle_visual(view: &mut VisualTestContext) {
    for _ in 0..20 {
        view.run_until_parked();
        thread::sleep(Duration::from_millis(3));
    }
    draw_frame(view);
}

pub fn advance_for_check(view: &mut VisualTestContext) {
    draw_frame(view);
    view.executor().advance_clock(SPELLCHECK_DELAY);
    draw_frame(view);
}

pub fn advance_past_max_wait(view: &mut VisualTestContext) {
    draw_frame(view);
    view.executor().advance_clock(SPELLCHECK_MAX_WAIT);
    settle_visual(view);
}

pub fn wavy_underlines(view: &mut VisualTestContext) -> Vec<PaintedUnderline> {
    view.update(|window, _| {
        let scale = window.scale_factor();
        let to_px = |value: ScaledPixels| px(value.as_f32() / scale);
        let to_bounds = |bounds: Bounds<ScaledPixels>| {
            Bounds::new(bounds.origin.map(to_px), bounds.size.map(to_px))
        };
        let wavy_true = PaddedBool32::from(true);
        window
            .painted_underlines()
            .into_iter()
            .filter(|underline| underline.wavy == wavy_true)
            .map(|underline| PaintedUnderline {
                bounds: to_bounds(underline.bounds),
                wavy: true,
            })
            .collect()
    })
}

pub fn menu_items(visual: &mut VisualTestContext) -> Vec<MenuItemRow> {
    let (_, root, rows) = visual
        .update(|window, cx| Menu::a11y_nodes(window, cx))
        .expect("expected a menu to be open");
    assert_eq!(root.role(), Role::Menu);
    let mut items = Vec::new();
    for (index, (_, node)) in rows.into_iter().enumerate() {
        match node.role() {
            Role::Splitter => continue,
            Role::MenuItem => items.push(MenuItemRow {
                index,
                label: node.label().expect("menu item has a label").to_owned(),
                enabled: !node.is_disabled(),
                has_shortcut: node.keyboard_shortcut().is_some(),
            }),
            other => panic!("unexpected menu row role {other:?} at index {index}"),
        }
    }
    items
}

pub fn selected_menu_label(visual: &mut VisualTestContext) -> Option<String> {
    let (_, root, rows) = visual.update(|window, cx| Menu::a11y_nodes(window, cx))?;
    let active = root.active_descendant()?;
    rows.into_iter()
        .find(|(id, _)| *id == active)
        .and_then(|(_, node)| node.label().map(str::to_owned))
}

pub fn input_selection(visual: &mut VisualTestContext, input: &Entity<TextInput>) -> Range<usize> {
    visual.update(|window, cx| {
        input.update(cx, |input, cx| {
            input.selected_text_range(false, window, cx).unwrap().range
        })
    })
}

pub fn set_input_selection(
    visual: &mut VisualTestContext,
    input: &Entity<TextInput>,
    range_utf16: Range<usize>,
) {
    visual.update(|window, cx| {
        input.update(cx, |input, cx| {
            input.set_selected_text_range(range_utf16, window, cx);
        });
    });
}

pub fn area_selection_utf16(
    visual: &mut VisualTestContext,
    area: &Entity<TextArea>,
) -> Range<usize> {
    visual.update(|window, cx| {
        area.update(cx, |area, cx| {
            area.selected_text_range(false, window, cx).unwrap().range
        })
    })
}

pub fn set_area_selection(
    visual: &mut VisualTestContext,
    area: &Entity<TextArea>,
    range_utf16: Range<usize>,
) {
    visual.update(|window, cx| {
        area.update(cx, |area, cx| {
            area.set_selected_text_range(range_utf16, window, cx);
        });
    })
}

/// Finds a window point that hit-tests strictly inside `needle` in a `TextInput`
/// wrapped in `wrapper_selector` (or inside a `TextField`'s `text-field-box`).
pub fn input_word_point(
    visual: &mut VisualTestContext,
    input: &Entity<TextInput>,
    container_selector: &'static str,
    needle: &str,
) -> Point<Pixels> {
    let text = input.read_with(visual, |input, _| input.text().to_owned());
    let utf16 = utf16_range(&text, word_byte_range(&text, needle));
    let container = visual
        .debug_bounds(container_selector)
        .unwrap_or_else(|| panic!("{container_selector} was not drawn"));
    let y = container.center().y;
    let start_x = container.left().as_f32() + 1.;
    let end_x = container.right().as_f32() - 1.;
    let mut hits = Vec::new();
    let mut x = start_x;
    while x <= end_x {
        let candidate = point(px(x), y);
        let index = visual.update(|window, cx| {
            input.update(cx, |input, cx| {
                input.character_index_for_point(candidate, window, cx)
            })
        });
        if let Some(index) = index {
            let inside = if utf16.len() > 1 {
                index > utf16.start && index < utf16.end
            } else {
                index == utf16.start
            };
            if inside {
                hits.push(x);
            }
        }
        x += 2.;
    }
    assert!(
        !hits.is_empty(),
        "could not locate pointer point inside {needle:?} (utf16 {utf16:?}) within {container:?}"
    );
    point(px(hits[hits.len() / 2]), y)
}

/// Finds a window point that hit-tests strictly inside `needle` in a `TextArea`.
pub fn area_word_point(
    visual: &mut VisualTestContext,
    area: &Entity<TextArea>,
    needle: &str,
) -> Point<Pixels> {
    let text = area.read_with(visual, |area, _| area.text().to_owned());
    let utf16 = utf16_range(&text, word_byte_range(&text, needle));
    let viewport = visual
        .debug_bounds("yard-text-area-viewport")
        .expect("yard-text-area-viewport was not drawn");
    let word_bounds = visual
        .update(|window, cx| {
            area.update(cx, |area, cx| {
                area.bounds_for_range(utf16.clone(), viewport, window, cx)
            })
        })
        .unwrap_or_else(|| panic!("no bounds for {needle:?} in TextArea"));
    let center = word_bounds.center();
    let index = visual
        .update(|window, cx| {
            area.update(cx, |area, cx| {
                area.character_index_for_point(center, window, cx)
            })
        })
        .expect("TextArea center point hit-tests");
    assert!(
        (utf16.start..=utf16.end).contains(&index),
        "point {center:?} hit offset {index}, expected inside {needle:?} ({utf16:?})"
    );
    center
}

pub struct Host<E> {
    pub root: FocusHandle,
    pub editor: Entity<E>,
    pub outside: FocusHandle,
    pub outside_clicks: Rc<Cell<u32>>,
}

impl<E: Render> Render for Host<E> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let outside = self.outside.clone();
        let clicks = self.outside_clicks.clone();
        div()
            .size_full()
            .relative()
            .track_focus(&self.root)
            .p_4()
            .child(
                div()
                    .w(px(360.))
                    .debug_selector(|| "editor-host".into())
                    .child(self.editor.clone()),
            )
            .child(
                div()
                    .absolute()
                    .bottom(px(12.))
                    .right(px(12.))
                    .w(px(82.))
                    .h(px(28.))
                    .id("outside")
                    .debug_selector(|| "outside".into())
                    .track_focus(&outside)
                    .on_click(move |_, window, cx| {
                        outside.focus(window, cx);
                        clicks.set(clicks.get() + 1);
                    })
                    .child("Outside"),
            )
            .child(render_menu_overlay(&self.root, window, cx))
    }
}

pub struct MenuHarness<E> {
    pub view: VisualTestContext,
    pub entity: Entity<E>,
    pub backend: SpellcheckBackend,
    pub outside: FocusHandle,
    pub data_dir: PathBuf,
    pub _temp: TempDir,
}

impl<E: Render + Focusable> MenuHarness<E> {
    pub fn open(
        cx: &mut TestAppContext,
        backend: SpellcheckBackend,
        build: impl FnOnce(&mut Window, &mut Context<E>) -> E,
    ) -> Self {
        let temp = TempDir::new().expect("create temp dir");
        let data_dir = temp.path().join("data");
        fs::create_dir_all(&data_dir).expect("create spellcheck data dir");
        Self::open_with_dirs(cx, backend, temp, data_dir, build)
    }

    pub fn open_with_data_dir(
        cx: &mut TestAppContext,
        backend: SpellcheckBackend,
        data_dir: PathBuf,
        build: impl FnOnce(&mut Window, &mut Context<E>) -> E,
    ) -> Self {
        let temp = TempDir::new().expect("create settings temp dir");
        Self::open_with_dirs(cx, backend, temp, data_dir, build)
    }

    fn open_with_dirs(
        cx: &mut TestAppContext,
        backend: SpellcheckBackend,
        temp: TempDir,
        data_dir: PathBuf,
        build: impl FnOnce(&mut Window, &mut Context<E>) -> E,
    ) -> Self {
        setup_env_with_data_dir(cx, &backend, temp.path(), &data_dir);
        let window = cx.open_window(size(px(640.), px(480.)), |window, cx| Host {
            root: cx.focus_handle(),
            editor: cx.new(|cx| build(window, cx)),
            outside: cx.focus_handle().tab_stop(true),
            outside_clicks: Rc::default(),
        });
        let (entity, outside) = window
            .read_with(cx, |host, _| (host.editor.clone(), host.outside.clone()))
            .expect("host root");
        let mut view = VisualTestContext::from_window(window.into(), cx);
        view.update(|window, _| window.activate_window());
        let mut harness = Self {
            view,
            entity,
            backend,
            outside,
            data_dir,
            _temp: temp,
        };
        harness.draw();
        harness
    }

    pub fn draw(&mut self) {
        draw_frame(&mut self.view);
    }

    pub fn editor_focus(&self) -> FocusHandle {
        self.view.read(|cx| self.entity.focus_handle(cx))
    }

    pub fn focus_editor(&mut self) {
        let focus = self.editor_focus();
        self.view.update(|window, cx| focus.focus(window, cx));
        self.draw();
    }

    pub fn focused(&mut self) -> Option<FocusHandle> {
        self.view.update(|window, cx| window.focused(cx))
    }

    pub fn update<T>(&mut self, f: impl FnOnce(&mut E, &mut Window, &mut Context<E>) -> T) -> T {
        self.view
            .update(|window, cx| self.entity.update(cx, |editor, cx| f(editor, window, cx)))
    }

    pub fn read<T>(&self, f: impl FnOnce(&E) -> T) -> T {
        self.entity.read_with(&self.view, |editor, _| f(editor))
    }

    pub fn key(&mut self, key: &str) {
        let os = self.view.read(|cx| cx.platform_info().os);
        let keystroke = Keystroke::parse_with_os(key, os)
            .unwrap()
            .with_simulated_ime();
        self.view
            .update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
        self.view.simulate_event(gpui::KeyUpEvent { keystroke });
        self.draw();
    }

    pub fn shortcut(&mut self, key: &str) {
        self.key(&format!("{PRIMARY}-{key}"));
    }

    pub fn type_text(&mut self, text: &str) {
        self.view.simulate_input(text);
        self.draw();
    }

    pub fn right_click(&mut self, at: Point<Pixels>) {
        self.view
            .simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
        self.view
            .simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
        self.draw();
    }

    pub fn click_selector(&mut self, selector: &'static str) {
        let at = self
            .view
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} was not drawn"))
            .center();
        self.view.simulate_click(at, Modifiers::default());
        self.draw();
    }

    pub fn open_via_keyboard(&mut self) {
        self.key("shift-f10");
    }

    #[cfg(not(target_os = "macos"))]
    pub fn open_via_menu_key(&mut self) {
        self.key("menu");
    }

    pub fn close_menu(&mut self) {
        self.key("escape");
        self.assert_menu_closed();
    }

    pub fn is_menu_open(&mut self) -> bool {
        self.view.debug_bounds("menu-surface").is_some()
            && self
                .view
                .update(|window, cx| Menu::a11y_nodes(window, cx))
                .is_some()
    }

    pub fn assert_menu_open(&mut self) {
        assert!(
            self.view.debug_bounds("menu-surface").is_some(),
            "expected menu surface to be open"
        );
        assert!(
            self.view
                .update(|window, cx| Menu::a11y_nodes(window, cx))
                .is_some(),
            "expected Menu::a11y_nodes to be Some"
        );
    }

    pub fn assert_menu_closed(&mut self) {
        assert!(
            self.view.debug_bounds("menu-surface").is_none(),
            "expected menu surface to be closed"
        );
        assert!(
            self.view
                .update(|window, cx| Menu::a11y_nodes(window, cx))
                .is_none(),
            "expected Menu::a11y_nodes to be None"
        );
    }

    pub fn menu_items(&mut self) -> Vec<MenuItemRow> {
        menu_items(&mut self.view)
    }

    pub fn wait_for_menu_items(
        &mut self,
        what: &str,
        mut ready: impl FnMut(&[MenuItemRow]) -> bool,
    ) -> Vec<MenuItemRow> {
        let mut latest = Vec::new();
        wait_until_visual(&mut self.view, what, |view| {
            latest = menu_items(view);
            ready(&latest)
        });
        latest
    }

    pub fn click_menu_item(&mut self, label: &str) {
        let items = self.menu_items();
        let row = items
            .iter()
            .find(|item| item.label == label)
            .unwrap_or_else(|| panic!("menu item {label:?} not found in {items:?}"));
        self.click_selector(MENU_ROW_SELECTORS[row.index]);
    }

    pub fn run_menu_item_by_keyboard(&mut self, label: &str) {
        let items = self.menu_items();
        let target = items
            .iter()
            .find(|item| item.label == label)
            .unwrap_or_else(|| panic!("menu item {label:?} not found in {items:?}"));
        assert!(
            target.enabled,
            "cannot activate disabled item {label:?} by keyboard"
        );
        self.key("home");
        for _ in 0..items.len() {
            if selected_menu_label(&mut self.view).as_deref() == Some(label) {
                self.key("enter");
                return;
            }
            self.key("down");
        }
        panic!("could not reach menu item {label:?} with keyboard navigation");
    }

    pub fn assert_default_items_only(&mut self, context: &str) {
        let items = self.menu_items();
        let labels: Vec<&str> = items.iter().map(|item| item.label.as_str()).collect();
        assert_eq!(
            labels, EXPECTED_EN_DEFAULTS,
            "{context}: expected only the default text menu items, got {items:?}"
        );
    }
}

pub fn wait_for_input_ready(h: &mut MenuHarness<TextInput>, tag: &str) {
    let entity = h.entity.clone();
    let expected = available(tag);
    wait_until_visual(&mut h.view, &format!("TextInput {tag} status"), |view| {
        entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == expected
    });
}

pub fn wait_for_area_ready(h: &mut MenuHarness<TextArea>, tag: &str) {
    let entity = h.entity.clone();
    let expected = available(tag);
    wait_until_visual(&mut h.view, &format!("TextArea {tag} status"), |view| {
        entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == expected
    });
}

pub fn wait_for_field_ready(h: &mut MenuHarness<TextField>, tag: &str) {
    let entity = h.entity.clone();
    let expected = available(tag);
    wait_until_visual(&mut h.view, &format!("TextField {tag} status"), |view| {
        entity.read_with(view, |e, cx| e.spellcheck_status(cx)) == expected
    });
}
