use gpui::{
    AnyWindowHandle, AppContext as _, InteractiveElement as _, IntoElement, ParentElement, Styled,
    TestAppContext, VisualTestContext, WindowHandle, WindowOptions, px, size,
};
use serde_json::json;
use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};
use yard_layout::{Operation, decode};
use yard_shell::{self as shell, Shell};
use yard_test::{Trace, TraceGroup, capture_trace};

yard_test::install_before_main!();

type ShownNodes = Rc<RefCell<Vec<String>>>;
type LayoutFileResolver = Box<dyn Fn(&str) -> PathBuf>;

struct Card {
    node: String,
    slots: shell::Slots,
    shown: ShownNodes,
}

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let node = self.node.clone();
        let shown = self.shown.clone();
        let id = self.node.clone();
        gpui::div()
            .size_full()
            .flex()
            .flex_col()
            .debug_selector(move || format!("CARD-{id}"))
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

fn setup_extension(app: &mut TestAppContext) -> (shell::Extension, ShownNodes) {
    let shown = ShownNodes::default();
    let host = app.update(|cx| {
        yard_ui::init(cx);
        let host = shell::Extension::new(cx, "tour").unwrap();
        let shown = shown.clone();
        host.register(cx, "tour.card", &["body"], move |node, slots, _, cx| {
            cx.new(|_| Card {
                node: node.to_string(),
                slots,
                shown: shown.clone(),
            })
            .into()
        });
        host
    });
    (host, shown)
}

fn place_basic_cards(app: &mut TestAppContext, host: &shell::Extension, names: &[&str]) {
    app.update(|cx| {
        host.place_root(cx, "root", "yard.row");
        for name in names {
            host.place(cx, name, "tour.card", "root", "children");
        }
    });
}

fn open_and_draw(app: &mut TestAppContext, shown: &ShownNodes) -> WindowHandle<Shell> {
    let window = {
        let open = app.update(|cx| cx.open_window(WindowOptions::default(), shell::new_shell));
        let slot = Rc::new(RefCell::new(None));
        let out = slot.clone();
        app.update(|cx| {
            cx.spawn(async move |_| {
                *out.borrow_mut() = Some(open.await);
            })
            .detach();
        });
        app.run_until_parked();
        slot.borrow_mut()
            .take()
            .expect("window open task completed")
            .unwrap()
    };
    app.simulate_window_resize(window.into(), size(px(1200.), px(800.)));
    draw(window, app, shown);
    window
}

fn draw(window: WindowHandle<Shell>, app: &mut TestAppContext, shown: &ShownNodes) {
    shown.borrow_mut().clear();
    AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            window.refresh();
            let _ = window.draw(cx);
        })
        .unwrap();
}

fn settle(app: &TestAppContext, duration: Duration) {
    app.run_until_parked();
    app.executor().advance_clock(duration);
    app.run_until_parked();
}

fn saved_ops(path: &Path) -> Vec<Operation> {
    let text = fs::read_to_string(path).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
    decode(&text).unwrap_or_else(|err| panic!("{}: {err}\n{text}", path.display()))
}

fn write_ops(path: &Path, ops: &[Operation]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, yard_layout::encode(ops)).unwrap();
}

fn is_hide(op: &Operation, node: &str) -> bool {
    matches!(op, Operation::SetHidden { node: id, hidden: true } if id.as_str() == node)
}

fn is_show(op: &Operation, node: &str) -> bool {
    matches!(op, Operation::SetHidden { node: id, hidden: false } if id.as_str() == node)
}

fn groups_named(trace: &Trace, name: &str) -> Vec<TraceGroup> {
    trace
        .groups()
        .into_iter()
        .filter(|group| group.name == name)
        .collect()
}

fn layout_file_resolver(dir: &Path) -> LayoutFileResolver {
    let layouts = dir.join("layouts");
    Box::new(move |name| layouts.join(format!("{name}.json")))
}

fn set_layout_files(app: &mut TestAppContext, data_dir: &Path) -> (PathBuf, PathBuf) {
    let default_path = data_dir.join("layout.json");
    let resolver = layout_file_resolver(data_dir);
    let alt_path = resolver("tour.alt");
    app.update(|cx| {
        shell::set_layout_file(cx, default_path.clone());
        shell::set_named_layout_files(cx, move |name| resolver(name));
    });
    (default_path, alt_path)
}

