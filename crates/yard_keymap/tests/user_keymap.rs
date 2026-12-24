use gpui::{InteractiveElement, IntoElement, Styled, TestAppContext};
use std::{
    cell::{Cell, RefCell},
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_keymap::{
    BindingSource, BindingSpec, KeymapProblems, binding_specs, keymap_problems, load_user_keymap,
    rebuild_bindings_with_mapper, register_bindings,
};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-keymap-user-{}-{}-{nanos:x}",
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

gpui::actions!(keymap_test, [Ping, Pong]);

#[derive(Clone, PartialEq, Debug, serde::Deserialize, schemars::JsonSchema, gpui::Action)]
#[action(namespace = keymap_test)]
struct WithInput {
    value: String,
    times: u32,
}

/// Counts of each test action's handler calls.
#[derive(Clone)]
struct Counts {
    pings: Rc<Cell<usize>>,
    pongs: Rc<Cell<usize>>,
    inputs: Rc<RefCell<Vec<WithInput>>>,
}

impl Counts {
    fn new() -> Self {
        Self {
            pings: Rc::new(Cell::new(0)),
            pongs: Rc::new(Cell::new(0)),
            inputs: Rc::new(RefCell::new(Vec::new())),
        }
    }
}

/// A view whose focused element has the `Shell` key context and counts a call
/// to each test action.
struct TestView {
    focus_handle: gpui::FocusHandle,
    counts: Counts,
}

impl gpui::Render for TestView {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let pings = self.counts.pings.clone();
        let pongs = self.counts.pongs.clone();
        let inputs = self.counts.inputs.clone();
        gpui::div()
            .key_context("Shell")
            .track_focus(&self.focus_handle)
            .size_full()
            .on_action(move |_: &Ping, _, _| pings.set(pings.get() + 1))
            .on_action(move |_: &Pong, _, _| pongs.set(pongs.get() + 1))
            .on_action(move |action: &WithInput, _, _| {
                inputs.borrow_mut().push(action.clone());
            })
    }
}

/// Binds `defaults` as the shell's keys, loads `path` as the user keymap over
/// them, then opens a window whose focused element has the `Shell` context.
/// Returns the window's context and how many bindings were bound.
fn load_user_keys<'a>(
    cx: &'a mut TestAppContext,
    counts: &Counts,
    defaults: Vec<gpui::KeyBinding>,
    path: &Path,
) -> (&'a mut gpui::VisualTestContext, usize) {
    let bound = cx.update(|cx| {
        cx.bind_keys(defaults);
        load_user_keymap(cx, path)
    });
    let (view, visual) = cx.add_window_view({
        let counts = counts.clone();
        move |_, cx| TestView {
            focus_handle: cx.focus_handle(),
            counts,
        }
    });
    let focus_handle = visual.update(|_, cx| view.read(cx).focus_handle.clone());
    visual.update(|window, cx| {
        window.focus(&focus_handle, cx);
        window.activate_window();
    });
    (visual, bound)
}

#[gpui::test]
fn a_user_key_runs_its_action_and_the_default_key_still_runs_it(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(
        &path,
        r#"[{"context": "Shell", "bindings": {"cmd-shift-z": "keymap_test::Ping"}}]"#,
    )
    .unwrap();

    let counts = Counts::new();
    let (visual, bound) = load_user_keys(
        cx,
        &counts,
        vec![gpui::KeyBinding::new("ctrl-a", Ping, Some("Shell"))],
        &path,
    );
    assert_eq!(bound, 1);
    visual.simulate_keystrokes("cmd-shift-z");
    assert_eq!(counts.pings.get(), 1);
    // The default key still runs the action.
    visual.simulate_keystrokes("ctrl-a");
    assert_eq!(counts.pings.get(), 2);
    assert_eq!(counts.pongs.get(), 0);
}

