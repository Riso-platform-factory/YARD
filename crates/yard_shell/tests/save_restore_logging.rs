#[path = "support/trace_text.rs"]
mod trace_text;

use gpui::{AppContext, IntoElement, ParentElement, Styled, TestAppContext, px};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    fs,
    path::PathBuf,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_log_capture::{Trace, TraceGroup};
use yard_shell as shell;

yard_log_capture::install_before_main!();

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-shell-save-restore-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn is_diag_target(target: &str) -> bool {
    target.starts_with("yard_shell")
        || target.starts_with("yard_paths")
        || target.starts_with("yard_migrate")
}

fn diag_records(trace: &Trace) -> Vec<(log::Level, String, String)> {
    trace
        .records()
        .into_iter()
        .filter(|record| is_diag_target(&record.target))
        .map(|record| (record.level, record.target, record.message))
        .collect()
}

fn assert_one_migration_warning(trace: &Trace, before: usize) {
    let warnings = diag_records(trace);
    let new = &warnings[before..];
    assert_eq!(
        new.len(),
        1,
        "expected exactly one WARN from yard_migrate and zero from yard_shell: {new:#?}"
    );
    assert_eq!(new[0].0, log::Level::Warn, "{new:#?}");
    assert!(
        new[0].1.starts_with("yard_migrate"),
        "expected WARN from yard_migrate, got: {new:#?}"
    );
    assert!(
        !new.iter()
            .any(|(_, target, _)| target.starts_with("yard_shell")),
        "unexpected duplicate WARN from yard_shell: {new:#?}"
    );
}

fn group_label(group: &TraceGroup) -> String {
    trace_text::group_label(group, trace_text::GroupFormat::NAME_PATHS)
}

fn collect_lines(trace: &Trace) -> Vec<String> {
    trace_text::collect_lines(
        trace,
        &trace_text::LineOptions {
            targets: &["yard_shell", "yard_layout", "yard_paths"],
            min_level: tracing::Level::DEBUG,
            group: trace_text::GroupFormat::NAME_PATHS,
            fields: trace_text::FieldFormat::KEEP_PATHS,
            message_quotes: trace_text::Quotes::Keep,
            records: None,
        },
    )
}

fn collect_stacks(trace: &Trace) -> Vec<Vec<String>> {
    let groups = trace.groups();
    let by_id: BTreeMap<u64, &TraceGroup> = groups.iter().map(|group| (group.id, group)).collect();
    groups
        .iter()
        .filter(|group| {
            group.target.starts_with("yard_shell") || group.target.starts_with("yard_paths")
        })
        .map(|group| {
            let mut stack = vec![group_label(group)];
            let mut parent = group.parent;
            while let Some(id) = parent {
                let Some(ancestor) = by_id.get(&id) else {
                    break;
                };
                stack.push(group_label(ancestor));
                parent = ancestor.parent;
            }
            stack.reverse();
            stack
        })
        .collect()
}

type Shown = Rc<RefCell<Vec<String>>>;
type CardViews = Rc<RefCell<BTreeMap<String, gpui::WeakEntity<Card>>>>;

struct Card {
    node: String,
    slots: shell::Slots,
    shown: Shown,
}

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let node = self.node.clone();
        let shown = self.shown.clone();
        gpui::div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                gpui::canvas(
                    move |_, _, _| shown.borrow_mut().push(node),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .children(
                self.slots
                    .views("body")
                    .into_iter()
                    .map(|view| gpui::div().flex_1().min_h_0().child(view)),
            )
    }
}

fn draw(window: gpui::WindowHandle<shell::Shell>, app: &mut TestAppContext, shown: &Shown) {
    shown.borrow_mut().clear();
    gpui::AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            let _ = window.draw(cx);
        })
        .unwrap();
}

fn settle(app: &TestAppContext) {
    app.run_until_parked();
    app.executor().advance_clock(Duration::from_millis(150));
    app.run_until_parked();
}