fn show_layout(
    window: WindowHandle<Shell>,
    app: &mut TestAppContext,
    host: &shell::Extension,
    name: &str,
) {
    AnyWindowHandle::from(window)
        .update(app, |_, window, cx| host.show_layout(window, cx, name))
        .unwrap();
}

fn reset_layout(window: WindowHandle<Shell>, app: &mut TestAppContext, host: &shell::Extension) {
    AnyWindowHandle::from(window)
        .update(app, |_, window, cx| host.reset_layout(window, cx))
        .unwrap();
}

fn click_toggle_plus(visual: &mut VisualTestContext) {
    let bounds = visual
        .debug_bounds("ICON-Plus")
        .expect("the alone toggle button is drawn");
    visual.simulate_click(
        gpui::point(bounds.left() + px(8.), bounds.top() + px(8.)),
        gpui::Modifiers::default(),
    );
}

#[gpui::test]
fn twenty_operations_write_the_layout_once(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let layout_path = dir.path().join("data").join("layout.json");

    capture_trace(|trace| {
        let mut app = cx.new_app();
        app.update(|cx| shell::set_layout_file(cx, layout_path.clone()));
        let (host, shown) = setup_extension(&mut app);
        app.update(|cx| {
            host.place_root(cx, "root", "yard.row");
            host.place(cx, "batch", "yard.tabs", "root", "children");
            for i in 0..20 {
                host.place(cx, &format!("c{i}"), "tour.card", "batch", "children");
            }
            host.place(cx, "side", "yard.column", "root", "children");
            for i in 0..6 {
                host.place(cx, &format!("s{i}"), "tour.card", "side", "children");
            }
            host.hide_at_start(cx, "s5");
            host.place_with_props(
                cx,
                "toggle_s5",
                "yard.toggle",
                "root",
                "children",
                json!({"node": "s5", "icon": "plus", "alone": true}),
            );
        });
        let window = open_and_draw(&mut app, &shown);
        let mut visual = VisualTestContext::from_window(window.into(), &app);

        // 20 layout operations plus an `alone` toggle hiding 5 siblings and showing `s5`.
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                for i in 0..20 {
                    host.set_hidden(window, cx, &format!("c{i}"), true);
                }
            })
            .unwrap();
        click_toggle_plus(&mut visual);
        assert_eq!(
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
                .unwrap(),
            26
        );

        // Before 100 ms passes, nothing is written.
        settle(&app, Duration::from_millis(99));
        assert!(
            !layout_path.exists(),
            "layout.json must not be written before the 100 ms pause completes"
        );
        assert!(
            groups_named(trace, "layout-save").is_empty(),
            "no layout-save span before 100 ms"
        );
        assert!(
            groups_named(trace, "file-write").is_empty(),
            "no file-write span before 100 ms"
        );

        // After advancing past 100 ms, exactly one layout-save wrapping one file-write runs.
        settle(&app, Duration::from_millis(2));
        let ops = saved_ops(&layout_path);
        assert_eq!(ops.len(), 26, "{ops:?}");
        for i in 0..20 {
            let name = format!("c{i}");
            assert!(
                ops.iter().any(|op| is_hide(op, &name)),
                "missing hide {name}"
            );
        }
        for i in 0..5 {
            let name = format!("s{i}");
            assert!(
                ops.iter().any(|op| is_hide(op, &name)),
                "missing hide {name}"
            );
        }
        assert!(ops.iter().any(|op| is_show(op, "s5")), "missing show s5");

        let saves = groups_named(trace, "layout-save");
        let writes = groups_named(trace, "file-write");
        assert_eq!(saves.len(), 1, "expected one layout-save, got {saves:#?}");
        assert_eq!(writes.len(), 1, "expected one file-write, got {writes:#?}");
        assert_eq!(
            saves[0].fields.get("operations").map(String::as_str),
            Some("26"),
            "{saves:#?}"
        );
        assert_eq!(
            writes[0].parent,
            Some(saves[0].id),
            "file-write must run inside layout-save: {saves:#?} / {writes:#?}"
        );
        assert!(
            writes[0]
                .fields
                .get("path")
                .is_some_and(|path| path.ends_with("layout.json")),
            "{writes:#?}"
        );
        assert!(
            trace
                .lines_in(&saves[0])
                .iter()
                .any(|line| line.level == tracing::Level::DEBUG && line.message == "saved"),
            "missing DEBUG saved line inside layout-save: {:#?}",
            trace.lines_in(&saves[0])
        );
    });
}