#[gpui::test]
fn the_users_binding_replaces_the_default_on_the_same_keys(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(
        &path,
        r#"[{"context": "Shell", "bindings": {"ctrl-a": "keymap_test::Pong"}}]"#,
    )
    .unwrap();

    let counts = Counts::new();
    let (visual, bound) = load_user_keys(
        cx,
        &counts,
        vec![gpui::KeyBinding::new("ctrl-a", Ping, Some("Shell"))],
        &path,
    );
    assert_eq!(bound, 1);
    visual.simulate_keystrokes("ctrl-a");
    // The keystroke runs the user's action, not the default's.
    assert_eq!(counts.pongs.get(), 1);
    assert_eq!(counts.pings.get(), 0);
}

#[gpui::test]
fn null_disables_the_keystrokes_in_that_context(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(
        &path,
        r#"[{"context": "Shell", "bindings": {"ctrl-a": null}}]"#,
    )
    .unwrap();

    let counts = Counts::new();
    let (visual, bound) = load_user_keys(
        cx,
        &counts,
        vec![
            gpui::KeyBinding::new("ctrl-a", Ping, Some("Shell")),
            gpui::KeyBinding::new("ctrl-b", Pong, Some("Shell")),
        ],
        &path,
    );
    // The `null` entry is itself a bound binding.
    assert_eq!(bound, 1);
    visual.simulate_keystrokes("ctrl-a");
    assert_eq!(counts.pings.get(), 0);
    assert_eq!(counts.pongs.get(), 0);
    // The removal is scoped to those keystrokes: the other key still works.
    visual.simulate_keystrokes("ctrl-b");
    assert_eq!(counts.pongs.get(), 1);
}

#[gpui::test]
fn unbind_removes_the_default_binding_of_that_action_for_those_keys(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(
        &path,
        r#"[{"context": "Shell", "bindings": {"ctrl-a": ["zed::Unbind", "keymap_test::Ping"]}}]"#,
    )
    .unwrap();

    let counts = Counts::new();
    let (visual, bound) = load_user_keys(
        cx,
        &counts,
        vec![
            gpui::KeyBinding::new("ctrl-a", Ping, Some("Shell")),
            gpui::KeyBinding::new("ctrl-b", Pong, Some("Shell")),
        ],
        &path,
    );
    assert_eq!(bound, 1);
    // `bindings_for_action` no longer lists the removed binding.
    let ping_bindings = visual.update(|_, cx| {
        cx.key_bindings()
            .borrow()
            .bindings_for_action(&Ping)
            .count()
    });
    assert_eq!(ping_bindings, 0);
    visual.simulate_keystrokes("ctrl-a");
    assert_eq!(counts.pings.get(), 0);
    // Bindings for other actions are untouched.
    visual.simulate_keystrokes("ctrl-b");
    assert_eq!(counts.pongs.get(), 1);
}

#[gpui::test]
fn an_action_with_input_is_built_with_its_input(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(
        &path,
        r#"[{"bindings": {"ctrl-i": ["keymap_test::WithInput", {"value": "hiya", "times": 3}]}}]"#,
    )
    .unwrap();

    let counts = Counts::new();
    let (visual, bound) = load_user_keys(cx, &counts, vec![], &path);
    assert_eq!(bound, 1);
    visual.simulate_keystrokes("ctrl-i");
    assert_eq!(
        counts.inputs.borrow().as_slice(),
        &[WithInput {
            value: "hiya".to_string(),
            times: 3,
        }]
    );
}

#[gpui::test]
fn each_bad_entry_is_skipped_and_the_others_load(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(
        &path,
        r#"[
            {"context": "Shell &&", "bindings": {"ctrl-z": "keymap_test::Pong"}},
            42,
            {"bindings": {
                "cmd-+-x": "keymap_test::Ping",
                "ctrl-x": "keymap_test::Nope",
                "ctrl-c": ["keymap_test::WithInput", {"value": 1, "times": "x"}],
                "ctrl-a": "keymap_test::Ping"
            }},
            {"context": "Shell", "bindings": {"ctrl-p": "keymap_test::Pong"}}
        ]"#,
    )
    .unwrap();

    let counts = Counts::new();
    let (visual, bound) = load_user_keys(cx, &counts, vec![], &path);
    // Only `ctrl-a` and `ctrl-p` bound: a context that cannot be parsed skips
    // its section, a section that is not an object is skipped, and a binding
    // whose keystrokes, action, or action input cannot be read is skipped.
    assert_eq!(bound, 2);

    visual.simulate_keystrokes("ctrl-z");
    visual.simulate_keystrokes("ctrl-x");
    visual.simulate_keystrokes("ctrl-c");
    assert_eq!(counts.pings.get(), 0);
    assert_eq!(counts.pongs.get(), 0);
    assert!(counts.inputs.borrow().is_empty());

    // The good entries on either side of the bad ones still work.
    visual.simulate_keystrokes("ctrl-a");
    visual.simulate_keystrokes("ctrl-p");
    assert_eq!(counts.pings.get(), 1);
    assert_eq!(counts.pongs.get(), 1);
}

