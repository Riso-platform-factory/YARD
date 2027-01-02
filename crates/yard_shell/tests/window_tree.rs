use gpui::{
    AppContext, InteractiveElement, IntoElement, ParentElement, SharedString, Styled,
    TestAppContext, px,
};
#[path = "support/trace_text.rs"]
mod trace_text;

use std::{
    cell::RefCell,
    fs,
    path::PathBuf,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
use yard_layout::{Operation, decode};
use yard_log_capture::Trace;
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
            "yard-shell-window-tree-{}-{}-{nanos:x}",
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

fn errors(trace: &Trace) -> Vec<String> {
    trace
        .records()
        .into_iter()
        .filter(|record| {
            record.target.starts_with("yard_shell") && record.level == log::Level::Error
        })
        .map(|record| record.message)
        .collect()
}

fn collect_lines(trace: &Trace) -> Vec<String> {
    trace_text::collect_lines(
        trace,
        &trace_text::LineOptions {
            targets: &["yard_shell", "yard_layout"],
            min_level: tracing::Level::DEBUG,
            group: trace_text::GroupFormat::NAME,
            fields: trace_text::FieldFormat::KEEP,
            message_quotes: trace_text::Quotes::Keep,
            records: Some(trace_text::RecordFilter {
                targets: &["yard_shell"],
                min_level: log::Level::Debug,
                levels: trace_text::RecordLevels::Standard,
                message_quotes: trace_text::Quotes::Keep,
            }),
        },
    )
}

fn captured(cx: &mut TestAppContext, test: impl FnOnce(&mut TestAppContext, &Trace)) {
    yard_log_capture::capture_logs(|trace| test(cx, trace));
}

// The model the item slot of these tests is over: a list of names.
struct Names(Vec<SharedString>);

impl shell::Items for Names {
    fn items(&self) -> Vec<SharedString> {
        self.0.clone()
    }
}

// A card fills the zone its container gives it and is found as `CARD-<node>`.
struct Card {
    node: String,
}

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div()
            .debug_selector(|| format!("CARD-{}", self.node))
            .size_full()
    }
}

// A view that draws the children of its `children` slot, in order.
struct Container {
    slots: shell::Slots,
}

impl gpui::Render for Container {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div().size_full().flex().flex_col().children(
            self.slots
                .views("children")
                .into_iter()
                .map(|view| gpui::div().flex_1().min_h_0().child(view)),
        )
    }
}

// The view each node got in each window, so views can be told apart across
// windows and checked for being dropped.
type Views = Rc<RefCell<Vec<(u64, String, gpui::WeakEntity<Card>)>>>;

// `host` registers the components of these tests: `tour.card` is a leaf, and
// `tour.names` has the slot `children` and gives the `Names` model to its
// descendants.
fn extension(app: &mut TestAppContext) -> (shell::Extension, Views) {
    let views = Views::default();
    let host = app.update(|cx| {
        yard_ui::init(cx);
        let host = shell::Extension::new(cx, "tour").unwrap();
        let created = views.clone();
        host.register(cx, "tour.card", &[], move |node, _, window, cx| {
            let card = cx.new(|_| Card {
                node: node.to_string(),
            });
            created.borrow_mut().push((
                window.window_handle().window_id().as_u64(),
                node.to_string(),
                card.downgrade(),
            ));
            card.into()
        });
        host.register(cx, "tour.names", &["children"], |_, slots, _, cx| {
            cx.new(|_| Container { slots }).into()
        });
        host.provide::<Names>(cx, "tour.names", |_, cx| {
            cx.new(|_| Names(vec!["ada".into(), "bob".into()]))
        });
        host
    });
    (host, views)
}

// Draw without forcing a refresh: operations must schedule it themselves.
fn draw(window: gpui::WindowHandle<shell::Shell>, app: &mut TestAppContext) {
    gpui::AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            let _ = window.draw(cx);
        })
        .unwrap();
}

fn open_and_draw(app: &mut TestAppContext) -> gpui::WindowHandle<shell::Shell> {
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
    draw(window, app);
    window
}