fn setup_default(
    app: &mut TestAppContext,
) -> (shell::Extension, shell::Extension, Shown, CardViews) {
    let shown = Shown::default();
    let views = Rc::new(RefCell::new(BTreeMap::new()));
    let (host, guest) = app.update(|cx| {
        yard_ui::init(cx);
        let host = shell::Extension::new(cx, "tour").unwrap();
        let guest = shell::Extension::new(cx, "guest").unwrap();
        let shown = shown.clone();
        let views = views.clone();
        host.register(cx, "tour.card", &["body"], move |node, slots, _, cx| {
            let card = cx.new(|_| Card {
                node: node.to_string(),
                slots,
                shown: shown.clone(),
            });
            views
                .borrow_mut()
                .insert(node.to_string(), card.downgrade());
            card.into()
        });
        host.register(cx, "tour.leaf", &[], |_, _, _, cx| {
            cx.new(|_| gpui::Empty).into()
        });
        host.place_root(cx, "root", "yard.row");
        host.place(cx, "a", "tour.card", "root", "children");
        host.place(cx, "inner", "tour.card", "a", "body");
        host.place(cx, "b", "tour.card", "root", "children");
        host.place(cx, "c", "tour.card", "root", "children");
        host.place(cx, "d", "tour.card", "root", "children");
        // Init-time visibility is part of the default layout, not saved before window-open.
        host.hide_at_start(cx, "d");
        (host, guest)
    });
    (host, guest, shown, views)
}