#[gpui::test]
fn a_file_that_is_not_json_or_not_an_array_binds_nothing(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let not_json = temp.path().join("not_json.json");
    fs::write(&not_json, "not json").unwrap();
    let not_array = temp.path().join("not_array.json");
    fs::write(
        &not_array,
        r#"{"bindings": {"ctrl-b": "keymap_test::Pong"}}"#,
    )
    .unwrap();

    let counts = Counts::new();
    let (visual, bound) = load_user_keys(
        cx,
        &counts,
        vec![gpui::KeyBinding::new("ctrl-a", Ping, Some("Shell"))],
        &not_json,
    );
    assert_eq!(bound, 0);
    let bound = visual.update(|_, cx| load_user_keymap(cx, &not_array));
    assert_eq!(bound, 0);
    // Only the default binding is in the keymap.
    let total = visual.update(|_, cx| cx.key_bindings().borrow().bindings().len());
    assert_eq!(total, 1);
    visual.simulate_keystrokes("ctrl-a");
    visual.simulate_keystrokes("ctrl-b");
    assert_eq!(counts.pings.get(), 1);
    assert_eq!(counts.pongs.get(), 0);
}

#[gpui::test]
fn no_file_binds_nothing_and_returns_zero(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    assert!(!path.exists());

    let counts = Counts::new();
    let (visual, bound) = load_user_keys(
        cx,
        &counts,
        vec![gpui::KeyBinding::new("ctrl-a", Ping, Some("Shell"))],
        &path,
    );
    assert_eq!(bound, 0);
    let total = visual.update(|_, cx| cx.key_bindings().borrow().bindings().len());
    assert_eq!(total, 1);
    visual.simulate_keystrokes("ctrl-a");
    assert_eq!(counts.pings.get(), 1);
    assert_eq!(counts.pongs.get(), 0);
}

#[gpui::test]
fn an_unbind_block_removes_the_default_binding(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(
        &path,
        r#"[{"context": "Shell", "unbind": {"ctrl-a": "keymap_test::Ping"}}]"#,
    )
    .unwrap();

    let counts = Counts::new();
    let (visual, bound) = load_user_keys(
        cx,
        &counts,
        vec![
            gpui::KeyBinding::new("ctrl-a", Ping, Some("Shell")),
            gpui::KeyBinding::new("ctrl-b", Pong, Some("Shell")),
        ],
        &path,
    );
    assert_eq!(bound, 1);
    let ping_bindings = visual.update(|_, cx| {
        cx.key_bindings()
            .borrow()
            .bindings_for_action(&Ping)
            .count()
    });
    assert_eq!(ping_bindings, 0);
    visual.simulate_keystrokes("ctrl-a");
    assert_eq!(counts.pings.get(), 0);
    // Other default bindings remain untouched.
    visual.simulate_keystrokes("ctrl-b");
    assert_eq!(counts.pongs.get(), 1);
}

