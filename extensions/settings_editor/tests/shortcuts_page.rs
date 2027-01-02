#[path = "support/groups.rs"]
mod support;

use gpui::{
    Action, KeyUpEvent, Keystroke, Role, TestAppContext,
    accesskit::{Live, Node, TreeUpdate},
};
use serde_json::{Value, json};
use std::{
    cell::Cell,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use support::{Fixture, bounds, click, contains, node_at, text_at};
use yard_keymap::{
    BindingSource, BindingSpec, keymap_problems, load_user_keymap, register_bindings, shortcuts,
    user_keymap_path, watch_user_keymap,
};
use yard_shell::Extension;

yard_test::install_before_main!();

gpui::actions!(
    shortcut_test,
    [
        Save,
        OpenFile,
        ConflictA,
        ConflictB,
        UserAction,
        ExtAction,
        FunctionKey,
        Triggered,
        ChordTriggered
    ]
);

#[derive(Clone, PartialEq, Debug, serde::Deserialize, schemars::JsonSchema, Action)]
#[action(namespace = shortcut_test)]
struct WithInput {
    value: String,
}

const SAVE: &str = "shortcut_test::Save";
const OPEN_FILE: &str = "shortcut_test::OpenFile";
const CONFLICT_A: &str = "shortcut_test::ConflictA";
const CONFLICT_B: &str = "shortcut_test::ConflictB";
const USER_ACTION: &str = "shortcut_test::UserAction";
const EXT_ACTION: &str = "shortcut_test::ExtAction";
const FUNCTION_KEY: &str = "shortcut_test::FunctionKey";
const WITH_INPUT: &str = "shortcut_test::WithInput";

#[cfg(target_os = "macos")]
const SAVE_KEY: &str = "cmd-s";
#[cfg(not(target_os = "macos"))]
const SAVE_KEY: &str = "ctrl-s";

#[cfg(target_os = "macos")]
const OPEN_KEY: &str = "cmd-k cmd-o";
#[cfg(not(target_os = "macos"))]
const OPEN_KEY: &str = "ctrl-k ctrl-o";

#[cfg(target_os = "macos")]
const CONFLICT_KEY: &str = "cmd-alt-c";
#[cfg(not(target_os = "macos"))]
const CONFLICT_KEY: &str = "ctrl-alt-c";

#[cfg(target_os = "macos")]
const USER_KEY: &str = "cmd-alt-u";
#[cfg(not(target_os = "macos"))]
const USER_KEY: &str = "ctrl-alt-u";

#[cfg(target_os = "macos")]
const EXT_KEY: &str = "cmd-alt-e";
#[cfg(not(target_os = "macos"))]
const EXT_KEY: &str = "ctrl-alt-e";

#[cfg(target_os = "macos")]
const INPUT_KEY: &str = "cmd-alt-i";
#[cfg(not(target_os = "macos"))]
const INPUT_KEY: &str = "ctrl-alt-i";

#[cfg(target_os = "macos")]
const SINGLE_KEY: &str = "cmd-alt-j";
#[cfg(not(target_os = "macos"))]
const SINGLE_KEY: &str = "ctrl-alt-j";

#[cfg(target_os = "macos")]
const CHORD_FIRST: &str = "cmd-alt-g";
#[cfg(not(target_os = "macos"))]
const CHORD_FIRST: &str = "ctrl-alt-g";

#[cfg(target_os = "macos")]
const CHORD_SECOND: &str = "cmd-alt-h";
#[cfg(not(target_os = "macos"))]
const CHORD_SECOND: &str = "ctrl-alt-h";

#[cfg(target_os = "macos")]
const TRIGGER_KEY: &str = "cmd-alt-t";
#[cfg(not(target_os = "macos"))]
const TRIGGER_KEY: &str = "ctrl-alt-t";

#[cfg(target_os = "macos")]
const TRIGGER_CHORD_FIRST: &str = "cmd-alt-m";
#[cfg(not(target_os = "macos"))]
const TRIGGER_CHORD_FIRST: &str = "ctrl-alt-m";

#[cfg(target_os = "macos")]
const TRIGGER_CHORD_SECOND: &str = "cmd-alt-n";
#[cfg(not(target_os = "macos"))]
const TRIGGER_CHORD_SECOND: &str = "ctrl-alt-n";

type BindingEntries<'a> = Vec<(Option<&'a str>, bool, &'a str, &'a str, &'a Value)>;
type KeymapSetup = Box<dyn FnOnce(&mut gpui::App, &Path)>;
type Announcement = (gpui::accesskit::NodeId, String);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-shortcuts-page-{}-{}-{nanos:x}",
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

struct ShortcutsFixture {
    fixture: Fixture,
    _temp: TempDir,
    keymap_path: PathBuf,
    triggered: Rc<Cell<usize>>,
    chord_triggered: Rc<Cell<usize>>,
}

impl ShortcutsFixture {
    fn new(cx: &mut TestAppContext, keymap_json: &str) -> Self {
        Self::with_setup(cx, keymap_json, Box::new(|_, _| {}))
    }

    fn with_setup(cx: &mut TestAppContext, keymap_json: &str, extra: KeymapSetup) -> Self {
        let temp = TempDir::new();
        let keymap_path = temp.path().join("keymap.json");
        fs::write(&keymap_path, keymap_json).unwrap();
        let triggered = Rc::new(Cell::new(0));
        let chord_triggered = Rc::new(Cell::new(0));
        let triggered_handler = triggered.clone();
        let chord_handler = chord_triggered.clone();
        let path_for_init = keymap_path.clone();

        let fixture = Fixture::with(cx, "{}", move |cx| {
            cx.set_app_identity("test.settings.shortcuts", "Shortcuts Product");
            yard_shell::set_window_title(cx, "Shortcuts Product");
            yard_ui::register_theme_setting(cx);
            yard_ui::describe_theme_settings(cx);
            yard_ui::register_accessibility_setting(cx);

            let ext = Extension::new(cx, "shortcut_test").unwrap();
            ext.register_strings(
                cx,
                "en",
                r#"{
                    "action.save": "Save",
                    "action.open_file": "Open file",
                    "action.conflict_a": "Conflict A",
                    "action.conflict_b": "Conflict B",
                    "action.user_action": "User action",
                    "action.ext_action": "Extension action",
                    "action.function_key": "Function key action",
                    "action.triggered": "Triggered action",
                    "action.chord_triggered": "Chord triggered action",
                    "action.with_input": "With input"
                }"#,
            )
            .unwrap();
            ext.register_strings(
                cx,
                "vi",
                r#"{
                    "action.save": "Lưu",
                    "action.open_file": "Mở tệp",
                    "action.conflict_a": "Xung đột A",
                    "action.conflict_b": "Xung đột B",
                    "action.user_action": "Thao tác người dùng",
                    "action.ext_action": "Thao tác tiện ích",
                    "action.function_key": "Phím chức năng",
                    "action.triggered": "Kích hoạt",
                    "action.chord_triggered": "Kích hoạt tổ hợp",
                    "action.with_input": "Có tham số"
                }"#,
            )
            .unwrap();

            ext.on_action::<Save>(cx, |_, _, _| {});
            ext.on_action::<OpenFile>(cx, |_, _, _| {});
            ext.on_action::<ConflictA>(cx, |_, _, _| {});
            ext.on_action::<ConflictB>(cx, |_, _, _| {});
            ext.on_action::<UserAction>(cx, |_, _, _| {});
            ext.on_action::<ExtAction>(cx, |_, _, _| {});
            ext.on_action::<FunctionKey>(cx, |_, _, _| {});
            ext.on_action::<Triggered>(cx, move |_, _, _| {
                triggered_handler.set(triggered_handler.get() + 1);
            });
            ext.on_action::<ChordTriggered>(cx, move |_, _, _| {
                chord_handler.set(chord_handler.get() + 1);
            });

            register_bindings(
                cx,
                vec![
                    BindingSpec::new(
                        SAVE_KEY,
                        Box::new(Save),
                        Some("Shell"),
                        BindingSource::Shell,
                    ),
                    BindingSpec::new(OPEN_KEY, Box::new(OpenFile), None, BindingSource::Ui),
                    BindingSpec::new(
                        CONFLICT_KEY,
                        Box::new(ConflictA),
                        Some("Shell"),
                        BindingSource::Shell,
                    ),
                    BindingSpec::new(
                        CONFLICT_KEY,
                        Box::new(ConflictB),
                        Some("Shell"),
                        BindingSource::Shell,
                    ),
                    BindingSpec::new(
                        EXT_KEY,
                        Box::new(ExtAction),
                        Some("Shell"),
                        BindingSource::Extension("sample_ext".into()),
                    ),
                    BindingSpec::new("f9", Box::new(FunctionKey), None, BindingSource::Shell),
                    BindingSpec::new(TRIGGER_KEY, Box::new(Triggered), None, BindingSource::Shell),
                    BindingSpec::new(
                        format!("{TRIGGER_CHORD_FIRST} {TRIGGER_CHORD_SECOND}"),
                        Box::new(ChordTriggered),
                        None,
                        BindingSource::Shell,
                    ),
                    BindingSpec::new(
                        INPUT_KEY,
                        Box::new(WithInput { value: "x".into() }),
                        Some("Shell"),
                        BindingSource::Shell,
                    ),
                ],
            );
            extra(cx, &path_for_init);
            load_user_keymap(cx, &path_for_init);
            watch_user_keymap(cx, path_for_init);
        });

        Self {
            fixture,
            _temp: temp,
            keymap_path,
            triggered,
            chord_triggered,
        }
    }

    fn open_shortcuts(&mut self) {
        self.fixture.open();
        click(&mut self.fixture, "settings-nav:shortcuts");
    }

    fn wait_for_reload(&mut self, cx: &mut TestAppContext) {
        cx.executor().advance_clock(Duration::from_secs(1));
        self.fixture.visual.run_until_parked();
        self.fixture.draw();
    }

    fn keymap_json(&self) -> Value {
        let bytes = fs::read(&self.keymap_path).unwrap();
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|error| panic!("keymap.json is not valid JSON ({error}): {bytes:?}"))
    }

    fn keymap_bytes(&self) -> Vec<u8> {
        fs::read(&self.keymap_path).unwrap()
    }
}