fn open_and_draw(app: &mut TestAppContext, shown: &Shown) -> gpui::WindowHandle<shell::Shell> {
    let window = {
        let __yard_open =
            app.update(|cx| cx.open_window(gpui::WindowOptions::default(), shell::new_shell));
        let __yard_slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let __yard_out = __yard_slot.clone();
        app.update(|__yard_cx| {
            __yard_cx
                .spawn(async move |_| {
                    *__yard_out.borrow_mut() = Some(__yard_open.await);
                })
                .detach();
        });
        app.run_until_parked();
        __yard_slot
            .borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    app.simulate_window_resize(window.into(), gpui::size(px(900.), px(600.)));
    window.update(app, |_, window, _| window.refresh()).unwrap();
    draw(window, app, shown);
    window
}

#[gpui::test]
fn save_and_restore_cover_every_contract_row(cx: &mut TestAppContext) {
    let temp = TempDir::new();

    yard_log_capture::capture_logs(|trace| {
        // 1. Without set_layout_file, nothing is saved or restored.
        {
            let mut app = cx.new_app();
            let (host, _, shown, _) = setup_default(&mut app);
            let window = open_and_draw(&mut app, &shown);
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| {
                    host.add(window, cx, "unsaved", "tour.card", "root", "children");
                    host.reset_layout(window, cx);
                })
                .unwrap();
            settle(&app);
            assert!(
                !collect_stacks(trace)
                    .iter()
                    .flatten()
                    .any(|span| span.starts_with("layout-save")
                        || span.starts_with("layout-restore"))
            );
        }

        // 2. Missing file on startup, then saving every operation kind and reset.
        let layout_path = temp.path().join("data/layout.json");
        {
            let mut app = cx.new_app();
            app.update(|cx| shell::set_layout_file(cx, layout_path.clone()));
            assert!(
                collect_lines(trace)
                    .contains(&"none: DEBUG message=layout file set path=layout.json".to_string())
            );
            let (host, guest, shown, _) = setup_default(&mut app);
            assert!(
                !layout_path.exists(),
                "init-time operations before new_shell must not write layout.json"
            );
            let before_open = collect_lines(trace).len();
            let window = open_and_draw(&mut app, &shown);
            assert!(!layout_path.exists());
            assert!(collect_lines(trace)[before_open..].contains(
                &"layout-restore file=layout.json: DEBUG message=no saved layout".to_string()
            ));
            assert_eq!(*shown.borrow(), ["a", "inner", "b", "c"]);

            let any_window = gpui::AnyWindowHandle::from(window);
            any_window
                .update(&mut app, |_, window, cx| {
                    host.add(window, cx, "extra", "tour.card", "root", "children");
                    host.add(window, cx, "nested", "tour.card", "extra", "body");
                    guest.remove(window, cx, "b");
                    guest.move_node(window, cx, "c", "root", "children", 0);
                    guest.set_hidden(window, cx, "a", true);
                    guest.set_hidden(window, cx, "d", false);
                })
                .unwrap();
            draw(window, &mut app, &shown);
            assert_eq!(*shown.borrow(), ["c", "d", "extra", "nested"]);
            settle(&app);

            let saved_text = fs::read_to_string(&layout_path).unwrap();
            let decoded = yard_layout::decode(&saved_text).unwrap();
            assert_eq!(decoded.len(), 6);
            assert!(saved_text.contains(r#""version": 1"#));
            for op_name in ["add", "remove", "move", "hide", "show"] {
                assert!(
                    saved_text.contains(&format!(r#""op": "{op_name}""#)),
                    "missing {op_name} in {saved_text}"
                );
            }

            assert!(collect_stacks(trace).iter().any(|stack| {
                stack
                    == &[
                        "layout-save operations=6".to_string(),
                        "file-write path=layout.json".to_string(),
                    ]
            }));
            assert!(
                collect_lines(trace)
                    .contains(&"layout-save operations=6: DEBUG message=saved".to_string())
            );
        }

        // 3. Restoring every operation kind creates views for restored nodes without saving.
        {
            let mut app = cx.new_app();
            app.update(|cx| shell::set_layout_file(cx, layout_path.clone()));
            let (host, _, shown, views) = setup_default(&mut app);
            let stacks_before = collect_stacks(trace).len();
            let lines_before = collect_lines(trace).len();
            let window = open_and_draw(&mut app, &shown);

            assert_eq!(
                gpui::AnyWindowHandle::from(window)
                    .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
                    .unwrap(),
                6
            );
            assert_eq!(*shown.borrow(), ["c", "d", "extra", "nested"]);
            for present in ["a", "inner", "c", "d", "extra", "nested"] {
                assert!(
                    views
                        .borrow()
                        .get(present)
                        .and_then(|v| v.upgrade())
                        .is_some(),
                    "restored node {present} must have a view"
                );
            }
            assert!(
                !views.borrow().contains_key("b"),
                "removed node b must have no view"
            );

            assert!(
                !collect_stacks(trace)[stacks_before..]
                    .iter()
                    .flatten()
                    .any(|span| span.starts_with("layout-save")),
                "restoring must not save"
            );
            assert!(collect_lines(trace)[lines_before..].contains(
                &"layout-restore file=layout.json: DEBUG message=restored applied=6 kept=0 skipped=0"
                    .to_string()
            ));

            // Resetting saves an empty user layer; a second reset drops nothing and does not save.
            let stacks_before_reset = collect_stacks(trace).len();
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| {
                    host.reset_layout(window, cx);
                })
                .unwrap();
            draw(window, &mut app, &shown);
            assert_eq!(*shown.borrow(), ["a", "inner", "b", "c"]);
            settle(&app);
            let after_reset = fs::read_to_string(&layout_path).unwrap();
            assert_eq!(yard_layout::decode(&after_reset), Ok(Vec::new()));
            assert!(
                collect_stacks(trace)[stacks_before_reset..]
                    .iter()
                    .any(|stack| {
                        stack
                            == &[
                                "layout-save operations=0".to_string(),
                                "file-write path=layout.json".to_string(),
                            ]
                    })
            );

            let (stacks_before_empty_reset, lines_before_empty_reset) =
                (collect_stacks(trace).len(), collect_lines(trace).len());
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| {
                    host.reset_layout(window, cx);
                })
                .unwrap();
            settle(&app);
            assert!(
                !collect_stacks(trace)[stacks_before_empty_reset..]
                    .iter()
                    .flatten()
                    .any(|span| span.starts_with("layout-save")),
                "empty reset must not save"
            );
            assert!(
                collect_lines(trace)[lines_before_empty_reset..]
                    .iter()
                    .any(|line| {
                        line == "layout-reset extension=tour: DEBUG message=nothing to reset"
                    }),
                "empty reset must log nothing to reset"
            );
        }

        // 4. Skipping every shell and model refusal while applying the rest; next op rewrites.
        let mixed_json = r#"{
  "version": 1,
  "operations": [
    {"op": "add", "node": "bad_ns", "component": "tour.card", "extension": "guest", "parent": "root", "slot": "children"},
    {"op": "add", "node": "bad_comp", "component": "tour.missing", "extension": "tour", "parent": "root", "slot": "children"},
    {"op": "add", "node": "bad_slot", "component": "tour.card", "extension": "tour", "parent": "a", "slot": "undeclared"},
    {"op": "move", "node": "b", "parent": "a", "slot": "undeclared", "index": 0},
    {"op": "add", "node": "a", "component": "tour.card", "extension": "tour", "parent": "root", "slot": "children"},
    {"op": "add", "node": "orphan", "component": "tour.card", "extension": "tour", "parent": "gone", "slot": "children"},
    {"op": "remove", "node": "gone"},
    {"op": "remove", "node": "root"},
    {"op": "move", "node": "gone", "parent": "root", "slot": "children", "index": 0},
    {"op": "move", "node": "b", "parent": "gone", "slot": "children", "index": 0},
    {"op": "move", "node": "root", "parent": "a", "slot": "body", "index": 0},
    {"op": "move", "node": "a", "parent": "inner", "slot": "body", "index": 0},
    {"op": "hide", "node": "gone"},
    {"op": "show", "node": "root"},
    {"op": "add", "node": "kept_card", "component": "tour.card", "extension": "tour", "parent": "root", "slot": "children"},
    {"op": "show", "node": "d"}
  ]
}"#;
        fs::write(&layout_path, mixed_json).unwrap();
        {
            let mut app = cx.new_app();
            app.update(|cx| shell::set_layout_file(cx, layout_path.clone()));
            let (_, guest, shown, views) = setup_default(&mut app);
            let lines_before = collect_lines(trace).len();
            let window = open_and_draw(&mut app, &shown);

            assert_eq!(
                gpui::AnyWindowHandle::from(window)
                    .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
                    .unwrap(),
                2
            );
            assert_eq!(*shown.borrow(), ["a", "inner", "b", "c", "d", "kept_card"]);
            assert!(
                views
                    .borrow()
                    .get("kept_card")
                    .and_then(|v| v.upgrade())
                    .is_some()
            );
            assert_eq!(
                fs::read_to_string(&layout_path).unwrap(),
                mixed_json,
                "restore leaves skipped operations untouched on disk until the next save"
            );

            let restore_lines = collect_lines(trace)[lines_before..].to_vec();
            for (op, node, reason) in [
                (
                    "add",
                    "bad_ns",
                    "component is not in the extension's namespace",
                ),
                ("add", "bad_comp", "component is not registered"),
                ("add", "bad_slot", "parent component does not declare slot"),
                ("move", "b", "parent component does not declare slot"),
                ("add", "a", "the node ID is already in the tree"),
                ("add", "orphan", "the parent is not in the tree"),
                ("remove", "gone", "the node is not in the tree"),
                ("remove", "root", "the root cannot be removed"),
                ("move", "gone", "the node is not in the tree"),
                ("move", "b", "the parent is not in the tree"),
                ("move", "root", "the root cannot be moved"),
                (
                    "move",
                    "a",
                    "moving a node into itself or its subtree would make a cycle",
                ),
                ("hide", "gone", "the node is not in the tree"),
                ("show", "root", "the root cannot be hidden or shown"),
            ] {
                let expected = format!(
                    "layout-restore file=layout.json: INFO message=skipped node={node} op={op} reason={reason}"
                );
                assert!(
                    restore_lines.contains(&expected),
                    "missing {expected} in {restore_lines:#?}"
                );
            }
            assert!(
                restore_lines.contains(
                    &"layout-restore file=layout.json: DEBUG message=restored applied=2 kept=0 skipped=14"
                        .to_string()
                )
            );

            // Next recorded operation rewrites the file without any skipped operation.
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| {
                    guest.set_hidden(window, cx, "b", true)
                })
                .unwrap();
            draw(window, &mut app, &shown);
            settle(&app);
            let rewritten = fs::read_to_string(&layout_path).unwrap();
            let decoded = yard_layout::decode(&rewritten).unwrap();
            assert_eq!(decoded.len(), 3);
            assert!(!rewritten.contains("bad_ns"));
            assert!(!rewritten.contains("orphan"));
        }

        // 5. Invalid, wrong-version, and unreadable files warn and stay untouched.
        for bad_contents in [
            "not json",
            r#"{"version": 2, "operations": []}"#,
            r#"{"version": 1, "operations": [{"op": "unknown", "node": "a"}]}"#,
        ] {
            fs::write(&layout_path, bad_contents).unwrap();
            let warnings_before = diag_records(trace).len();
            let mut app = cx.new_app();
            app.update(|cx| shell::set_layout_file(cx, layout_path.clone()));
            let (_, _, shown, _) = setup_default(&mut app);
            let window = open_and_draw(&mut app, &shown);
            assert_eq!(
                gpui::AnyWindowHandle::from(window)
                    .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
                    .unwrap(),
                0
            );
            assert_eq!(*shown.borrow(), ["a", "inner", "b", "c"]);
            if bad_contents.contains("\"version\": 2") {
                assert_eq!(fs::read_to_string(&layout_path).unwrap(), bad_contents);
            } else {
                assert!(!layout_path.exists());
                assert_eq!(
                    fs::read_to_string(layout_path.with_file_name("layout.json.corrupt.bak"))
                        .unwrap(),
                    bad_contents
                );
            }
            assert_one_migration_warning(trace, warnings_before);
        }

        // Unreadable path (a directory where layout.json is expected) warns once on restore via
        // yard_migrate and skips saving on subsequent mutations while updating in-memory layout.
        let dir_path = temp.path().join("as_directory");
        fs::create_dir_all(&dir_path).unwrap();
        let warnings_before = diag_records(trace).len();
        {
            let mut app = cx.new_app();
            app.update(|cx| shell::set_layout_file(cx, dir_path.clone()));
            let (_, guest, shown, _) = setup_default(&mut app);
            let window = open_and_draw(&mut app, &shown);
            assert_eq!(*shown.borrow(), ["a", "inner", "b", "c"]);
            assert!(dir_path.is_dir());
            assert_one_migration_warning(trace, warnings_before);
            // Protected unreadable path skips the write, while the layout in memory still updates.
            let warnings_after_restore = diag_records(trace).len();
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| {
                    guest.set_hidden(window, cx, "b", true)
                })
                .unwrap();
            draw(window, &mut app, &shown);
            settle(&app);
            assert_eq!(*shown.borrow(), ["a", "inner", "c"]);
            assert_eq!(diag_records(trace).len(), warnings_after_restore);
        }

        // Writable load whose subsequent write actually fails (a directory appears at the path
        // after startup): write_atomic emits its write-failure WARN, while memory still updates.
        let blocked_path = temp.path().join("blocked_after_load/layout.json");
        let warnings_before = diag_records(trace).len();
        {
            let mut app = cx.new_app();
            app.update(|cx| shell::set_layout_file(cx, blocked_path.clone()));
            let (_, guest, shown, _) = setup_default(&mut app);
            let window = open_and_draw(&mut app, &shown);
            assert_eq!(*shown.borrow(), ["a", "inner", "b", "c"]);
            assert_eq!(
                diag_records(trace).len(),
                warnings_before,
                "missing layout file is writable and must not warn on restore"
            );

            fs::create_dir_all(&blocked_path).unwrap();
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| {
                    guest.set_hidden(window, cx, "b", true)
                })
                .unwrap();
            draw(window, &mut app, &shown);
            settle(&app);
            assert_eq!(*shown.borrow(), ["a", "inner", "c"]);
            assert!(blocked_path.is_dir());

            let warnings = diag_records(trace);
            let new = &warnings[warnings_before..];
            assert_eq!(
                new.len(),
                1,
                "expected one write-failure WARN from write_atomic: {new:#?}"
            );
            assert_eq!(new[0].0, log::Level::Warn, "{new:#?}");
            assert!(
                new[0].1.starts_with("yard_paths"),
                "expected write-failure WARN from yard_paths::write_atomic, got: {new:#?}"
            );
            assert!(
                new[0].2.starts_with("could not write "),
                "expected write-failure diagnostic message, got: {new:#?}"
            );
        }
    });
}
