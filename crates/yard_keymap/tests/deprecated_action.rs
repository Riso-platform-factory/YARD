use gpui::{InteractiveElement, IntoElement, Styled, TestAppContext};
use serde_json::Value;
use std::{
    cell::Cell,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_keymap::{
    BindingSource, BindingSpec, ChangeOutcome, ShortcutChange, change_shortcut, keymap_problems,
    load_user_keymap, register_bindings, shortcuts,
};

#[derive(Clone, PartialEq, Default, gpui::Action)]
#[action(namespace = deprecated_test, deprecated_aliases = ["deprecated_test::OldPing"])]
struct Ping;

#[derive(Clone, PartialEq, Default, gpui::Action)]
#[action(namespace = deprecated_test, deprecated_aliases = ["deprecated_test::OldPong"])]
struct Pong;

const PING: &str = "deprecated_test::Ping";
const OLD_PING: &str = "deprecated_test::OldPing";

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-keymap-deprecated-{label}-{}-{}-{nanos:x}",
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
        fs::remove_dir_all(&self.0).ok(); // best-effort test cleanup
    }
}

struct TestView {
    focus_handle: gpui::FocusHandle,
    pings: Rc<Cell<usize>>,
    pongs: Rc<Cell<usize>>,
}

impl gpui::Render for TestView {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let pings = self.pings.clone();
        let pongs = self.pongs.clone();
        gpui::div()
            .key_context("Shell")
            .track_focus(&self.focus_handle)
            .size_full()
            .on_action(move |_: &Ping, _, _| pings.set(pings.get() + 1))
            .on_action(move |_: &Pong, _, _| pongs.set(pongs.get() + 1))
    }
}

fn open_view(
    cx: &mut TestAppContext,
    pings: Rc<Cell<usize>>,
    pongs: Rc<Cell<usize>>,
) -> &mut gpui::VisualTestContext {
    let (view, visual) = cx.add_window_view(move |_, cx| TestView {
        focus_handle: cx.focus_handle(),
        pings,
        pongs,
    });
    let focus_handle = visual.update(|_, cx| view.read(cx).focus_handle.clone());
    visual.update(|window, cx| {
        window.focus(&focus_handle, cx);
        window.activate_window();
    });
    visual
}

#[gpui::test]
fn binding_via_old_action_name_invokes_canonical_handler(cx: &mut TestAppContext) {
    let temp = TempDir::new("bind");
    let path = temp.path().join("keymap.json");
    fs::write(
        &path,
        r#"[{"context": "Shell", "bindings": {"ctrl-alt-p": "deprecated_test::OldPing"}}]"#,
    )
    .unwrap();

    let pings = Rc::new(Cell::new(0));
    let pongs = Rc::new(Cell::new(0));
    let bound = cx.update(|cx| {
        register_bindings(cx, Vec::new());
        load_user_keymap(cx, &path)
    });
    assert_eq!(bound, 1);
    cx.read(|cx| assert!(keymap_problems(cx).entries.is_empty()));

    let visual = open_view(cx, pings.clone(), pongs);
    visual.simulate_keystrokes("ctrl-alt-p");
    assert_eq!(pings.get(), 1);
}

#[gpui::test]
fn unbind_via_old_action_name_removes_default_binding(cx: &mut TestAppContext) {
    let temp = TempDir::new("unbind");
    let path = temp.path().join("keymap.json");
    fs::write(
        &path,
        r#"[{"context": "Shell", "unbind": {"ctrl-alt-u": "deprecated_test::OldPong"}}]"#,
    )
    .unwrap();

    let pings = Rc::new(Cell::new(0));
    let pongs = Rc::new(Cell::new(0));
    let bound = cx.update(|cx| {
        register_bindings(
            cx,
            vec![BindingSpec::new(
                "ctrl-alt-u",
                Box::new(Pong),
                Some("Shell"),
                BindingSource::Shell,
            )],
        );
        load_user_keymap(cx, &path)
    });
    assert_eq!(bound, 1);
    cx.read(|cx| assert!(keymap_problems(cx).entries.is_empty()));

    let visual = open_view(cx, pings, pongs.clone());
    visual.simulate_keystrokes("ctrl-alt-u");
    assert_eq!(pongs.get(), 0);
}

#[gpui::test]
fn shortcuts_lists_only_canonical_name_and_change_writes_canonical_name(cx: &mut TestAppContext) {
    let temp = TempDir::new("shortcuts");
    let path = temp.path().join("keymap.json");
    fs::write(
        &path,
        r#"[{"context": "Shell", "bindings": {"ctrl-alt-p": "deprecated_test::OldPing"}}]"#,
    )
    .unwrap();

    cx.update(|cx| {
        register_bindings(cx, Vec::new());
        load_user_keymap(cx, &path);
    });

    let all = cx.read(shortcuts);
    assert!(
        all.iter().all(|s| s.action != OLD_PING),
        "deprecated alias leaked into shortcuts listing: {all:#?}"
    );
    let ping = all
        .iter()
        .find(|s| s.action == PING)
        .expect("canonical Ping missing from shortcuts listing");
    let old_binding = ping
        .bindings
        .iter()
        .find(|b| {
            b.keys == "ctrl-alt-p"
                && b.context.as_deref() == Some("Shell")
                && b.source == BindingSource::User
        })
        .cloned()
        .expect("binding loaded via old action name missing under canonical name");

    let outcome = cx.update(|cx| {
        change_shortcut(
            cx,
            &path,
            ShortcutChange::Set {
                action: PING.to_owned(),
                context: Some("Shell".to_owned()),
                keys: "ctrl-alt-k".to_owned(),
                replacing: Some(old_binding),
            },
        )
    });
    assert_eq!(outcome, Ok(ChangeOutcome::Written));

    let raw = fs::read_to_string(&path).unwrap();
    assert!(
        !raw.contains(OLD_PING),
        "old action name still present after changing shortcut:\n{raw}"
    );
    let json: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(
        json[0]["bindings"]["ctrl-alt-k"],
        Value::String(PING.to_owned())
    );
}
