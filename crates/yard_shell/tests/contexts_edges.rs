use gpui::{AppContext, TestAppContext};
use std::{cell::Cell, rc::Rc, sync::Mutex};
use yard_shell as shell;

yard_log_capture::install_before_main!();

static LOCK: Mutex<()> = Mutex::new(());

fn refuses(expected: &str, run: impl FnOnce()) {
    let lines = yard_log_capture::capture_logs(|trace| {
        run();
        trace
            .lines()
            .into_iter()
            .map(|l| {
                let mut s = format!("message={}", l.message);
                for (k, v) in l.fields {
                    use std::fmt::Write;
                    let _ = write!(s, " {k}={v}");
                }
                s
            })
            .collect::<Vec<_>>()
    });
    assert!(
        lines.iter().any(|line| line.contains(expected)),
        "{expected}: {lines:?}"
    );
    assert!(
        !lines.iter().any(|line| line.contains("requires a Count")),
        "{lines:?}"
    );
}

struct Count;
struct Other;

#[gpui::test]
fn requirements_use_ancestors_and_models_follow_view_lifetimes(cx: &mut TestAppContext) {
    let _lock = LOCK.lock().unwrap();
    let creates = Rc::new(Cell::new(0));
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        let ext = shell::Extension::new(cx, "edge").unwrap();
        for component in ["edge.giver", "edge.both", "edge.leaf"] {
            ext.register(cx, component, &["body"], |_, _, _, cx| {
                cx.new(|_| gpui::Empty).into()
            });
        }
        let calls = creates.clone();
        ext.provide::<Count>(cx, "edge.giver", move |_, cx| {
            calls.set(calls.get() + 1);
            cx.new(|_| Count)
        });
        ext.provide::<Other>(cx, "edge.giver", |_, cx| cx.new(|_| Other));
        ext.require_context::<Count>(cx, "edge.both");
        ext.provide::<Count>(cx, "edge.both", |_, cx| cx.new(|_| Count));
        ext.place_root(cx, "root", "yard.row");
        // Its own provider cannot satisfy its requirement.
        ext.place(cx, "refused", "edge.both", "root", "children");
        ext.place(cx, "giver", "edge.giver", "root", "children");
        ext.place(cx, "both", "edge.both", "giver", "body");
        ext.place(cx, "leaf", "edge.leaf", "both", "body");
        ext.place(cx, "outside", "edge.leaf", "root", "children");
        ext
    });
    let window = {
        let __yard_open =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), shell::new_shell));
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
    assert_eq!(creates.get(), 1);
    let (ancestor, inner, weak) = window
        .update(cx, |_, window, cx| {
            assert!(shell::context::<Count>(window, cx, "refused").is_none());
            let ancestor = shell::context::<Count>(window, cx, "both").unwrap();
            let inner = shell::context::<Count>(window, cx, "leaf").unwrap();
            assert!(shell::context::<Other>(window, cx, "leaf").is_some());
            assert_ne!(ancestor.entity_id(), inner.entity_id());
            (
                ancestor.entity_id(),
                inner.entity_id(),
                ancestor.downgrade(),
            )
        })
        .unwrap();
    window
        .update(cx, |_, window, cx| {
            ext.set_hidden(window, cx, "giver", true);
            ext.set_hidden(window, cx, "giver", false);
            ext.move_node(window, cx, "giver", "outside", "body", 0);
            assert_eq!(
                shell::context::<Count>(window, cx, "both")
                    .unwrap()
                    .entity_id(),
                ancestor
            );
            assert_eq!(
                shell::context::<Count>(window, cx, "leaf")
                    .unwrap()
                    .entity_id(),
                inner
            );
            // Moving both out would leave its own requirement unsatisfied.
            let before = shell::user_layer_len(window, cx);
            ext.move_node(window, cx, "both", "root", "children", 0);
            assert_eq!(shell::user_layer_len(window, cx), before);
        })
        .unwrap();
    window
        .update(cx, |_, window, cx| ext.reset_layout(window, cx))
        .unwrap();
    assert_eq!(creates.get(), 1);
    window
        .update(cx, |_, window, cx| ext.remove(window, cx, "giver"))
        .unwrap();
    cx.update(|_| {});
    assert!(weak.upgrade().is_none());
    window
        .update(cx, |_, window, cx| ext.reset_layout(window, cx))
        .unwrap();
    assert_eq!(creates.get(), 2);
    window
        .update(cx, |_, window, cx| {
            assert_ne!(
                shell::context::<Count>(window, cx, "both")
                    .unwrap()
                    .entity_id(),
                ancestor
            )
        })
        .unwrap();
}