fn default_keymap() -> String {
    json!([
        {
            "context": "Shell",
            "bindings": {
                USER_KEY: USER_ACTION
            }
        }
    ])
    .to_string()
}

fn key_display(fixture: &Fixture, keys: &str) -> String {
    fixture.visual.read(|cx| {
        let os = cx.platform_info().os;
        let parsed: Vec<Keystroke> = keys
            .split_whitespace()
            .map(|part| Keystroke::parse_with_os(part, os).expect("valid keystroke"))
            .collect();
        yard_ui::text_for_keystrokes(&parsed, cx)
    })
}

fn entries(file: &Value) -> BindingEntries<'_> {
    let sections = file.as_array().expect("keymap.json must be a JSON array");
    let mut out = Vec::new();
    for section in sections {
        let Some(section) = section.as_object() else {
            continue;
        };
        let context = section.get("context").and_then(Value::as_str);
        let mapped = section.get("use_key_equivalents") == Some(&Value::Bool(true));
        for field in ["unbind", "bindings"] {
            let Some(map) = section.get(field).and_then(Value::as_object) else {
                continue;
            };
            for (keys, value) in map {
                out.push((context, mapped, field, keys.as_str(), value));
            }
        }
    }
    out
}

fn node_texts_in(fixture: &mut Fixture, selector: &str) -> Vec<String> {
    let tree = fixture.tree();
    let b = bounds(fixture, selector);
    let scale = fixture.visual.update(|w, _| f64::from(w.scale_factor()));
    let x0 = f64::from(f32::from(b.left())) * scale - 1.0;
    let y0 = f64::from(f32::from(b.top())) * scale - 1.0;
    let x1 = f64::from(f32::from(b.right())) * scale + 1.0;
    let y1 = f64::from(f32::from(b.bottom())) * scale + 1.0;
    let mut texts = Vec::new();
    for (_, node) in &tree.nodes {
        let inside = node
            .bounds()
            .is_some_and(|nb| nb.x0 >= x0 && nb.y0 >= y0 && nb.x1 <= x1 && nb.y1 <= y1);
        if !inside {
            continue;
        }
        if let Some(label) = node.label() {
            texts.push(label.to_owned());
        }
        if let Some(value) = node.value() {
            texts.push(value.to_owned());
        }
        if let Some(description) = node.description() {
            texts.push(description.to_owned());
        }
    }
    texts
}

fn row_text(fixture: &mut Fixture, action: &str) -> String {
    node_texts_in(fixture, &format!("shortcut-row:{action}")).join(" | ")
}

fn button_at<'a>(fixture: &mut Fixture, tree: &'a TreeUpdate, selector: &str) -> &'a Node {
    node_at(fixture, tree, selector, Role::Button)
}

fn drain_a11y(fixture: &mut Fixture) -> Vec<TreeUpdate> {
    fixture.drain_a11y()
}

fn polite_announcements(frames: &[TreeUpdate]) -> Vec<Announcement> {
    frames
        .iter()
        .flat_map(|tree| {
            tree.nodes
                .iter()
                .filter(|(_, node)| node.live() == Some(Live::Polite))
                .map(|(id, node)| {
                    (
                        *id,
                        node.label().or(node.value()).unwrap_or_default().to_owned(),
                    )
                })
        })
        .collect()
}