#[gpui::test]
fn continuous_changes_are_written_by_the_two_second_cap(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let layout_path = dir.path().join("data").join("layout.json");

    capture_trace(|trace| {
        let mut app = cx.new_app();
        app.update(|cx| shell::set_layout_file(cx, layout_path.clone()));
        let (host, shown) = setup_extension(&mut app);
        place_basic_cards(&mut app, &host, &["a"]);
        let window = open_and_draw(&mut app, &shown);

        // Changes every 50 ms extend the 100 ms sliding debounce and must not write before 2 s.
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                host.set_props(window, cx, "a", json!({"step": 0}));
            })
            .unwrap();
        app.run_until_parked();
        for step in 1..40 {
            settle(&app, Duration::from_millis(50));
            assert!(
                !layout_path.exists(),
                "continuous 50 ms edits must stay debounced before 2 s (step {step})"
            );
            assert!(
                groups_named(trace, "layout-save").is_empty(),
                "layout-save ran before the 2 s cap at step {step}"
            );
            AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| {
                    host.set_props(window, cx, "a", json!({"step": step}));
                })
                .unwrap();
            app.run_until_parked();
        }

        // At 2 s the cap forces a write even while edits continue.
        settle(&app, Duration::from_millis(50));
        assert!(
            layout_path.exists(),
            "continuous changes must be written when the 2 s cap expires"
        );
        assert_eq!(groups_named(trace, "layout-save").len(), 1);
        let at_cap = fs::read_to_string(&layout_path).unwrap();
        assert!(
            at_cap.contains(r#""step": 39"#),
            "expected cap write to include step 39: {at_cap}"
        );

        // Keep editing past the cap, then pause so the trailing edit flushes too.
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                host.set_props(window, cx, "a", json!({"step": 40}));
            })
            .unwrap();
        settle(&app, Duration::from_millis(50));
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                host.set_props(window, cx, "a", json!({"step": 41}));
            })
            .unwrap();
        settle(&app, Duration::from_millis(150));
        let final_text = fs::read_to_string(&layout_path).unwrap();
        assert!(
            final_text.contains(r#""step": 41"#),
            "expected final write to include step 41: {final_text}"
        );
    });
}

#[gpui::test]
fn a_held_layout_write_does_not_block_the_ui(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let layout_path = dir.path().join("data").join("layout.json");

    let mut app = cx.new_app();
    app.update(|cx| shell::set_layout_file(cx, layout_path.clone()));
    let (host, shown) = setup_extension(&mut app);
    place_basic_cards(&mut app, &host, &["a", "b", "c"]);
    let window = open_and_draw(&mut app, &shown);

    let gate = app
        .update(shell::hold_save_writes)
        .expect("save write gate in test");

    // Start the first write and confirm it is parked on the gate.
    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            host.set_hidden(window, cx, "a", true);
        })
        .unwrap();
    settle(&app, Duration::from_millis(100));
    assert!(
        !layout_path.exists(),
        "held layout write must wait for SaveWriteGate"
    );

    // While the write is held, the UI continues handling operations and drawing.
    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            host.set_hidden(window, cx, "b", true);
            host.set_props(window, cx, "c", json!({"during_hold": true}));
        })
        .unwrap();
    draw(window, &mut app, &shown);
    assert_eq!(*shown.borrow(), ["c"]);
    settle(&app, Duration::from_millis(150));
    assert!(
        !layout_path.exists(),
        "subsequent layout write must remain held until the gate is released"
    );

    // Releasing the gate lets the newest state reach disk.
    app.update(|cx| gate.release(cx));
    settle(&app, Duration::from_millis(150));
    let ops = saved_ops(&layout_path);
    assert!(ops.iter().any(|op| is_hide(op, "a")), "{ops:?}");
    assert!(ops.iter().any(|op| is_hide(op, "b")), "{ops:?}");
    assert!(
        ops.iter().any(|op| matches!(
            op,
            Operation::SetProps { node, props }
                if node.as_str() == "c" && props.get("during_hold") == Some(&json!(true))
        )),
        "{ops:?}"
    );
}