#[gpui::test]
fn unbind_loads_before_bindings_of_the_same_section(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    // Place `bindings` before `unbind` in the JSON text so order comes from
    // reading `unbind` first, not from the object's key order.
    fs::write(
        &path,
        r#"[{
            "context": "Shell",
            "bindings": {
                "ctrl-a": "keymap_test::Ping",
                "ctrl-b": "keymap_test::Pong"
            },
            "unbind": {
                "ctrl-a": "keymap_test::Ping",
                "ctrl-b": "keymap_test::Ping"
            }
        }]"#,
    )
    .unwrap();

    let counts = Counts::new();
    let (visual, bound) = load_user_keys(
        cx,
        &counts,
        vec![
            gpui::KeyBinding::new("ctrl-a", Ping, Some("Shell")),
            gpui::KeyBinding::new("ctrl-b", Ping, Some("Shell")),
        ],
        &path,
    );
    assert_eq!(bound, 4);
    let (ping_bindings, pong_bindings) = visual.update(|_, cx| {
        let keymap = cx.key_bindings();
        let keymap = keymap.borrow();
        (
            keymap.bindings_for_action(&Ping).count(),
            keymap.bindings_for_action(&Pong).count(),
        )
    });
    // `ctrl-a` was unbound then rebound to `Ping`; `ctrl-b` was unbound from
    // `Ping` and bound to `Pong`.
    assert_eq!((ping_bindings, pong_bindings), (1, 1));
    visual.simulate_keystrokes("ctrl-a");
    assert_eq!(counts.pings.get(), 1);
    visual.simulate_keystrokes("ctrl-b");
    assert_eq!(counts.pings.get(), 1);
    assert_eq!(counts.pongs.get(), 1);
}

#[gpui::test]
fn an_unbind_entry_with_input_removes_by_action_name(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(
        &path,
        r#"[{
            "context": "Shell",
            "unbind": {
                "ctrl-i": ["keymap_test::WithInput", {"value": "other", "times": 99}]
            }
        }]"#,
    )
    .unwrap();

    let default_action = WithInput {
        value: "default".to_string(),
        times: 1,
    };
    let counts = Counts::new();
    let (visual, bound) = load_user_keys(
        cx,
        &counts,
        vec![
            gpui::KeyBinding::new("ctrl-i", default_action.clone(), Some("Shell")),
            gpui::KeyBinding::new("ctrl-b", Pong, Some("Shell")),
        ],
        &path,
    );
    assert_eq!(bound, 1);
    let remaining = visual.update(|_, cx| {
        cx.key_bindings()
            .borrow()
            .bindings_for_action(&default_action)
            .count()
    });
    assert_eq!(remaining, 0);
    visual.simulate_keystrokes("ctrl-i");
    assert!(counts.inputs.borrow().is_empty());
    visual.simulate_keystrokes("ctrl-b");
    assert_eq!(counts.pongs.get(), 1);
}

#[gpui::test]
fn unbind_refuses_null_and_unbind_itself_and_loads_the_rest(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(
        &path,
        r#"[{
            "context": "Shell",
            "unbind": {
                "ctrl-a": null,
                "ctrl-b": ["zed::Unbind", "keymap_test::Pong"],
                "ctrl-c": "zed::Unbind",
                "ctrl-d": "keymap_test::Ping"
            },
            "bindings": {
                "ctrl-e": "keymap_test::Pong"
            }
        }]"#,
    )
    .unwrap();

    let counts = Counts::new();
    let (visual, bound) = load_user_keys(
        cx,
        &counts,
        vec![
            gpui::KeyBinding::new("ctrl-a", Ping, Some("Shell")),
            gpui::KeyBinding::new("ctrl-b", Pong, Some("Shell")),
            gpui::KeyBinding::new("ctrl-c", Pong, Some("Shell")),
            gpui::KeyBinding::new("ctrl-d", Ping, Some("Shell")),
        ],
        &path,
    );
    // Only the valid unbind (`ctrl-c` is invalid) and `bindings` entry load:
    // `ctrl-d` unbind + `ctrl-e` binding.
    assert_eq!(bound, 2);

    // Refused `unbind` entries neither disable nor remove their defaults.
    visual.simulate_keystrokes("ctrl-a");
    assert_eq!(counts.pings.get(), 1);
    visual.simulate_keystrokes("ctrl-b");
    assert_eq!(counts.pongs.get(), 1);
    visual.simulate_keystrokes("ctrl-c");
    assert_eq!(counts.pongs.get(), 2);

    // Valid `unbind` and `bindings` entries in the same section still load.
    visual.simulate_keystrokes("ctrl-d");
    assert_eq!(counts.pings.get(), 1);
    visual.simulate_keystrokes("ctrl-e");
    assert_eq!(counts.pongs.get(), 3);
}