fn has_selector(fixture: &mut Fixture, selector: &str) -> bool {
    fixture
        .visual
        .debug_bounds(Box::leak(selector.to_owned().into_boxed_str()))
        .is_some()
}

fn set_locale(fixture: &mut Fixture, locale: &str) {
    fixture.visual.update(|_, cx| {
        yard_i18n::set_system_locale_for_tests(cx, Some(locale));
    });
    fixture.draw();
}

/// Dispatches both key down and key up, unlike `simulate_keystrokes` which
/// sends only `KeyDownEvent`.
fn press_key(fixture: &mut Fixture, key: &str) {
    let os = fixture.visual.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os(key, os)
        .expect("valid keystroke")
        .with_simulated_ime();
    fixture
        .visual
        .update(|window, cx| window.dispatch_keystroke(keystroke.clone(), cx));
    fixture.visual.simulate_event(KeyUpEvent { keystroke });
    fixture.draw();
}

fn tab_to_button(fixture: &mut Fixture, selector: &str) {
    for _ in 0..20 {
        fixture.visual.simulate_keystrokes("tab");
        fixture.draw();
        if fixture.visual.update(|window, cx| {
            settings_editor::debug_control_focus(window, cx, selector)
                .is_some_and(|focus| focus.is_focused(window))
        }) {
            return;
        }
    }
    panic!("Tab did not reach {selector}");
}

// --- 1. Sidebar placement, keyboard reach, and missing path ------------------

#[gpui::test]
fn shortcuts_page_is_hidden_without_user_keymap_path(cx: &mut TestAppContext) {
    let mut f = support::fixture(cx, "{}");
    assert!(f.visual.read(user_keymap_path).is_none());
    f.open();
    bounds(&mut f, "settings-group:preferences");
    assert!(f.visual.debug_bounds("settings-nav:shortcuts").is_none());
}

#[gpui::test]
fn shortcuts_page_follows_preferences_pages_and_is_reached_by_keyboard(cx: &mut TestAppContext) {
    let mut s = ShortcutsFixture::new(cx, &default_keymap());
    let expected_path = s.keymap_path.clone();
    assert_eq!(s.fixture.visual.read(user_keymap_path), Some(expected_path));

    s.fixture.open();
    let prefs = bounds(&mut s.fixture, "settings-group:preferences");
    let nav = bounds(&mut s.fixture, "settings-nav:shortcuts");
    contains(prefs, nav);
    for preceding in [
        "settings-nav:general",
        "settings-nav:appearance",
        "settings-nav:accessibility",
    ] {
        assert!(
            bounds(&mut s.fixture, preceding).bottom() <= nav.top(),
            "shortcuts nav must appear after {preceding}"
        );
    }
    assert!(nav.bottom() <= bounds(&mut s.fixture, "settings-group:system").top());

    let tree = s.fixture.tree();
    assert_eq!(
        node_at(
            &mut s.fixture,
            &tree,
            "settings-nav:shortcuts",
            Role::ListBoxOption
        )
        .label(),
        Some("Shortcuts")
    );

    // Navigate with the keyboard from Accessibility to Shortcuts and activate it.
    s.fixture.focus("settings-nav:accessibility");
    s.fixture.visual.simulate_keystrokes("down");
    s.fixture.draw();
    support::contracts::assert_native_focus(&mut s.fixture, "settings-nav:shortcuts");
    s.fixture.visual.simulate_keystrokes("enter");
    s.fixture.draw();

    let tree = s.fixture.tree();
    assert!(
        tree.nodes.iter().any(|(_, node)| node.role() == Role::List),
        "shortcuts page must expose its rows as Role::List"
    );
    assert!(has_selector(
        &mut s.fixture,
        &format!("shortcut-row:{SAVE}")
    ));

    // Vietnamese page title in the sidebar.
    set_locale(&mut s.fixture, "vi");
    let tree = s.fixture.tree();
    assert_eq!(
        node_at(
            &mut s.fixture,
            &tree,
            "settings-nav:shortcuts",
            Role::ListBoxOption
        )
        .label(),
        Some("Phím tắt")
    );
}

// --- 2. Rows: title, keys, context, source, conflict warning -----------------

#[gpui::test]
fn rows_show_title_keys_context_source_and_conflict_warning(cx: &mut TestAppContext) {
    let mut s = ShortcutsFixture::new(cx, &default_keymap());
    s.open_shortcuts();

    let save_key_text = key_display(&s.fixture, SAVE_KEY);
    let open_key_text = key_display(&s.fixture, OPEN_KEY);
    let user_key_text = key_display(&s.fixture, USER_KEY);
    let ext_key_text = key_display(&s.fixture, EXT_KEY);

    let all_shortcuts = s.fixture.visual.read(shortcuts);
    assert!(all_shortcuts.iter().any(|row| row.action == SAVE));

    let tree = s.fixture.tree();
    for action in [
        SAVE,
        OPEN_FILE,
        CONFLICT_A,
        CONFLICT_B,
        USER_ACTION,
        EXT_ACTION,
    ] {
        let item = node_at(
            &mut s.fixture,
            &tree,
            &format!("shortcut-row:{action}"),
            Role::ListItem,
        );
        assert_eq!(item.role(), Role::ListItem);
    }

    let save_text = row_text(&mut s.fixture, SAVE);
    assert!(
        save_text.contains("Save"),
        "save row missing title: {save_text}"
    );
    assert!(
        save_text.contains(&save_key_text),
        "save row missing menu-formatted keys {save_key_text:?}: {save_text}"
    );
    assert!(
        save_text.contains("Shell"),
        "save row missing context Shell: {save_text}"
    );
    assert!(
        save_text.to_lowercase().contains("shell"),
        "save row missing Shell source: {save_text}"
    );

    let open_text = row_text(&mut s.fixture, OPEN_FILE);
    assert!(
        open_text.contains("Open file"),
        "open row missing title: {open_text}"
    );
    assert!(
        open_text.contains(&open_key_text),
        "open row missing menu-formatted keys {open_key_text:?}: {open_text}"
    );
    assert!(
        !open_text.contains("Shell"),
        "global binding should not show Shell context: {open_text}"
    );
    assert!(
        open_text.to_lowercase().contains("ui"),
        "open row missing UI source: {open_text}"
    );

    let user_text = row_text(&mut s.fixture, USER_ACTION);
    assert!(
        user_text.contains(&user_key_text),
        "user row missing keys {user_key_text:?}: {user_text}"
    );
    assert!(
        user_text.to_lowercase().contains("user"),
        "user row missing User source: {user_text}"
    );

    let ext_text = row_text(&mut s.fixture, EXT_ACTION);
    assert!(
        ext_text.contains(&ext_key_text),
        "extension row missing keys {ext_key_text:?}: {ext_text}"
    );
    assert!(
        ext_text.contains("sample_ext"),
        "extension row missing extension name: {ext_text}"
    );

    let conflict_a_text = row_text(&mut s.fixture, CONFLICT_A);
    assert!(
        conflict_a_text.contains(CONFLICT_B)
            || conflict_a_text.to_lowercase().contains("conflict b"),
        "conflict A row must warn naming Conflict B: {conflict_a_text}"
    );
    let conflict_b_text = row_text(&mut s.fixture, CONFLICT_B);
    assert!(
        conflict_b_text.contains(CONFLICT_A)
            || conflict_b_text.to_lowercase().contains("conflict a"),
        "conflict B row must warn naming Conflict A: {conflict_b_text}"
    );
}