// A GPUI window without a shell.
fn open_plain(app: &mut TestAppContext) -> gpui::WindowHandle<gpui::Empty> {
    let __yard_open =
        app.update(|cx| cx.open_window(Default::default(), |_, cx| cx.new(|_| gpui::Empty)));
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
}

// An operation that needs the window runs inside it.
fn window_update<R>(
    window: gpui::WindowHandle<shell::Shell>,
    app: &mut TestAppContext,
    f: impl FnOnce(&mut gpui::Window, &mut gpui::App) -> R,
) -> R {
    gpui::AnyWindowHandle::from(window)
        .update(app, |_, window, cx| f(window, cx))
        .unwrap()
}

fn activate(window: gpui::WindowHandle<shell::Shell>, app: &mut TestAppContext) {
    window
        .update(app, |_, window, _| window.activate_window())
        .unwrap();
    app.run_until_parked();
}

fn window_id(window: gpui::WindowHandle<shell::Shell>, app: &mut TestAppContext) -> u64 {
    window
        .update(app, |_, window, _| {
            window.window_handle().window_id().as_u64()
        })
        .unwrap()
}

// The ids `inspect` lists for `window`.
fn inspected(window: gpui::WindowHandle<shell::Shell>, app: &mut TestAppContext) -> Vec<String> {
    gpui::AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            shell::inspect(window, cx)
                .iter()
                .map(|info| info.id.to_string())
                .collect()
        })
        .unwrap()
}

fn hidden(window: gpui::WindowHandle<shell::Shell>, app: &mut TestAppContext, node: &str) -> bool {
    gpui::AnyWindowHandle::from(window)
        .update(app, |_, window, cx| shell::is_hidden(window, cx, node))
        .unwrap()
}

fn view(views: &Views, window: u64, node: &str) -> Option<gpui::Entity<Card>> {
    views
        .borrow()
        .iter()
        .find(|(owner, name, _)| *owner == window && name.as_str() == node)
        .and_then(|(.., view)| view.upgrade())
}

fn shown(window: gpui::WindowHandle<shell::Shell>, app: &mut TestAppContext) -> String {
    gpui::AnyWindowHandle::from(window)
        .update(app, |_, window, cx| {
            shell::shown_layout(cx, window).to_string()
        })
        .unwrap()
}

fn saved_ops(app: &TestAppContext, layout_path: &std::path::Path) -> Vec<Operation> {
    app.executor()
        .advance_clock(std::time::Duration::from_millis(150));
    decode(&fs::read_to_string(layout_path).unwrap()).unwrap()
}

fn is_hide(operation: &Operation, node: &str) -> bool {
    matches!(operation, Operation::SetHidden { node: id, hidden: true } if id.as_str() == node)
}