#[gpui::test]
fn an_unknown_key_leaves_the_sections_bindings_loaded(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(
        &path,
        r#"[{
            "context": "Shell",
            "unknown_option": true,
            "bindings": {"ctrl-a": "keymap_test::Pong"}
        }]"#,
    )
    .unwrap();

    let counts = Counts::new();
    let (visual, bound) = load_user_keys(
        cx,
        &counts,
        vec![gpui::KeyBinding::new("ctrl-a", Ping, Some("Shell"))],
        &path,
    );
    assert_eq!(bound, 1);
    visual.simulate_keystrokes("ctrl-a");
    assert_eq!(counts.pongs.get(), 1);
    assert_eq!(counts.pings.get(), 0);
}

fn map_bracket(keystroke: gpui::Keystroke, use_key_equivalents: bool) -> gpui::KeybindingKeystroke {
    let mut binding = gpui::KeybindingKeystroke::from_keystroke(keystroke);
    if use_key_equivalents && binding.key() == "[" {
        binding.set_key("ö".into());
    }
    binding
}

#[gpui::test]
fn unbind_follows_use_key_equivalents_on_a_mapped_layout(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");
    fs::write(
        &path,
        r#"[
            {"context": "Mapped", "use_key_equivalents": true, "unbind": {"ctrl-[": "keymap_test::Ping"}},
            {"context": "Exact", "unbind": {"ctrl-[": "keymap_test::Ping"}}
        ]"#,
    )
    .unwrap();

    let bound = cx.update(|cx| {
        register_bindings(
            cx,
            vec![
                BindingSpec::new(
                    "ctrl-[",
                    Box::new(Ping),
                    Some("Mapped"),
                    BindingSource::Shell,
                ),
                BindingSpec::new(
                    "ctrl-[",
                    Box::new(Ping),
                    Some("Exact"),
                    BindingSource::Shell,
                ),
            ],
        );
        load_user_keymap(cx, &path)
    });
    assert_eq!(bound, 2);

    type UserPolicies = Vec<(Option<String>, bool)>;
    let user_policies: UserPolicies = cx.read(|cx| {
        binding_specs(cx)
            .into_iter()
            .filter(|spec| spec.source == BindingSource::User)
            .map(|spec| (spec.context, spec.use_key_equivalents))
            .collect()
    });
    assert_eq!(
        user_policies,
        vec![
            (Some("Mapped".to_string()), true),
            (Some("Exact".to_string()), false),
        ]
    );

    cx.update(|cx| rebuild_bindings_with_mapper(cx, &map_bracket));

    type LiveBindings = Vec<(Option<String>, Vec<String>)>;
    let live_pings: LiveBindings = cx.read(|cx| {
        cx.key_bindings()
            .borrow()
            .bindings_for_action(&Ping)
            .map(|binding| {
                (
                    binding.predicate().map(|predicate| predicate.to_string()),
                    binding
                        .keystrokes()
                        .iter()
                        .map(|key| key.key().to_owned())
                        .collect(),
                )
            })
            .collect()
    });
    // Both defaults map `ctrl-[` to `ctrl-ö`. Only the `Mapped` unbind also
    // maps to `ctrl-ö`, so only `Exact` keeps its live `Ping` binding.
    assert_eq!(
        live_pings,
        vec![(Some("Exact".to_string()), vec!["ö".to_string()])]
    );
}