// --- 3. Search in English & Vietnamese + empty message -----------------------

#[gpui::test]
fn search_filters_rows_in_english_and_vietnamese_and_shows_empty_message(cx: &mut TestAppContext) {
    let mut s = ShortcutsFixture::new(cx, &default_keymap());
    s.open_shortcuts();

    // By title, case-insensitive.
    s.fixture.search("OPEN FILE");
    assert!(has_selector(
        &mut s.fixture,
        &format!("shortcut-row:{OPEN_FILE}")
    ));
    assert!(!has_selector(
        &mut s.fixture,
        &format!("shortcut-row:{SAVE}")
    ));

    // By action name.
    s.fixture.search(USER_ACTION);
    assert!(has_selector(
        &mut s.fixture,
        &format!("shortcut-row:{USER_ACTION}")
    ));
    assert!(!has_selector(
        &mut s.fixture,
        &format!("shortcut-row:{SAVE}")
    ));

    // By keys (f9 is bound to FunctionKey).
    s.fixture.search("f9");
    assert!(has_selector(
        &mut s.fixture,
        &format!("shortcut-row:{FUNCTION_KEY}")
    ));
    assert!(!has_selector(
        &mut s.fixture,
        &format!("shortcut-row:{SAVE}")
    ));

    // Empty result in English.
    s.fixture.search("no-shortcut-match-8342");
    assert!(!has_selector(
        &mut s.fixture,
        &format!("shortcut-row:{SAVE}")
    ));
    text_at(&mut s.fixture, "settings-no-matches", "No shortcuts match");

    // Vietnamese accent-insensitive search and empty message.
    set_locale(&mut s.fixture, "vi");
    text_at(
        &mut s.fixture,
        "settings-no-matches",
        "Không có phím tắt nào khớp",
    );

    s.fixture.search("mo tep");
    assert!(has_selector(
        &mut s.fixture,
        &format!("shortcut-row:{OPEN_FILE}")
    ));
    assert!(!has_selector(
        &mut s.fixture,
        &format!("shortcut-row:{SAVE}")
    ));

    s.fixture.search("");
    assert!(has_selector(
        &mut s.fixture,
        &format!("shortcut-row:{SAVE}")
    ));
    assert!(has_selector(
        &mut s.fixture,
        &format!("shortcut-row:{OPEN_FILE}")
    ));
    assert!(!has_selector(&mut s.fixture, "settings-no-matches"));
}

// --- 4. Change: capture single key, then chord, enter saves ------------------

#[gpui::test]
fn change_captures_single_key_and_chord_and_saves_to_keymap_json(cx: &mut TestAppContext) {
    let mut s = ShortcutsFixture::new(cx, "[]");
    s.open_shortcuts();
    s.fixture.search(SAVE);

    let single_text = key_display(&s.fixture, SINGLE_KEY);
    let chord = format!("{CHORD_FIRST} {CHORD_SECOND}");
    let chord_text = key_display(&s.fixture, &chord);

    // Single keystroke capture.
    click(&mut s.fixture, &format!("shortcut-change:{SAVE}"));
    bounds(&mut s.fixture, &format!("shortcut-capture:{SAVE}"));
    s.fixture.visual.simulate_keystrokes(SINGLE_KEY);
    s.fixture.draw();
    text_at(
        &mut s.fixture,
        &format!("shortcut-capture:{SAVE}"),
        &single_text,
    );
    s.fixture.visual.simulate_keystrokes("enter");
    s.fixture.draw();
    s.wait_for_reload(cx);

    assert!(!has_selector(
        &mut s.fixture,
        &format!("shortcut-capture:{SAVE}")
    ));
    let file = s.keymap_json();
    let written = entries(&file);
    assert!(
        written.iter().any(|&(ctx, _, field, keys, val)| {
            ctx == Some("Shell") && field == "bindings" && keys == SINGLE_KEY && *val == json!(SAVE)
        }),
        "expected user binding {SINGLE_KEY} -> {SAVE} in {file:#?}"
    );
    assert!(
        written.iter().any(|&(ctx, mapped, field, keys, val)| {
            ctx == Some("Shell")
                && mapped
                && field == "unbind"
                && keys == SAVE_KEY
                && *val == json!(SAVE)
        }),
        "expected default unbind {SAVE_KEY} -> {SAVE} in {file:#?}"
    );
    assert!(row_text(&mut s.fixture, SAVE).contains(&single_text));

    // Two-keystroke chord capture replaces the user binding.
    click(&mut s.fixture, &format!("shortcut-change:{SAVE}"));
    s.fixture.visual.simulate_keystrokes(CHORD_FIRST);
    s.fixture.draw();
    s.fixture.visual.simulate_keystrokes(CHORD_SECOND);
    s.fixture.draw();
    text_at(
        &mut s.fixture,
        &format!("shortcut-capture:{SAVE}"),
        &chord_text,
    );
    s.fixture.visual.simulate_keystrokes("enter");
    s.fixture.draw();
    s.wait_for_reload(cx);

    let file = s.keymap_json();
    let written = entries(&file);
    assert!(
        written.iter().any(|&(ctx, _, field, keys, val)| {
            ctx == Some("Shell") && field == "bindings" && keys == chord && *val == json!(SAVE)
        }),
        "expected chord binding {chord} -> {SAVE} in {file:#?}"
    );
    assert!(row_text(&mut s.fixture, SAVE).contains(&chord_text));

    // A third keystroke during capture never produces a three-keystroke binding.
    click(&mut s.fixture, &format!("shortcut-change:{SAVE}"));
    s.fixture.visual.simulate_keystrokes(CHORD_FIRST);
    s.fixture.draw();
    s.fixture.visual.simulate_keystrokes(CHORD_SECOND);
    s.fixture.draw();
    s.fixture.visual.simulate_keystrokes(SINGLE_KEY);
    s.fixture.draw();
    s.fixture.visual.simulate_keystrokes("enter");
    s.fixture.draw();
    s.wait_for_reload(cx);

    let file = s.keymap_json();
    let written = entries(&file);
    assert!(
        written
            .iter()
            .filter(|&&(ctx, _, field, _, val)| {
                ctx == Some("Shell") && field == "bindings" && *val == json!(SAVE)
            })
            .all(|&(_, _, _, keys, _)| keys.split_whitespace().count() <= 2),
        "capture must record at most two keystrokes: {file:#?}"
    );
}