// Two windows each get the default layout as it was built at startup, and the
// same node has a different view entity in each window. An operation, a
// reset, a zoom, a switch of named layout, and an item change in one window
// leave the other window's tree, user layer, zoom, shown layout, and item
// copies as they are.
#[gpui::test]
fn two_windows_start_from_the_default_and_change_independently(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let (host, views) = extension(&mut app);
        app.update(|cx| {
            host.place_root(cx, "root", "tour.names");
            for node in ["a", "b", "c"] {
                host.place(cx, node, "tour.card", "root", "children");
            }
            host.place(cx, "row", "yard.row", "root", "children");
            host.item_slot::<Names>(cx, "row", "children");
            host.place(cx, "name", "tour.card", "row", "children");
            host.named_layout(cx, "tour.swap", |layout| {
                layout.move_node("c", "root", "children", 0);
                layout.add("extra", "tour.card", "root", "children");
            });
        });
        let first = open_and_draw(&mut app);
        let second = open_and_draw(&mut app);
        // `calls` counts the completed changes of both windows' trees.
        let calls = Rc::new(RefCell::new(0usize));
        let _subscriptions = [first, second].map(|window| {
            let calls = calls.clone();
            window_update(window, &mut app, |window, cx| {
                shell::observe_layout(window, cx, move |_, _| *calls.borrow_mut() += 1)
            })
        });
        let (first_id, second_id) = (window_id(first, &mut app), window_id(second, &mut app));
        assert_ne!(first_id, second_id);
        let default: Vec<String> = ["root", "a", "b", "c", "row", "name", "name@ada", "name@bob"]
            .into_iter()
            .map(|id| id.to_string())
            .collect();

        // Each window starts from the default layout.
        activate(first, &mut app);
        assert_eq!(inspected(first, &mut app), default);
        activate(second, &mut app);
        assert_eq!(inspected(second, &mut app), default);

        // The same node has a different view entity in each window.
        let first_a = view(&views, first_id, "a").expect("a has a view in the first window");
        let second_a = view(&views, second_id, "a").expect("a has a view in the second window");
        assert_ne!(first_a.entity_id(), second_a.entity_id());
        let observed = *calls.borrow();

        // A call given the active window acts on that window.
        activate(first, &mut app);
        gpui::AnyWindowHandle::from(first)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "a", true)
            })
            .unwrap();
        assert_eq!(*calls.borrow(), observed + 1);
        assert!(hidden(first, &mut app, "a"));
        activate(second, &mut app);
        assert!(
            !hidden(second, &mut app, "a"),
            "a hide in the first window reached the second"
        );

        // A call given a window acts on that window, even while the other
        // is active.
        window_update(first, &mut app, |window, cx| {
            host.add(window, cx, "added", "tour.card", "root", "children")
        });
        assert_eq!(*calls.borrow(), observed + 2);
        assert_eq!(
            inspected(second, &mut app),
            default,
            "an add in the first window reached the second"
        );
        activate(first, &mut app);
        assert!(inspected(first, &mut app).contains(&"added".to_string()));
        assert!(
            hidden(first, &mut app, "a"),
            "the first window's layer lost the hide"
        );

        // A reset drops only the first window's user layer — the call is
        // given the window while the second is active; the second window
        // keeps its own layer.
        activate(second, &mut app);
        gpui::AnyWindowHandle::from(second)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "b", true)
            })
            .unwrap();
        assert_eq!(*calls.borrow(), observed + 3);
        assert!(hidden(second, &mut app, "b"));
        window_update(first, &mut app, |window, cx| host.reset_layout(window, cx));
        activate(first, &mut app);
        assert_eq!(
            inspected(first, &mut app),
            default,
            "the reset kept `added`"
        );
        activate(second, &mut app);
        assert!(
            hidden(second, &mut app, "b"),
            "the first window's reset dropped the second's layer"
        );
        assert_eq!(inspected(second, &mut app), default);

        // Zoom is each window's own.
        activate(first, &mut app);
        gpui::AnyWindowHandle::from(first)
            .update(&mut app, |_, window, cx| host.set_zoomed(window, cx, "a"))
            .unwrap();
        assert_eq!(
            gpui::AnyWindowHandle::from(first)
                .update(&mut app, |_, window, cx| shell::zoomed(window, cx))
                .unwrap()
                .as_deref(),
            Some("a")
        );
        activate(second, &mut app);
        assert_eq!(
            gpui::AnyWindowHandle::from(second)
                .update(&mut app, |_, window, cx| shell::zoomed(window, cx))
                .unwrap(),
            None,
            "the second window zoomed with the first"
        );

        // A switch of named layout changes only the window that switches.
        activate(first, &mut app);
        window_update(first, &mut app, |window, cx| {
            host.show_layout(window, cx, "tour.swap")
        });
        assert_eq!(shown(first, &mut app), "tour.swap");
        let swap: Vec<String> = [
            "root", "c", "a", "b", "row", "name", "name@ada", "name@bob", "extra",
        ]
        .into_iter()
        .map(|id| id.to_string())
        .collect();
        assert_eq!(inspected(first, &mut app), swap);
        activate(second, &mut app);
        assert_eq!(shown(second, &mut app), "yard.default");
        assert_eq!(
            inspected(second, &mut app),
            default,
            "the switch changed the second window's layout"
        );
        assert!(
            hidden(second, &mut app, "b"),
            "the second window's own layer did not survive the first's switch"
        );

        // An item change fills one window's item slot only.
        activate(first, &mut app);
        let first_names = gpui::AnyWindowHandle::from(first)
            .update(&mut app, |_, window, cx| {
                shell::context::<Names>(window, cx, "name").unwrap()
            })
            .unwrap();
        app.update(|cx| {
            first_names.update(cx, |model, cx| {
                model.0.push("dee".into());
                cx.notify();
            });
        });
        assert!(inspected(first, &mut app).contains(&"name@dee".to_string()));
        activate(second, &mut app);
        let second_names = gpui::AnyWindowHandle::from(second)
            .update(&mut app, |_, window, cx| {
                shell::context::<Names>(window, cx, "name").unwrap()
            })
            .unwrap();
        assert_ne!(
            first_names.entity_id(),
            second_names.entity_id(),
            "the windows share one items model"
        );
        assert!(
            !inspected(second, &mut app).contains(&"name@dee".to_string()),
            "the item change reached the second window"
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// The window opened first is the main window: `layout.json` and the named
// layouts' files hold its user layers only, and its saved layers are
// restored when it opens. The second window keeps its user layers in
// memory; its operations never reach the files.
#[gpui::test]
fn only_the_main_windows_user_layers_are_saved(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let layout_path = temp.path().join("data").join("layout.json");
        let layouts = temp.path().join("data").join("layouts");
        fs::create_dir_all(&layouts).unwrap();
        fs::write(
            &layout_path,
            r#"{"version":1,"operations":[{"op":"hide","node":"a"}]}"#,
        )
        .unwrap();
        let mut app = cx.new_app();
        let files = layouts.clone();
        app.update(|cx| {
            shell::set_layout_file(cx, layout_path.clone());
            shell::set_named_layout_files(cx, move |name| files.join(format!("{name}.json")));
        });
        let (host, _views) = extension(&mut app);
        app.update(|cx| {
            host.place_root(cx, "root", "yard.row");
            for node in ["a", "b", "c"] {
                host.place(cx, node, "tour.card", "root", "children");
            }
            host.named_layout(cx, "tour.swap", |layout| {
                layout.move_node("c", "root", "children", 0);
            });
        });
        let first = open_and_draw(&mut app);
        let second = open_and_draw(&mut app);
        let swap_path = layouts.join("tour.swap.json");

        // The saved layer is the main window's: it restores `hide a`, and
        // the second window starts from the default without it.
        activate(first, &mut app);
        assert!(
            hidden(first, &mut app, "a"),
            "the main window did not restore the saved layer"
        );
        activate(second, &mut app);
        assert!(
            !hidden(second, &mut app, "a"),
            "the second window restored the main window's layer"
        );

        // The second window's operations never reach layout.json.
        gpui::AnyWindowHandle::from(second)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "b", true)
            })
            .unwrap();
        assert!(
            hidden(second, &mut app, "b"),
            "the second window's own operation did not apply"
        );
        let ops = saved_ops(&app, &layout_path);
        assert_eq!(
            ops.len(),
            1,
            "the second window's operation was saved: {ops:?}"
        );
        assert!(is_hide(&ops[0], "a"), "{ops:?}");

        // The first window's operations are saved.
        activate(first, &mut app);
        gpui::AnyWindowHandle::from(first)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "c", true)
            })
            .unwrap();
        let ops = saved_ops(&app, &layout_path);
        assert_eq!(ops.len(), 2, "{ops:?}");
        assert!(is_hide(&ops[0], "a"), "{ops:?}");
        assert!(is_hide(&ops[1], "c"), "{ops:?}");

        // Another operation in the second window: the file still holds only
        // the first window's layer.
        activate(second, &mut app);
        gpui::AnyWindowHandle::from(second)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "a", true)
            })
            .unwrap();
        assert!(hidden(second, &mut app, "a"));
        let ops = saved_ops(&app, &layout_path);
        assert_eq!(ops.len(), 2, "the second window's hide was saved: {ops:?}");
        assert!(is_hide(&ops[0], "a"), "{ops:?}");
        assert!(is_hide(&ops[1], "c"), "{ops:?}");

        // The named layouts' files are the main window's too.
        activate(first, &mut app);
        window_update(first, &mut app, |window, cx| {
            host.show_layout(window, cx, "tour.swap")
        });
        gpui::AnyWindowHandle::from(first)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "c", true)
            })
            .unwrap();
        let ops = saved_ops(&app, &swap_path);
        assert_eq!(ops.len(), 1, "{ops:?}");
        assert!(is_hide(&ops[0], "c"), "{ops:?}");

        activate(second, &mut app);
        window_update(second, &mut app, |window, cx| {
            host.show_layout(window, cx, "tour.swap")
        });
        gpui::AnyWindowHandle::from(second)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "a", true)
            })
            .unwrap();
        let ops = saved_ops(&app, &swap_path);
        assert_eq!(
            ops.len(),
            1,
            "the second window's named-layout layer was saved: {ops:?}"
        );
        assert!(is_hide(&ops[0], "c"), "{ops:?}");

        // The second window's own layer is still kept, in memory.
        assert!(
            hidden(second, &mut app, "a"),
            "the second window's in-memory layer lost the hide"
        );
        let ops = saved_ops(&app, &layout_path);
        assert_eq!(ops.len(), 2, "{ops:?}");
        assert!(is_hide(&ops[0], "a"), "{ops:?}");
        assert!(is_hide(&ops[1], "c"), "{ops:?}");
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// When the main window closes and another stays, no window becomes the
// main one: `layout.json` keeps the main window's last state, and a later
// operation in the other window writes nothing.
#[gpui::test]
fn closing_the_main_window_keeps_its_files_and_writes_nothing_more(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let layout_path = temp.path().join("data").join("layout.json");
        fs::create_dir_all(temp.path().join("data")).unwrap();
        fs::write(&layout_path, r#"{"version":1,"operations":[]}"#).unwrap();
        let mut app = cx.new_app();
        app.update(|cx| shell::set_layout_file(cx, layout_path.clone()));
        let (host, _views) = extension(&mut app);
        app.update(|cx| {
            host.place_root(cx, "root", "yard.row");
            for node in ["a", "b"] {
                host.place(cx, node, "tour.card", "root", "children");
            }
        });
        let main = open_and_draw(&mut app);
        let other = open_and_draw(&mut app);

        // The main window's operation is saved.
        activate(main, &mut app);
        gpui::AnyWindowHandle::from(main)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "a", true)
            })
            .unwrap();
        let ops = saved_ops(&app, &layout_path);
        assert_eq!(ops.len(), 1, "{ops:?}");
        assert!(is_hide(&ops[0], "a"), "{ops:?}");

        // The main window closes; no window becomes the main one.
        main.update(&mut app, |_, window, _| window.remove_window())
            .unwrap();
        app.run_until_parked();

        // A later operation in the other window applies in memory and
        // writes nothing: the file keeps the main window's last state.
        activate(other, &mut app);
        gpui::AnyWindowHandle::from(other)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "b", true)
            })
            .unwrap();
        assert!(
            hidden(other, &mut app, "b"),
            "the operation did not reach the surviving window"
        );
        assert!(
            !hidden(other, &mut app, "a"),
            "the surviving window took the main window's layer"
        );
        let ops = saved_ops(&app, &layout_path);
        assert_eq!(
            ops.len(),
            1,
            "the surviving window's operation was saved: {ops:?}"
        );
        assert!(is_hide(&ops[0], "a"), "{ops:?}");

        // A window opened later is not the main one either: it starts from
        // the default, and its operations write nothing.
        let third = open_and_draw(&mut app);
        activate(third, &mut app);
        assert!(
            !hidden(third, &mut app, "a"),
            "a window opened later restored the main window's layer"
        );
        gpui::AnyWindowHandle::from(third)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "b", true)
            })
            .unwrap();
        assert!(hidden(third, &mut app, "b"));
        let ops = saved_ops(&app, &layout_path);
        assert_eq!(
            ops.len(),
            1,
            "a window opened later had its operation saved: {ops:?}"
        );
        assert!(is_hide(&ops[0], "a"), "{ops:?}");
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// Closing a window drops its views and the observers its item copies held:
// the closed window's card views and its shell are gone, a change to the
// model its copies observed syncs nothing, and the surviving window's own
// sync still reacts to its own model. The other window keeps working. A call
// given a window without a shell is refused with an INFO `no window`.
#[gpui::test]
fn closing_a_window_drops_what_it_holds_and_the_other_window_keeps_working(
    cx: &mut TestAppContext,
) {
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let (host, views) = extension(&mut app);
        app.update(|cx| {
            host.place_root(cx, "root", "tour.names");
            for node in ["a", "b"] {
                host.place(cx, node, "tour.card", "root", "children");
            }
            host.place(cx, "row", "yard.row", "root", "children");
            host.item_slot::<Names>(cx, "row", "children");
            host.place(cx, "name", "tour.card", "row", "children");
        });
        let first = open_and_draw(&mut app);
        let second = open_and_draw(&mut app);
        let (first_id, second_id) = (window_id(first, &mut app), window_id(second, &mut app));
        let default: Vec<String> = ["root", "a", "b", "row", "name", "name@ada", "name@bob"]
            .into_iter()
            .map(|id| id.to_string())
            .collect();

        // The first window hides `a`; the second window is the active one.
        activate(first, &mut app);
        gpui::AnyWindowHandle::from(first)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "a", true)
            })
            .unwrap();
        let first_names = gpui::AnyWindowHandle::from(first)
            .update(&mut app, |_, window, cx| {
                shell::context::<Names>(window, cx, "name").unwrap()
            })
            .unwrap();
        activate(second, &mut app);
        let second_names = gpui::AnyWindowHandle::from(second)
            .update(&mut app, |_, window, cx| {
                shell::context::<Names>(window, cx, "name").unwrap()
            })
            .unwrap();
        assert_ne!(
            first_names.entity_id(),
            second_names.entity_id(),
            "the windows share one items model"
        );
        // The shell entity holds the item copies' observers: a weak handle
        // sees whether it, and they, are released.
        let second_shell = second
            .update(&mut app, |_, _, cx| cx.entity().downgrade())
            .unwrap();
        let calls = Rc::new(RefCell::new(0usize));
        let _subscriptions = [first, second].map(|window| {
            let calls = calls.clone();
            window_update(window, &mut app, |window, cx| {
                shell::observe_layout(window, cx, move |_, _| *calls.borrow_mut() += 1)
            })
        });

        second
            .update(&mut app, |_, window, _| window.remove_window())
            .unwrap();
        app.run_until_parked();
        // The closed window's views are dropped.
        for node in ["a", "b", "name", "name@ada", "name@bob"] {
            assert!(
                view(&views, second_id, node).is_none(),
                "{node}'s view outlived its window"
            );
        }
        assert_eq!(
            app.update(|cx| cx.windows().len()),
            1,
            "the closed window is still in the app"
        );
        assert!(
            second_shell.upgrade().is_none(),
            "the closed window's shell outlived its window, keeping its item observers"
        );
        // The observers the window's copies held are dropped with it: the
        // model they observed notifies nobody, and nothing syncs.
        app.update(|cx| {
            second_names.update(cx, |model, cx| {
                model.0.push("zed".into());
                cx.notify();
            });
        });
        app.run_until_parked();
        assert_eq!(
            inspected(first, &mut app),
            default,
            "the dead window's items sync ran"
        );
        assert_eq!(
            *calls.borrow(),
            0,
            "the dead window's items sync told the layout observers"
        );
        // The surviving window's own items sync still reacts to its model.
        app.update(|cx| {
            first_names.update(cx, |model, cx| {
                model.0.push("zed".into());
                cx.notify();
            });
        });
        app.run_until_parked();
        assert!(
            inspected(first, &mut app).contains(&"name@zed".to_string()),
            "the surviving window's items sync did not run"
        );
        assert_eq!(*calls.borrow(), 1);

        // The other window keeps working.
        assert!(
            hidden(first, &mut app, "a"),
            "the call did not reach the surviving window"
        );
        assert!(!hidden(first, &mut app, "b"));
        gpui::AnyWindowHandle::from(first)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "b", true)
            })
            .unwrap();
        assert!(hidden(first, &mut app, "b"));
        window_update(first, &mut app, |window, cx| {
            host.add(window, cx, "still", "tour.card", "root", "children")
        });
        draw(first, &mut app);
        assert!(inspected(first, &mut app).contains(&"still".to_string()));
        let mut visual = gpui::VisualTestContext::from_window(first.into(), &app);
        assert!(
            visual.debug_bounds("CARD-still").is_some(),
            "the surviving window stopped drawing"
        );

        // A call given a window without a shell is refused with an INFO
        // `no window`.
        first
            .update(&mut app, |_, window, _| window.remove_window())
            .unwrap();
        app.run_until_parked();
        for node in ["a", "b", "still"] {
            assert!(
                view(&views, first_id, node).is_none(),
                "{node}'s view outlived its window"
            );
        }
        let plain = open_plain(&mut app);
        let mark = collect_lines(trace).len();
        gpui::AnyWindowHandle::from(plain)
            .update(&mut app, |_, window, cx| {
                host.set_hidden(window, cx, "a", false)
            })
            .unwrap();
        let lines = collect_lines(trace)[mark..].to_vec();
        assert!(
            lines.iter().any(|line| {
                line.starts_with("layout-op")
                    && line.contains(": INFO")
                    && line.contains("no window")
            }),
            "a call with no window did not log the INFO: {lines:#?}"
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}