#[gpui::test]
fn problems_name_the_section_the_keys_and_the_reason(cx: &mut TestAppContext) {
    let temp = TempDir::new();

    // A file that is not valid JSON reports a file-level problem.
    let not_json = temp.path().join("not_json.json");
    fs::write(&not_json, "not json").unwrap();
    assert_eq!(cx.update(|cx| load_user_keymap(cx, &not_json)), 0);
    let problems: KeymapProblems = cx.read(keymap_problems);
    assert!(
        problems.file.as_deref().is_some_and(|r| !r.is_empty()),
        "expected file-level problem for invalid JSON, got {problems:?}"
    );
    assert!(problems.entries.is_empty());

    // A file that is not a JSON array reports a file-level problem.
    let not_array = temp.path().join("not_array.json");
    fs::write(&not_array, r#"{"bindings": {}}"#).unwrap();
    assert_eq!(cx.update(|cx| load_user_keymap(cx, &not_array)), 0);
    let problems: KeymapProblems = cx.read(keymap_problems);
    assert!(
        problems
            .file
            .as_deref()
            .is_some_and(|r| r.contains("array")),
        "expected array problem, got {problems:?}"
    );
    assert!(problems.entries.is_empty());

    // Per-entry mistakes record the section number, keys (if any), and reason.
    let path = temp.path().join("keymap.json");
    fs::write(
        &path,
        r#"[
            "not an object",
            {"context": "Shell &&", "bindings": {"ctrl-z": "keymap_test::Pong"}},
            {
                "context": "Shell",
                "unknown_option": true,
                "unbind": {"ctrl-a": null},
                "bindings": {
                    "cmd-+-x": "keymap_test::Ping",
                    "ctrl-x": "keymap_test::Nope",
                    "ctrl-p": "keymap_test::Pong"
                }
            }
        ]"#,
    )
    .unwrap();
    assert_eq!(cx.update(|cx| load_user_keymap(cx, &path)), 1);

    let problems: KeymapProblems = cx.read(keymap_problems);
    assert_eq!(problems.file, None);
    assert_eq!(problems.entries.len(), 6, "got {:#?}", problems.entries);

    let find = |section: usize, keys: Option<&str>, needle: &str| {
        problems.entries.iter().any(|entry| {
            entry.section == section
                && entry.keys.as_deref() == keys
                && entry.reason.contains(needle)
        })
    };
    assert!(
        find(0, None, "not a JSON object"),
        "missing section 0 error in {:#?}",
        problems.entries
    );
    assert!(
        problems
            .entries
            .iter()
            .any(|entry| entry.section == 1 && entry.keys.is_none() && !entry.reason.is_empty()),
        "missing section 1 context error in {:#?}",
        problems.entries
    );
    assert!(
        find(2, None, "unknown_option"),
        "missing section 2 unknown key error in {:#?}",
        problems.entries
    );
    assert!(
        find(2, Some("ctrl-a"), "cannot unbind null"),
        "missing section 2 unbind null error in {:#?}",
        problems.entries
    );
    assert!(
        problems.entries.iter().any(|entry| {
            entry.section == 2
                && entry.keys.as_deref() == Some("cmd-+-x")
                && !entry.reason.is_empty()
        }),
        "missing section 2 bad keystroke error in {:#?}",
        problems.entries
    );
    assert!(
        find(2, Some("ctrl-x"), "Nope"),
        "missing section 2 unknown action error in {:#?}",
        problems.entries
    );
}

#[gpui::test]
fn a_right_file_clears_the_problems(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("keymap.json");

    fs::write(&path, r#"["not an object"]"#).unwrap();
    assert_eq!(cx.update(|cx| load_user_keymap(cx, &path)), 0);
    assert!(!cx.read(keymap_problems).entries.is_empty());

    fs::write(
        &path,
        r#"[{"context": "Shell", "bindings": {"ctrl-a": "keymap_test::Ping"}}]"#,
    )
    .unwrap();
    assert_eq!(cx.update(|cx| load_user_keymap(cx, &path)), 1);
    let problems: KeymapProblems = cx.read(keymap_problems);
    assert_eq!(problems.file, None);
    assert!(problems.entries.is_empty());

    fs::write(&path, "not json").unwrap();
    assert_eq!(cx.update(|cx| load_user_keymap(cx, &path)), 0);
    assert!(cx.read(keymap_problems).file.is_some());

    fs::remove_file(&path).unwrap();
    assert_eq!(cx.update(|cx| load_user_keymap(cx, &path)), 0);
    let problems: KeymapProblems = cx.read(keymap_problems);
    assert_eq!(problems.file, None);
    assert!(problems.entries.is_empty());
}