// --- 5. Capture does not run the shortcut it records -------------------------

#[gpui::test]
fn capture_does_not_run_recorded_shortcut(cx: &mut TestAppContext) {
    let mut s = ShortcutsFixture::new(cx, "[]");
    s.open_shortcuts();
    s.fixture.search(SAVE);

    // Confirm the test action runs when not capturing.
    s.fixture.visual.simulate_keystrokes(TRIGGER_KEY);
    s.fixture.draw();
    assert_eq!(s.triggered.get(), 1);

    // Capture the single-key trigger: it must be shown and never dispatched.
    click(&mut s.fixture, &format!("shortcut-change:{SAVE}"));
    s.fixture.visual.simulate_keystrokes(TRIGGER_KEY);
    s.fixture.draw();
    assert_eq!(
        s.triggered.get(),
        1,
        "capture must intercept the single-key shortcut without running it"
    );
    let trigger_text = key_display(&s.fixture, TRIGGER_KEY);
    text_at(
        &mut s.fixture,
        &format!("shortcut-capture:{SAVE}"),
        &trigger_text,
    );
    s.fixture.visual.simulate_keystrokes("escape");
    s.fixture.draw();

    // Capture a two-key chord trigger: neither key runs the chord action.
    click(&mut s.fixture, &format!("shortcut-change:{SAVE}"));
    s.fixture.visual.simulate_keystrokes(TRIGGER_CHORD_FIRST);
    s.fixture.draw();
    s.fixture.visual.simulate_keystrokes(TRIGGER_CHORD_SECOND);
    s.fixture.draw();
    assert_eq!(
        s.chord_triggered.get(),
        0,
        "capture must intercept chord shortcuts without running them"
    );
    s.fixture.visual.simulate_keystrokes("escape");
    s.fixture.draw();
}

// --- 6. Escape leaves capture without saving or closing ----------------------

#[gpui::test]
fn escape_cancels_capture_without_saving_or_closing_settings(cx: &mut TestAppContext) {
    let mut s = ShortcutsFixture::new(cx, "[]");
    s.open_shortcuts();
    s.fixture.search(SAVE);

    let pages_before = s
        .fixture
        .visual
        .update(|window, cx| yard_shell::open_pages(window, cx));
    let bytes_before = s.keymap_bytes();
    let original_key_text = key_display(&s.fixture, SAVE_KEY);

    click(&mut s.fixture, &format!("shortcut-change:{SAVE}"));
    s.fixture.visual.simulate_keystrokes(SINGLE_KEY);
    s.fixture.draw();
    bounds(&mut s.fixture, &format!("shortcut-capture:{SAVE}"));

    s.fixture.visual.simulate_keystrokes("escape");
    s.fixture.draw();

    assert!(!has_selector(
        &mut s.fixture,
        &format!("shortcut-capture:{SAVE}")
    ));
    assert_eq!(
        s.fixture
            .visual
            .update(|window, cx| yard_shell::open_pages(window, cx)),
        pages_before,
        "Escape during capture must keep Settings open"
    );
    assert!(
        has_selector(&mut s.fixture, &format!("shortcut-row:{SAVE}")),
        "Escape during capture must keep the Shortcuts page open"
    );
    assert_eq!(
        s.keymap_bytes(),
        bytes_before,
        "Escape during capture must write nothing"
    );
    assert!(row_text(&mut s.fixture, SAVE).contains(&original_key_text));
}

// --- 7. Remove and Restore ---------------------------------------------------

#[gpui::test]
fn remove_and_restore_update_keymap_json_and_restore_visibility(cx: &mut TestAppContext) {
    let mut s = ShortcutsFixture::new(cx, &default_keymap());
    s.open_shortcuts();
    s.fixture.search(SAVE);
    assert!(has_selector(
        &mut s.fixture,
        &format!("shortcut-row:{SAVE}")
    ));

    // Untouched default: Change + Remove, no Restore.
    assert!(has_selector(
        &mut s.fixture,
        &format!("shortcut-change:{SAVE}")
    ));
    assert!(has_selector(
        &mut s.fixture,
        &format!("shortcut-remove:{SAVE}")
    ));
    assert!(!has_selector(
        &mut s.fixture,
        &format!("shortcut-restore:{SAVE}")
    ));

    // User binding: Change + Remove + Restore.
    s.fixture.search(USER_ACTION);
    assert!(has_selector(
        &mut s.fixture,
        &format!("shortcut-row:{USER_ACTION}")
    ));
    assert!(has_selector(
        &mut s.fixture,
        &format!("shortcut-change:{USER_ACTION}")
    ));
    assert!(has_selector(
        &mut s.fixture,
        &format!("shortcut-remove:{USER_ACTION}")
    ));
    assert!(has_selector(
        &mut s.fixture,
        &format!("shortcut-restore:{USER_ACTION}")
    ));

    // Remove the default Save binding -> adds unbind, hides Remove, shows Restore.
    s.fixture.search(SAVE);
    click(&mut s.fixture, &format!("shortcut-remove:{SAVE}"));
    s.wait_for_reload(cx);
    let file = s.keymap_json();
    assert!(
        entries(&file)
            .iter()
            .any(|&(ctx, mapped, field, keys, val)| {
                ctx == Some("Shell")
                    && mapped
                    && field == "unbind"
                    && keys == SAVE_KEY
                    && *val == json!(SAVE)
            }),
        "expected unbind for {SAVE} in {file:#?}"
    );
    assert!(has_selector(
        &mut s.fixture,
        &format!("shortcut-row:{SAVE}")
    ));
    assert!(!has_selector(
        &mut s.fixture,
        &format!("shortcut-remove:{SAVE}")
    ));
    assert!(has_selector(
        &mut s.fixture,
        &format!("shortcut-restore:{SAVE}")
    ));

    // Restore Save -> removes unbind, brings back Remove, hides Restore.
    click(&mut s.fixture, &format!("shortcut-restore:{SAVE}"));
    s.wait_for_reload(cx);
    let file = s.keymap_json();
    assert!(
        !entries(&file)
            .iter()
            .any(|&(_, _, _, _, val)| *val == json!(SAVE)),
        "expected {SAVE} removed from keymap.json: {file:#?}"
    );
    assert!(has_selector(
        &mut s.fixture,
        &format!("shortcut-row:{SAVE}")
    ));
    assert!(has_selector(
        &mut s.fixture,
        &format!("shortcut-remove:{SAVE}")
    ));
    assert!(!has_selector(
        &mut s.fixture,
        &format!("shortcut-restore:{SAVE}")
    ));

    // Remove the user binding -> deletes entry and empty section, hides Restore.
    s.fixture.search(USER_ACTION);
    click(&mut s.fixture, &format!("shortcut-remove:{USER_ACTION}"));
    s.wait_for_reload(cx);
    assert_eq!(s.keymap_json(), json!([]));
    assert!(has_selector(
        &mut s.fixture,
        &format!("shortcut-row:{USER_ACTION}")
    ));
    assert!(!has_selector(
        &mut s.fixture,
        &format!("shortcut-remove:{USER_ACTION}")
    ));
    assert!(!has_selector(
        &mut s.fixture,
        &format!("shortcut-restore:{USER_ACTION}")
    ));
}