// A model an extension gives to the window level after a window is open
// belongs to the application: every window — open now or opened later —
// finds the same model.
#[gpui::test]
fn a_model_given_to_the_window_level_is_found_by_every_window(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let (host, _views) = extension(&mut app);
        app.update(|cx| {
            host.place_root(cx, "root", "yard.row");
            host.place(cx, "a", "tour.card", "root", "children");
        });
        let first = open_and_draw(&mut app);
        let second = open_and_draw(&mut app);
        activate(first, &mut app);
        let shared = app.update(|cx| cx.new(|_| Names(vec!["ada".into()])));
        app.update(|cx| host.provide_window(cx, shared.clone()));
        let found = gpui::AnyWindowHandle::from(first)
            .update(&mut app, |_, window, cx| {
                shell::context::<Names>(window, cx, "a")
            })
            .unwrap();
        assert_eq!(
            found.as_ref().map(|model| model.entity_id()),
            Some(shared.entity_id()),
            "the window the model was given to cannot find it"
        );
        activate(second, &mut app);
        let found = gpui::AnyWindowHandle::from(second)
            .update(&mut app, |_, window, cx| {
                shell::context::<Names>(window, cx, "a")
            })
            .unwrap();
        assert_eq!(
            found.as_ref().map(|model| model.entity_id()),
            Some(shared.entity_id()),
            "the second window found a different window-level model or none"
        );
        let third = open_and_draw(&mut app);
        activate(third, &mut app);
        let found = gpui::AnyWindowHandle::from(third)
            .update(&mut app, |_, window, cx| {
                shell::context::<Names>(window, cx, "a")
            })
            .unwrap();
        assert_eq!(
            found.as_ref().map(|model| model.entity_id()),
            Some(shared.entity_id()),
            "a window opened later found a different window-level model or none"
        );
        assert!(errors(trace).is_empty(), "{:?}", errors(trace));
    });
}