#[gpui::test]
fn restore_skips_a_move_without_context_and_applies_the_next_operation(cx: &mut TestAppContext) {
    let _lock = LOCK.lock().unwrap();
    struct Saved(std::path::PathBuf);
    impl Drop for Saved {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let directory = Saved(std::env::temp_dir().join(format!(
        "yard-shell-contexts-edges-{}-{:x}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos()),
    )));
    std::fs::create_dir(&directory.0).unwrap();
    let file = directory.0.join("layout.json");
    std::fs::write(&file, r#"{"version":1,"operations":[{"op":"move","node":"leaf","parent":"root","slot":"children"},{"op":"hide","node":"sibling"}]}"#).unwrap();
    let (_ext, slot) = cx.update(|cx| {
        yard_ui::init(cx);
        shell::set_layout_file(cx, file.clone());
        let ext = shell::Extension::new(cx, "edge").unwrap();
        ext.provide::<Count>(cx, "edge.giver", |_, cx| cx.new(|_| Count));
        ext.require_context::<Count>(cx, "edge.leaf");
        for component in ["edge.giver", "edge.leaf"] {
            ext.register(cx, component, &["body"], |_, _, _, cx| {
                cx.new(|_| gpui::Empty).into()
            });
        }
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "giver", "edge.giver", "root", "children");
        ext.place(cx, "leaf", "edge.leaf", "giver", "body");
        ext.place(cx, "sibling", "edge.leaf", "giver", "body");
        let task = cx.open_window(gpui::WindowOptions::default(), shell::new_shell);
        let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
        let out = slot.clone();
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
        (ext, slot)
    });
    cx.run_until_parked();
    let window = slot
        .borrow_mut()
        .take()
        .expect("window open task completed")
        .unwrap();
    window
        .update(cx, |_, window, cx| {
            assert_eq!(shell::user_layer_len(window, cx), 1);
            assert!(shell::is_hidden(window, cx, "sibling"));
            let leaf = shell::context::<Count>(window, cx, "leaf").unwrap();
            let sibling = shell::context::<Count>(window, cx, "sibling").unwrap();
            assert_eq!(leaf.entity_id(), sibling.entity_id());
        })
        .unwrap();
}

#[gpui::test]
fn shell_refusals_precede_context_and_new_nodes_have_no_subtree(cx: &mut TestAppContext) {
    let _lock = LOCK.lock().unwrap();
    let ext = cx.update(|cx| {
        yard_ui::init(cx);
        let ext = shell::Extension::new(cx, "edge").unwrap();
        for component in ["edge.giver", "edge.leaf", "edge.plain"] {
            ext.register(cx, component, &["body"], |_, _, _, cx| {
                cx.new(|_| gpui::Empty).into()
            });
        }
        ext.provide::<Count>(cx, "edge.giver", |_, cx| cx.new(|_| Count));
        ext.require_context::<Count>(cx, "edge.leaf");
        ext.require_context::<Count>(cx, "edge.unregistered");
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "giver", "edge.giver", "root", "children");
        ext.place(cx, "branch", "edge.plain", "giver", "body");
        ext.place(cx, "leaf", "edge.leaf", "branch", "body");
        for component in ["edge.plain", "edge.leaf"] {
            refuses("the node ID is already in the tree", || {
                ext.place(cx, "branch", component, "root", "children")
            });
        }
        ext
    });
    let window = {
        let __yard_open =
            cx.update(|cx| cx.open_window(gpui::WindowOptions::default(), shell::new_shell));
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
    window
        .update(cx, |_, window, cx| {
            for component in ["edge.plain", "edge.leaf"] {
                refuses("the node ID is already in the tree", || {
                    ext.add(window, cx, "branch", component, "root", "children")
                });
            }
            refuses("component is not registered", || {
                ext.add(window, cx, "new", "edge.unregistered", "root", "children")
            });
            refuses("parent component does not declare slot", || {
                ext.add(window, cx, "new", "edge.leaf", "root", "missing")
            });
            refuses("parent component does not declare slot", || {
                ext.move_node(window, cx, "leaf", "root", "missing", 0)
            });
            assert_eq!(shell::user_layer_len(window, cx), 0);
        })
        .unwrap();
}