#[gpui::test]
fn action_without_binding_omits_remove_and_restore(cx: &mut TestAppContext) {
    let mut s = ShortcutsFixture::with_setup(
        cx,
        "[]",
        Box::new(|cx, _| {
            gpui::actions!(shortcut_test_extra, [UnboundOnly]);
            let ext = Extension::new(cx, "shortcut_test_extra").unwrap();
            ext.on_action::<UnboundOnly>(cx, |_, _, _| {});
        }),
    );
    s.open_shortcuts();
    let unbound_only = "shortcut_test_extra::UnboundOnly";
    s.fixture.search(unbound_only);
    assert!(has_selector(
        &mut s.fixture,
        &format!("shortcut-change:{unbound_only}")
    ));
    assert!(!has_selector(
        &mut s.fixture,
        &format!("shortcut-remove:{unbound_only}")
    ));
    assert!(!has_selector(
        &mut s.fixture,
        &format!("shortcut-restore:{unbound_only}")
    ));
}

// --- 8. Broken keymap.json callout & disabled buttons ------------------------

#[gpui::test]
fn broken_keymap_shows_callout_and_disables_change_buttons(cx: &mut TestAppContext) {
    let broken = "{not valid json";
    let mut s = ShortcutsFixture::new(cx, broken);
    let problem = s.fixture.visual.read(|cx| {
        keymap_problems(cx)
            .file
            .expect("broken keymap file problem")
    });
    let bytes_before = s.keymap_bytes();

    s.open_shortcuts();

    let first_row = bounds(&mut s.fixture, &format!("shortcut-row:{SAVE}"));
    let tree = s.fixture.tree();
    let scale = s.fixture.visual.update(|w, _| f64::from(w.scale_factor()));
    let row_top = f64::from(f32::from(first_row.top())) * scale;
    assert!(
        tree.nodes.iter().any(|(_, node)| {
            let text_matches = node.label().is_some_and(|t| t.contains(&problem))
                || node.value().is_some_and(|t| t.contains(&problem))
                || node.description().is_some_and(|t| t.contains(&problem));
            text_matches && node.bounds().is_some_and(|b| b.y0 <= row_top)
        }),
        "expected callout containing {problem:?} above rows"
    );

    s.fixture.search(SAVE);
    let tree = s.fixture.tree();
    assert!(
        button_at(&mut s.fixture, &tree, &format!("shortcut-change:{SAVE}")).is_disabled(),
        "Change button must be disabled when keymap.json is broken"
    );
    assert!(
        button_at(&mut s.fixture, &tree, &format!("shortcut-remove:{SAVE}")).is_disabled(),
        "Remove button must be disabled when keymap.json is broken"
    );

    // Clicking disabled Change does not start capture or touch the file.
    click(&mut s.fixture, &format!("shortcut-change:{SAVE}"));
    assert!(!has_selector(
        &mut s.fixture,
        &format!("shortcut-capture:{SAVE}")
    ));
    assert_eq!(s.keymap_bytes(), bytes_before);
}

// --- 9. Action needing input has no Change button ----------------------------

#[gpui::test]
fn action_needing_input_omits_change_button(cx: &mut TestAppContext) {
    let mut s = ShortcutsFixture::new(cx, "[]");
    s.open_shortcuts();
    s.fixture.search(WITH_INPUT);

    assert!(has_selector(
        &mut s.fixture,
        &format!("shortcut-row:{WITH_INPUT}")
    ));
    assert!(!has_selector(
        &mut s.fixture,
        &format!("shortcut-change:{WITH_INPUT}")
    ));
    assert!(has_selector(
        &mut s.fixture,
        &format!("shortcut-remove:{WITH_INPUT}")
    ));
    assert!(!has_selector(
        &mut s.fixture,
        &format!("shortcut-restore:{WITH_INPUT}")
    ));

    // Remove and Restore still work for an action that needs input.
    click(&mut s.fixture, &format!("shortcut-remove:{WITH_INPUT}"));
    s.wait_for_reload(cx);
    assert!(!has_selector(
        &mut s.fixture,
        &format!("shortcut-change:{WITH_INPUT}")
    ));
    assert!(has_selector(
        &mut s.fixture,
        &format!("shortcut-restore:{WITH_INPUT}")
    ));
    let file = s.keymap_json();
    assert!(
        entries(&file)
            .iter()
            .any(|&(_, _, field, keys, val)| field == "unbind"
                && keys == INPUT_KEY
                && *val == json!(WITH_INPUT)),
        "expected unbind for {WITH_INPUT} in {file:#?}"
    );
}

// --- 10. Keyboard-only, accessible names (EN/VI), and capture announcement ---