#[gpui::test]
fn switching_named_layouts_keeps_pending_changes_for_both_files(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let mut app = cx.new_app();
    let (default_path, alt_path) = set_layout_files(&mut app, &dir.path().join("data"));
    let (host, shown) = setup_extension(&mut app);
    app.update(|cx| {
        host.place_root(cx, "root", "yard.row");
        for name in ["a", "b", "c"] {
            host.place(cx, name, "tour.card", "root", "children");
        }
        host.named_layout(cx, "tour.alt", |_| {});
    });
    let window = open_and_draw(&mut app, &shown);

    // Edit default, switch to tour.alt before the timer fires, then edit tour.alt.
    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            host.set_hidden(window, cx, "a", true);
        })
        .unwrap();
    assert!(!default_path.exists());
    show_layout(window, &mut app, &host, "tour.alt");
    draw(window, &mut app, &shown);
    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            host.set_hidden(window, cx, "b", true);
        })
        .unwrap();
    assert!(!default_path.exists());
    assert!(!alt_path.exists());

    settle(&app, Duration::from_millis(150));
    let default_ops = saved_ops(&default_path);
    let alt_ops = saved_ops(&alt_path);
    assert_eq!(
        default_ops.len(),
        1,
        "default got wrong ops: {default_ops:?}"
    );
    assert!(is_hide(&default_ops[0], "a"), "{default_ops:?}");
    assert_eq!(alt_ops.len(), 1, "alt got wrong ops: {alt_ops:?}");
    assert!(is_hide(&alt_ops[0], "b"), "{alt_ops:?}");
}

#[gpui::test]
fn switching_back_before_the_write_restores_the_pending_layout(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let mut app = cx.new_app();
    let (default_path, _) = set_layout_files(&mut app, &dir.path().join("data"));
    let c_id = yard_layout::NodeId::parse("c").unwrap();
    write_ops(
        &default_path,
        &[Operation::SetHidden {
            node: c_id,
            hidden: true,
        }],
    );

    let (host, shown) = setup_extension(&mut app);
    app.update(|cx| {
        host.place_root(cx, "root", "yard.row");
        for name in ["a", "b", "c"] {
            host.place(cx, name, "tour.card", "root", "children");
        }
        host.named_layout(cx, "tour.alt", |_| {});
    });
    let window = open_and_draw(&mut app, &shown);
    assert_eq!(*shown.borrow(), ["a", "b"]);

    let gate = app
        .update(shell::hold_save_writes)
        .expect("save write gate in test");
    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            host.set_hidden(window, cx, "a", true);
        })
        .unwrap();
    settle(&app, Duration::from_millis(100));
    // Disk still holds only the older layout while the new write is held.
    let stale_ops = saved_ops(&default_path);
    assert_eq!(stale_ops.len(), 1, "{stale_ops:?}");
    assert!(is_hide(&stale_ops[0], "c"), "{stale_ops:?}");

    show_layout(window, &mut app, &host, "tour.alt");
    draw(window, &mut app, &shown);
    assert_eq!(*shown.borrow(), ["a", "b", "c"]);

    show_layout(window, &mut app, &host, "yard.default");
    draw(window, &mut app, &shown);
    assert_eq!(
        *shown.borrow(),
        ["b"],
        "switching back while write is held must restore pending changes, not stale disk"
    );
    assert_eq!(
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
            .unwrap(),
        2
    );

    app.update(|cx| gate.release(cx));
    settle(&app, Duration::from_millis(150));
    let final_ops = saved_ops(&default_path);
    assert_eq!(final_ops.len(), 2, "{final_ops:?}");
    assert!(final_ops.iter().any(|op| is_hide(op, "c")), "{final_ops:?}");
    assert!(final_ops.iter().any(|op| is_hide(op, "a")), "{final_ops:?}");
}

#[gpui::test]
fn reset_while_a_save_is_pending_writes_the_reset_layout(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let layout_path = dir.path().join("data").join("layout.json");
    let mut app = cx.new_app();
    app.update(|cx| shell::set_layout_file(cx, layout_path.clone()));
    let (host, shown) = setup_extension(&mut app);
    place_basic_cards(&mut app, &host, &["a", "b", "c"]);
    let window = open_and_draw(&mut app, &shown);

    // Persist an initial change so disk is non-empty.
    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            host.set_hidden(window, cx, "a", true);
        })
        .unwrap();
    settle(&app, Duration::from_millis(150));
    assert_eq!(saved_ops(&layout_path).len(), 1);

    // Queue another change and reset before the 100 ms debounce fires.
    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            host.set_hidden(window, cx, "b", true);
        })
        .unwrap();
    reset_layout(window, &mut app, &host);
    draw(window, &mut app, &shown);
    assert_eq!(*shown.borrow(), ["a", "b", "c"]);
    assert_eq!(
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
            .unwrap(),
        0
    );

    settle(&app, Duration::from_millis(150));
    let ops = saved_ops(&layout_path);
    assert!(
        ops.is_empty(),
        "reset while a save is pending must persist the empty reset layout: {ops:?}"
    );
}

#[gpui::test]
fn quit_flushes_a_pending_layout_save(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let layout_path = dir.path().join("data").join("layout.json");
    let mut app = cx.new_app();
    app.update(|cx| {
        yard_ui::init(cx);
        shell::bind_default_keys(cx);
        shell::handle_quit(cx);
        shell::set_layout_file(cx, layout_path.clone());
    });
    let (host, shown) = setup_extension(&mut app);
    place_basic_cards(&mut app, &host, &["a", "b"]);
    let window = open_and_draw(&mut app, &shown);
    let saved_on_close = Rc::new(RefCell::new(None));
    let observed = saved_on_close.clone();
    let file = layout_path.clone();
    app.update(|cx| {
        host.register_page(
            cx,
            shell::Page::new("probe").on_close(move |reason, _, _| {
                assert_eq!(reason, shell::PageClose::Quit);
                *observed.borrow_mut() = Some(saved_ops(&file));
            }),
            |_, cx| cx.new(|_| gpui::Empty).into(),
        );
    });
    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            host.open_page(window, cx, "probe");
            window.activate_window();
        })
        .unwrap();
    app.run_until_parked();

    // Change the layout and immediately dispatch yard::Quit before 100 ms.
    AnyWindowHandle::from(window)
        .update(&mut app, |_, window, cx| {
            host.set_hidden(window, cx, "b", true);
        })
        .unwrap();
    assert!(
        !layout_path.exists(),
        "layout change must still be pending before yard::Quit"
    );
    app.update(|cx| shell::dispatch_action(cx, &shell::Quit));
    app.run_until_parked();

    let ops = saved_ops(&layout_path);
    assert_eq!(ops.len(), 1, "{ops:?}");
    assert!(is_hide(&ops[0], "b"), "{ops:?}");
    assert_eq!(saved_on_close.borrow().as_ref(), Some(&ops));
    // GPUI's test platform ignores App::quit. Simulate native shutdown
    // only after checking the drain and the shell's quit callback.
    app.quit();
    assert!(
        app.read(|cx| cx.windows().is_empty()),
        "yard::Quit must finish closing windows after flushing the pending layout save"
    );
}

#[gpui::test]
fn a_protected_layout_file_is_still_skipped_once(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let layout_path = dir.path().join("data").join("layout.json");
    let newer = br#"{"version": 99, "operations": []}"#;
    fs::create_dir_all(layout_path.parent().unwrap()).unwrap();
    fs::write(&layout_path, newer).unwrap();

    capture_trace(|trace| {
        let mut app = cx.new_app();
        app.update(|cx| shell::set_layout_file(cx, layout_path.clone()));
        let (host, shown) = setup_extension(&mut app);
        place_basic_cards(&mut app, &host, &["a", "b"]);
        let window = open_and_draw(&mut app, &shown);

        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "a", true);
                host.set_hidden(window, cx, "b", true);
                host.set_hidden(window, cx, "a", false);
            })
            .unwrap();
        app.run_until_parked();
        assert!(
            trace
                .lines()
                .iter()
                .all(|line| line.message != "save skipped"),
            "protected skip should happen at the batched write, not synchronously"
        );

        settle(&app, Duration::from_millis(150));
        let skipped = || {
            trace
                .lines()
                .into_iter()
                .filter(|line| line.message == "save skipped")
                .collect::<Vec<_>>()
        };
        let events = skipped();
        assert_eq!(
            events.len(),
            1,
            "expected one save skipped event: {events:#?}"
        );
        assert_eq!(events[0].level, tracing::Level::INFO);
        assert_eq!(
            events[0].fields.get("file").map(String::as_str),
            Some("layout.json")
        );
        let saves = groups_named(trace, "layout-save");
        assert_eq!(saves.len(), 1, "{saves:#?}");
        assert_eq!(events[0].group, Some(saves[0].id));
        assert!(groups_named(trace, "file-write").is_empty());
        assert_eq!(fs::read(&layout_path).unwrap(), newer);

        // A later batch does not log `save skipped` a second time.
        AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "b", false);
            })
            .unwrap();
        settle(&app, Duration::from_millis(150));
        assert_eq!(skipped().len(), 1, "save skipped must be logged only once");
        assert!(groups_named(trace, "file-write").is_empty());
        assert_eq!(fs::read(&layout_path).unwrap(), newer);
    });
}