#[gpui::test]
fn keyboard_only_capture_save_accessible_names_and_announcement(cx: &mut TestAppContext) {
    let initial = json!([
        {
            "context": "Shell",
            "bindings": {
                USER_KEY: SAVE
            }
        }
    ])
    .to_string();
    let mut s = ShortcutsFixture::new(cx, &initial);
    s.open_shortcuts();
    s.fixture.search(SAVE);

    // Accessible names in English.
    let tree = s.fixture.tree();
    let change_en = button_at(&mut s.fixture, &tree, &format!("shortcut-change:{SAVE}"))
        .label()
        .expect("change button label")
        .to_owned();
    let remove_en = button_at(&mut s.fixture, &tree, &format!("shortcut-remove:{SAVE}"))
        .label()
        .expect("remove button label")
        .to_owned();
    let restore_en = button_at(&mut s.fixture, &tree, &format!("shortcut-restore:{SAVE}"))
        .label()
        .expect("restore button label")
        .to_owned();
    assert_eq!(change_en, "Change shortcut for Save");
    assert_eq!(remove_en, "Remove shortcut for Save");
    assert_eq!(restore_en, "Restore shortcut for Save");

    // Accessible names in Vietnamese include the localized title and differ from English.
    set_locale(&mut s.fixture, "vi");
    let tree = s.fixture.tree();
    let change_vi = button_at(&mut s.fixture, &tree, &format!("shortcut-change:{SAVE}"))
        .label()
        .expect("vi change button label")
        .to_owned();
    let remove_vi = button_at(&mut s.fixture, &tree, &format!("shortcut-remove:{SAVE}"))
        .label()
        .expect("vi remove button label")
        .to_owned();
    let restore_vi = button_at(&mut s.fixture, &tree, &format!("shortcut-restore:{SAVE}"))
        .label()
        .expect("vi restore button label")
        .to_owned();
    for (vi, en) in [
        (&change_vi, &change_en),
        (&remove_vi, &remove_en),
        (&restore_vi, &restore_en),
    ] {
        assert!(
            vi.contains("Lưu"),
            "Vietnamese button name missing title: {vi}"
        );
        assert_ne!(vi, en, "button name not translated to Vietnamese: {vi}");
    }
    assert_ne!(change_vi, remove_vi);
    assert_ne!(change_vi, restore_vi);
    assert_ne!(remove_vi, restore_vi);

    // Back to English: use keyboard only to tab to Change, start capture, check announcement, and save.
    set_locale(&mut s.fixture, "en");
    let mut reached_change = false;
    for _ in 0..20 {
        s.fixture.visual.simulate_keystrokes("tab");
        s.fixture.draw();
        if s.fixture.visual.update(|window, cx| {
            settings_editor::debug_control_focus(window, cx, &format!("shortcut-change:{SAVE}"))
                .is_some_and(|focus| focus.is_focused(window))
        }) {
            reached_change = true;
            break;
        }
    }
    assert!(reached_change, "Tab must reach shortcut-change:{SAVE}");

    drain_a11y(&mut s.fixture);
    press_key(&mut s.fixture, "enter");
    bounds(&mut s.fixture, &format!("shortcut-capture:{SAVE}"));

    let frames = drain_a11y(&mut s.fixture);
    let announcements = polite_announcements(&frames);
    assert!(
        announcements
            .iter()
            .any(|(_, text)| text == "Press the new shortcut"),
        "expected Polite announcement 'Press the new shortcut', got {announcements:#?}"
    );

    s.fixture.visual.simulate_keystrokes(SINGLE_KEY);
    s.fixture.draw();
    s.fixture.visual.simulate_keystrokes("enter");
    s.fixture.draw();
    s.wait_for_reload(cx);

    let file = s.keymap_json();
    assert!(
        entries(&file).iter().any(|&(ctx, _, field, keys, val)| {
            ctx == Some("Shell") && field == "bindings" && keys == SINGLE_KEY && *val == json!(SAVE)
        }),
        "expected keyboard-captured binding {SINGLE_KEY} -> {SAVE} in {file:#?}"
    );
    let single_text = key_display(&s.fixture, SINGLE_KEY);
    assert!(row_text(&mut s.fixture, SAVE).contains(&single_text));
}

// --- 11. One key press (down + up) activates a row button once ---------------

#[gpui::test]
fn remove_default_with_enter_press_and_release_writes_one_unbind(cx: &mut TestAppContext) {
    let mut s = ShortcutsFixture::new(cx, "[]");
    s.open_shortcuts();
    s.fixture.search(SAVE);

    tab_to_button(&mut s.fixture, &format!("shortcut-remove:{SAVE}"));
    press_key(&mut s.fixture, "enter");
    s.wait_for_reload(cx);

    let file = s.keymap_json();
    let sections = file.as_array().expect("keymap.json must be a JSON array");
    assert_eq!(
        sections.len(),
        1,
        "one Enter press must write one unbind section: {file:#?}"
    );
    let written = entries(&file);
    assert_eq!(
        written.len(),
        1,
        "one Enter press must write one unbind entry: {written:#?}"
    );
    let (ctx, mapped, field, keys, val) = written[0];
    assert_eq!(ctx, Some("Shell"));
    assert!(mapped);
    assert_eq!(field, "unbind");
    assert_eq!(keys, SAVE_KEY);
    assert_eq!(*val, json!(SAVE));
    assert!(!has_selector(
        &mut s.fixture,
        &format!("shortcut-remove:{SAVE}")
    ));
    assert!(has_selector(
        &mut s.fixture,
        &format!("shortcut-restore:{SAVE}")
    ));
    assert!(!has_selector(
        &mut s.fixture,
        &format!("shortcut-error:{SAVE}")
    ));
}

#[gpui::test]
fn remove_default_with_space_press_and_release_writes_one_unbind(cx: &mut TestAppContext) {
    let mut s = ShortcutsFixture::new(cx, "[]");
    s.open_shortcuts();
    s.fixture.search(SAVE);

    tab_to_button(&mut s.fixture, &format!("shortcut-remove:{SAVE}"));
    press_key(&mut s.fixture, "space");
    s.wait_for_reload(cx);

    let file = s.keymap_json();
    let sections = file.as_array().expect("keymap.json must be a JSON array");
    assert_eq!(
        sections.len(),
        1,
        "one Space press must write one unbind section: {file:#?}"
    );
    let written = entries(&file);
    assert_eq!(
        written.len(),
        1,
        "one Space press must write one unbind entry: {written:#?}"
    );
    let (ctx, mapped, field, keys, val) = written[0];
    assert_eq!(ctx, Some("Shell"));
    assert!(mapped);
    assert_eq!(field, "unbind");
    assert_eq!(keys, SAVE_KEY);
    assert_eq!(*val, json!(SAVE));
    assert!(!has_selector(
        &mut s.fixture,
        &format!("shortcut-remove:{SAVE}")
    ));
    assert!(has_selector(
        &mut s.fixture,
        &format!("shortcut-restore:{SAVE}")
    ));
    assert!(!has_selector(
        &mut s.fixture,
        &format!("shortcut-error:{SAVE}")
    ));
}

#[gpui::test]
fn restore_with_enter_press_and_release_restores_once_without_error(cx: &mut TestAppContext) {
    let initial = json!([
        {
            "context": "Shell",
            "bindings": {
                USER_KEY: SAVE
            }
        }
    ])
    .to_string();
    let mut s = ShortcutsFixture::new(cx, &initial);
    s.open_shortcuts();
    s.fixture.search(SAVE);

    tab_to_button(&mut s.fixture, &format!("shortcut-restore:{SAVE}"));
    let restore_count = yard_test::capture_trace(|trace| {
        press_key(&mut s.fixture, "enter");
        trace
            .groups()
            .into_iter()
            .filter(|group| group.name == "shortcut-change")
            .count()
    });
    s.wait_for_reload(cx);

    assert_eq!(
        restore_count, 1,
        "one Enter press on Restore must call change_shortcut once"
    );
    assert_eq!(s.keymap_json(), json!([]));
    assert!(!has_selector(
        &mut s.fixture,
        &format!("shortcut-restore:{SAVE}")
    ));
    assert!(!has_selector(
        &mut s.fixture,
        &format!("shortcut-error:{SAVE}")
    ));
}

#[gpui::test]
fn change_with_enter_press_and_release_captures_and_saves_once(cx: &mut TestAppContext) {
    let mut s = ShortcutsFixture::new(cx, "[]");
    s.open_shortcuts();
    s.fixture.search(SAVE);

    tab_to_button(&mut s.fixture, &format!("shortcut-change:{SAVE}"));
    press_key(&mut s.fixture, "enter");

    let capture_selector = format!("shortcut-capture:{SAVE}");
    bounds(&mut s.fixture, &capture_selector);
    text_at(&mut s.fixture, &capture_selector, "Press the new shortcut");

    let single_text = key_display(&s.fixture, SINGLE_KEY);
    press_key(&mut s.fixture, SINGLE_KEY);
    text_at(&mut s.fixture, &capture_selector, &single_text);

    let save_count = yard_test::capture_trace(|trace| {
        press_key(&mut s.fixture, "enter");
        trace
            .groups()
            .into_iter()
            .filter(|group| group.name == "shortcut-change")
            .count()
    });
    s.wait_for_reload(cx);

    assert_eq!(
        save_count, 1,
        "one Enter press to save capture must call change_shortcut once"
    );
    assert!(!has_selector(
        &mut s.fixture,
        &format!("shortcut-capture:{SAVE}")
    ));
    let file = s.keymap_json();
    let written = entries(&file);
    assert_eq!(
        written
            .iter()
            .filter(|&&(ctx, _, field, keys, val)| {
                ctx == Some("Shell")
                    && field == "bindings"
                    && keys == SINGLE_KEY
                    && *val == json!(SAVE)
            })
            .count(),
        1,
        "expected one binding {SINGLE_KEY} -> {SAVE} in {file:#?}"
    );
    assert_eq!(
        written
            .iter()
            .filter(|&&(ctx, mapped, field, keys, val)| {
                ctx == Some("Shell")
                    && mapped
                    && field == "unbind"
                    && keys == SAVE_KEY
                    && *val == json!(SAVE)
            })
            .count(),
        1,
        "expected one unbind {SAVE_KEY} -> {SAVE} in {file:#?}"
    );
    assert!(row_text(&mut s.fixture, SAVE).contains(&single_text));
    assert!(!has_selector(
        &mut s.fixture,
        &format!("shortcut-error:{SAVE}")
    ));
}

// --- 12. Shared action labels (EN/VI live switch) and hidden actions ---------

#[gpui::test]
fn platform_action_uses_translated_label_updates_live_and_is_searchable(cx: &mut TestAppContext) {
    let mut s = ShortcutsFixture::new(cx, "[]");
    s.open_shortcuts();

    let action = "yard::ToggleZoom";
    let en_label = "yard: toggle zoom";
    let vi_label = "yard: bật/tắt thu phóng";

    // English label matches yard_ui::action_label.
    s.fixture.search(action);
    assert_eq!(
        s.fixture
            .visual
            .read(|cx| yard_ui::action_label(cx, action).map(|l| l.to_string())),
        Some(en_label.to_owned())
    );
    let tree = s.fixture.tree();
    assert_eq!(
        node_at(
            &mut s.fixture,
            &tree,
            &format!("shortcut-row:{action}"),
            Role::ListItem
        )
        .label(),
        Some(en_label)
    );
    assert!(row_text(&mut s.fixture, action).contains(en_label));

    // Switching live to Vietnamese replaces the English label with the translation.
    set_locale(&mut s.fixture, "vi");
    assert_eq!(
        s.fixture
            .visual
            .read(|cx| yard_ui::action_label(cx, action).map(|l| l.to_string())),
        Some(vi_label.to_owned())
    );
    let tree = s.fixture.tree();
    assert_eq!(
        node_at(
            &mut s.fixture,
            &tree,
            &format!("shortcut-row:{action}"),
            Role::ListItem
        )
        .label(),
        Some(vi_label)
    );
    let vi_text = row_text(&mut s.fixture, action);
    assert!(
        vi_text.contains(vi_label),
        "expected translated {vi_label:?} in Vietnamese row: {vi_text}"
    );
    assert!(
        !vi_text.contains(en_label),
        "raw English {en_label:?} must not remain in Vietnamese row: {vi_text}"
    );

    // Search in Vietnamese finds the row by accented name, unaccented name, and action name.
    for query in ["bật/tắt thu phóng", "bat/tat thu phong", action] {
        s.fixture.search(query);
        assert!(
            has_selector(&mut s.fixture, &format!("shortcut-row:{action}")),
            "Vietnamese search {query:?} must find {action}"
        );
    }

    // Switching live back to English restores the English label.
    set_locale(&mut s.fixture, "en");
    s.fixture.search(action);
    let tree = s.fixture.tree();
    assert_eq!(
        node_at(
            &mut s.fixture,
            &tree,
            &format!("shortcut-row:{action}"),
            Role::ListItem
        )
        .label(),
        Some(en_label)
    );
}

#[gpui::test]
fn hidden_action_remains_a_row_on_the_shortcuts_page(cx: &mut TestAppContext) {
    gpui::actions!(shortcut_test_hidden, [HiddenShortcut]);
    let hidden_name = HiddenShortcut::name_for_type();

    let mut s = ShortcutsFixture::with_setup(
        cx,
        "[]",
        Box::new(|cx, _| {
            let ext = Extension::new(cx, "shortcut_test_hidden").unwrap();
            ext.on_action::<HiddenShortcut>(cx, |_, _, _| {});
            ext.hide_action::<HiddenShortcut>(cx);
        }),
    );
    assert!(
        s.fixture
            .visual
            .read(|cx| yard_ui::is_action_hidden(cx, hidden_name)),
        "{hidden_name} must be hidden from the palette"
    );
    assert!(
        s.fixture
            .visual
            .read(shortcuts)
            .iter()
            .any(|row| row.action == hidden_name),
        "hidden action {hidden_name} must remain in yard_keymap::shortcuts"
    );

    s.open_shortcuts();
    s.fixture.search(hidden_name);
    assert!(
        has_selector(&mut s.fixture, &format!("shortcut-row:{hidden_name}")),
        "hidden action {hidden_name} must still appear as a row on the Shortcuts page"
    );
}
