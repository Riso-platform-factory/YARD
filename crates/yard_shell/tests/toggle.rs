#[path = "support/trace_text.rs"]
mod trace_text;

use gpui::{AppContext, InteractiveElement, IntoElement, Styled, TestAppContext, px};
use serde_json::json;
use std::{
    cell::RefCell,
    collections::BTreeMap,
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
            "yard-shell-toggle-{}-{}-{nanos:x}",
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

fn diag_messages(trace: &Trace, level: log::Level) -> Vec<String> {
    trace
        .records()
        .into_iter()
        .filter(|record| record.target.starts_with("yard_shell") && record.level == level)
        .map(|record| record.message)
        .collect()
}

fn shell_lines(trace: &Trace) -> Vec<String> {
    trace_text::collect_lines(
        trace,
        &trace_text::LineOptions {
            targets: &["yard_shell"],
            min_level: tracing::Level::DEBUG,
            group: trace_text::GroupFormat::NAME_STRIP_ALL_PATHS,
            fields: trace_text::FieldFormat::STRIP_ALL_PATHS,
            message_quotes: trace_text::Quotes::Keep,
            records: None,
        },
    )
}

fn ui_lines(trace: &Trace) -> Vec<String> {
    trace_text::collect_lines(
        trace,
        &trace_text::LineOptions {
            targets: &["yard_ui"],
            min_level: tracing::Level::TRACE,
            group: trace_text::GroupFormat::NAME_STRIP_ALL_PATHS,
            fields: trace_text::FieldFormat::STRIP_ALL_PATHS,
            message_quotes: trace_text::Quotes::Keep,
            records: None,
        },
    )
}

fn captured(cx: &mut TestAppContext, test: impl FnOnce(&mut TestAppContext, &Trace)) {
    yard_log_capture::capture_logs(|trace| test(cx, trace));
}

// A card fills the zone its container gives it and is found as `CARD-<node>`.
struct Card {
    node: String,
    empty: bool,
}

impl gpui::Render for Card {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div()
            .debug_selector(|| format!("CARD-{}", self.node))
            .size_full()
    }
}

impl shell::Emptiable for Card {
    fn is_empty(&self, _: &gpui::App) -> bool {
        self.empty
    }
}

// The view each node got, so a card can be made empty while the test runs.
type Views = Rc<RefCell<BTreeMap<String, gpui::WeakEntity<Card>>>>;

// `host` registers `tour.card`, which can be empty, and the required
// `tour.required`.
fn extension(app: &mut TestAppContext) -> (shell::Extension, Views) {
    let views = Views::default();
    let host = app.update(|cx| {
        yard_ui::init(cx);
        let host = shell::Extension::new(cx, "tour").unwrap();
        let created = views.clone();
        host.register(cx, "tour.card", &[], move |node, _, _, cx| {
            let card = cx.new(|_| Card {
                node: node.to_string(),
                empty: false,
            });
            created
                .borrow_mut()
                .insert(node.to_string(), card.downgrade());
            card.into()
        });
        host.register_empty::<Card>(cx, "tour.card");
        host.register(cx, "tour.required", &[], |node, _, _, cx| {
            cx.new(|_| Card {
                node: node.to_string(),
                empty: false,
            })
            .into()
        });
        host.require(cx, "tour.required");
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

// Body layout nodes may fill their slots. Hit the actual button instead.
fn click_toggle(visual: &mut gpui::VisualTestContext, toggle: &str) {
    let selector = match toggle {
        "toggle_left" | "toggle_pinned" | "toggle_up" => "ICON-Info",
        "toggle_extra" => "ICON-Plus",
        "toggle_ghost" => "ICON-Warning",
        "toggle_self" => "ICON-Check",
        _ => panic!("unknown fixture toggle {toggle}"),
    };
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("toggle {toggle} is drawn"));
    visual.simulate_click(
        gpui::point(bounds.left() + px(8.), bounds.top() + px(8.)),
        gpui::Modifiers::default(),
    );
}

// Changes a card's state and notifies, without drawing.
fn set_empty(app: &mut TestAppContext, views: &Views, node: &str, empty: bool) {
    app.update(|cx| {
        views
            .borrow()
            .get(node)
            .and_then(|view| view.upgrade())
            .expect("the node has a view")
            .update(cx, |card, cx| {
                card.empty = empty;
                cx.notify();
            });
    });
}

fn icon_buttons(lines: &[String]) -> Vec<String> {
    lines
        .iter()
        .filter(|line| line.contains("rendering icon button"))
        .cloned()
        .collect()
}

// The most recent `rendering icon button` line since `before`: a toggle's
// drawn `toggled` and `disabled` flags.
fn last_button(trace: &Trace, before: usize) -> Option<String> {
    icon_buttons(&ui_lines(trace)[before..]).last().cloned()
}

fn saved_ops(app: &TestAppContext, layout_path: &std::path::Path) -> Vec<Operation> {
    app.executor()
        .advance_clock(std::time::Duration::from_millis(150));
    decode(&fs::read_to_string(layout_path).unwrap()).unwrap()
}

fn is_hide(operation: &Operation, node: &str) -> bool {
    matches!(operation, Operation::SetHidden { node: id, hidden: true } if id.as_str() == node)
}

fn is_show(operation: &Operation, node: &str) -> bool {
    matches!(operation, Operation::SetHidden { node: id, hidden: false } if id.as_str() == node)
}

// A toggle shows its node when hidden and hides it when shown, with one
// `show` or `hide` operation a click, and is drawn toggled while its node is
// shown and not empty.
#[gpui::test]
fn a_toggle_shows_and_hides_its_node_with_one_operation_and_is_toggled_while_shown(
    cx: &mut TestAppContext,
) {
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let (host, views) = extension(&mut app);
        app.update(|cx| {
            host.place_root(cx, "root", "yard.row");
            host.place(cx, "left", "tour.card", "root", "children");
            host.place(cx, "main", "tour.card", "root", "children");
            host.place_with_props(
                cx,
                "toggle_left",
                "yard.toggle",
                "root",
                "children",
                json!({"node": "left", "icon": "info", "tooltip": "Left Panel"}),
            );
        });
        let window = open_and_draw(&mut app);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
        // `left` is shown from the start: the button is drawn toggled.
        let before = ui_lines(trace).len();
        draw(window, &mut app);
        let button = last_button(trace, before).expect("the toggle's button is drawn");
        assert!(button.contains("toggled=true"), "{button}");
        assert!(button.contains("disabled=false"), "{button}");

        // A click hides it, with one `hide` operation, and the button follows.
        click_toggle(&mut visual, "toggle_left");
        assert!(visual.update(|window, cx| shell::is_hidden(window, cx, "left")));
        assert_eq!(
            visual.update(|window, cx| shell::user_layer_len(window, cx)),
            1
        );
        let before = ui_lines(trace).len();
        draw(window, &mut app);
        assert!(visual.debug_bounds("CARD-left").is_none());
        let button = last_button(trace, before).expect("the toggle's button is drawn");
        assert!(button.contains("toggled=false"), "{button}");

        // A click shows it again, with one `show` operation.
        click_toggle(&mut visual, "toggle_left");
        assert!(!visual.update(|window, cx| shell::is_hidden(window, cx, "left")));
        assert_eq!(
            visual.update(|window, cx| shell::user_layer_len(window, cx)),
            2
        );
        let before = ui_lines(trace).len();
        draw(window, &mut app);
        assert!(visual.debug_bounds("CARD-left").is_some());
        let button = last_button(trace, before).expect("the toggle's button is drawn");
        assert!(button.contains("toggled=true"), "{button}");

        // Toggled reads the tree: an empty node is shown, not hidden, and yet
        // its button is not toggled.
        set_empty(&mut app, &views, "left", true);
        let before = ui_lines(trace).len();
        draw(window, &mut app);
        assert!(visual.update(|window, cx| shell::is_empty(window, cx, "left")));
        assert!(!visual.update(|window, cx| shell::is_hidden(window, cx, "left")));
        let button = last_button(trace, before).expect("the toggle's button is drawn");
        assert!(button.contains("toggled=false"), "{button}");

        // And a click on the shown-but-empty node still hides it.
        click_toggle(&mut visual, "toggle_left");
        assert!(visual.update(|window, cx| shell::is_hidden(window, cx, "left")));
        set_empty(&mut app, &views, "left", false);
        click_toggle(&mut visual, "toggle_left");
        assert!(!visual.update(|window, cx| shell::is_hidden(window, cx, "left")));
        assert_eq!(
            visual.update(|window, cx| shell::user_layer_len(window, cx)),
            4
        );
        let before = ui_lines(trace).len();
        draw(window, &mut app);
        let button = last_button(trace, before).expect("the toggle's button is drawn");
        assert!(button.contains("toggled=true"), "{button}");
        let errs = diag_messages(trace, log::Level::Error);
        assert!(errs.is_empty(), "{errs:?}");
    });
}

// With `alone`, showing a node hides the other nodes shown in the same slot
// of the same parent, each with a `hide` operation, before showing it.
#[gpui::test]
fn with_alone_showing_a_node_hides_the_other_shown_nodes_of_its_slot_first(
    cx: &mut TestAppContext,
) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let layout_path = temp.path().join("data").join("layout.json");
        let mut app = cx.new_app();
        app.update(|cx| shell::set_layout_file(cx, layout_path.clone()));
        let (host, _views) = extension(&mut app);
        app.update(|cx| {
            host.place_root(cx, "root", "yard.row");
            host.place(cx, "side", "yard.column", "root", "children");
            host.place(cx, "left", "tour.card", "side", "children");
            host.place(cx, "extra", "tour.card", "side", "children");
            host.place(cx, "main", "tour.card", "root", "children");
            host.place_with_props(
                cx,
                "toggle_extra",
                "yard.toggle",
                "root",
                "children",
                json!({"node": "extra", "icon": "plus", "alone": true}),
            );
            host.hide_at_start(cx, "extra");
        });
        let window = open_and_draw(&mut app);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
        assert!(visual.update(|window, cx| shell::is_hidden(window, cx, "extra")));
        assert!(!visual.update(|window, cx| shell::is_hidden(window, cx, "left")));
        // `left` and `extra` share the slot of `side`: showing `extra` hides
        // `left` first, then shows `extra` — a `hide` and a `show`, in that
        // order.
        click_toggle(&mut visual, "toggle_extra");
        assert_eq!(
            visual.update(|window, cx| shell::user_layer_len(window, cx)),
            2
        );
        // The `hide` of `left` is recorded before the `show` of `extra`.
        let ops = saved_ops(&app, &layout_path);
        assert_eq!(ops.len(), 2, "{ops:?}");
        assert!(is_hide(&ops[0], "left"), "{ops:?}");
        assert!(is_show(&ops[1], "extra"), "{ops:?}");
        assert!(visual.update(|window, cx| shell::is_hidden(window, cx, "left")));
        assert!(!visual.update(|window, cx| shell::is_hidden(window, cx, "extra")));
        let before = ui_lines(trace).len();
        draw(window, &mut app);
        assert!(visual.debug_bounds("CARD-left").is_none());
        assert!(visual.debug_bounds("CARD-extra").is_some());
        let button = last_button(trace, before).expect("the toggle's button is drawn");
        assert!(button.contains("toggled=true"), "{button}");

        // A click on the now-shown node hides it again, one `hide` operation.
        click_toggle(&mut visual, "toggle_extra");
        assert!(visual.update(|window, cx| shell::is_hidden(window, cx, "extra")));
        assert!(visual.update(|window, cx| shell::is_hidden(window, cx, "left")));
        assert_eq!(
            visual.update(|window, cx| shell::user_layer_len(window, cx)),
            3
        );
        let errs = diag_messages(trace, log::Level::Error);
        assert!(errs.is_empty(), "{errs:?}");
    });
}

// A toggle of a required node cannot hide it: the `INFO`, and the toggle
// stays toggled.
#[gpui::test]
fn a_toggle_of_a_required_node_cannot_hide_it(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let (host, _views) = extension(&mut app);
        app.update(|cx| {
            host.place_root(cx, "root", "yard.row");
            host.place(cx, "pinned", "tour.required", "root", "children");
            host.place(cx, "main", "tour.card", "root", "children");
            host.place_with_props(
                cx,
                "toggle_pinned",
                "yard.toggle",
                "root",
                "children",
                json!({"node": "pinned", "icon": "info"}),
            );
        });
        let window = open_and_draw(&mut app);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
        let before = shell_lines(trace).len();
        click_toggle(&mut visual, "toggle_pinned");
        let lines = shell_lines(trace)[before..].to_vec();
        assert!(
            lines.iter().any(|line| line
                .starts_with("layout-op extension=yard node=pinned op=hide: INFO")
                && line.contains("cannot be hidden: it is required")),
            "missing the refused hide of pinned in {lines:#?}"
        );
        assert!(!visual.update(|window, cx| shell::is_hidden(window, cx, "pinned")));
        assert_eq!(
            visual.update(|window, cx| shell::user_layer_len(window, cx)),
            0
        );
        // The toggle follows the real tree: `pinned` is still shown, so the
        // button is still toggled.
        let before = ui_lines(trace).len();
        draw(window, &mut app);
        let button = last_button(trace, before).expect("the toggle's button is drawn");
        assert!(button.contains("toggled=true"), "{button}");
        let errs = diag_messages(trace, log::Level::Error);
        assert!(errs.is_empty(), "{errs:?}");
    });
}

// A toggle that names a node not in the tree, itself, or a node above it is
// drawn disabled and warns once, and a click on it runs no operation.
#[gpui::test]
fn a_toggle_naming_a_missing_node_itself_or_an_ancestor_is_disabled(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let (host, _views) = extension(&mut app);
        app.update(|cx| {
            host.place_root(cx, "root", "yard.row");
            host.place(cx, "left", "tour.card", "root", "children");
            host.place(cx, "main", "tour.card", "root", "children");
            // `toggle_up` is placed under `root`, so `root` is above it.
            host.place_with_props(
                cx,
                "toggle_up",
                "yard.toggle",
                "root",
                "children",
                json!({"node": "root", "icon": "info"}),
            );
            host.place_with_props(
                cx,
                "toggle_ghost",
                "yard.toggle",
                "root",
                "children",
                json!({"node": "ghost", "icon": "warning"}),
            );
            host.place_with_props(
                cx,
                "toggle_self",
                "yard.toggle",
                "root",
                "children",
                json!({"node": "toggle_self", "icon": "check"}),
            );
        });
        let window = open_and_draw(&mut app);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
        // Every one is drawn and disabled, and its WARN is logged once — a
        // second frame warns nothing more.
        for toggle in ["toggle_ghost", "toggle_self", "toggle_up"] {
            assert!(
                visual
                    .update(|window, cx| shell::node_bounds(window, cx, toggle))
                    .is_some(),
                "{toggle} is drawn"
            );
        }
        let before = ui_lines(trace).len();
        draw(window, &mut app);
        draw(window, &mut app);
        let buttons = icon_buttons(&ui_lines(trace)[before..]);
        assert!(!buttons.is_empty(), "{buttons:?}");
        assert!(
            buttons.iter().all(|line| line.contains("disabled=true")),
            "every bad toggle is drawn disabled: {buttons:?}"
        );
        let warns = diag_messages(trace, log::Level::Warn);
        assert_eq!(warns.len(), 3, "{warns:?}");
        // The WARN names the bad toggle or its target; either way it names one.
        for (toggle, target) in [
            ("toggle_ghost", "ghost"),
            ("toggle_self", "toggle_self"),
            ("toggle_up", "root"),
        ] {
            assert!(
                warns
                    .iter()
                    .any(|warn| warn.contains(toggle) || warn.contains(target)),
                "missing a WARN for {toggle} in {warns:?}"
            );
        }
        // A click on a disabled toggle runs no operation.
        for toggle in ["toggle_ghost", "toggle_self", "toggle_up"] {
            click_toggle(&mut visual, toggle);
        }
        assert!(!visual.update(|window, cx| shell::is_hidden(window, cx, "left")));
        assert!(!visual.update(|window, cx| shell::is_hidden(window, cx, "root")));
        assert_eq!(
            visual.update(|window, cx| shell::user_layer_len(window, cx)),
            0
        );
        let errs = diag_messages(trace, log::Level::Error);
        assert!(errs.is_empty(), "{errs:?}");
    });
}

// The toggle's state follows a hide or a show made by another path: an
// extension's call, a snap, and a reset.
#[gpui::test]
fn a_toggles_state_follows_hides_and_shows_made_by_other_paths(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let (host, _views) = extension(&mut app);
        app.update(|cx| {
            host.place_root_with_props(cx, "root", "yard.row", json!({"sizes": {"left": 240}}));
            host.place(cx, "left", "tour.card", "root", "children");
            host.place(cx, "main", "tour.card", "root", "children");
            host.place_with_props(
                cx,
                "toggle_left",
                "yard.toggle",
                "root",
                "children",
                json!({"node": "left", "icon": "info"}),
            );
        });
        let window = open_and_draw(&mut app);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);

        // An extension's call hides and shows `left`; the button follows.
        visual.update(|window, cx| host.set_hidden(window, cx, "left", true));
        let before = ui_lines(trace).len();
        draw(window, &mut app);
        let button = last_button(trace, before).expect("the toggle's button is drawn");
        assert!(button.contains("toggled=false"), "{button}");
        visual.update(|window, cx| host.set_hidden(window, cx, "left", false));
        let before = ui_lines(trace).len();
        draw(window, &mut app);
        let button = last_button(trace, before).expect("the toggle's button is drawn");
        assert!(button.contains("toggled=true"), "{button}");

        // A snap: `left` is dragged shut past half its minimum, and the toggle
        // follows. Dragging its collapsed line back out shows it again.
        let at = {
            let bounds = visual.debug_bounds("CARD-left").expect("left draws");
            gpui::point(bounds.right(), bounds.center().y)
        };
        let target = gpui::point(px(30.), at.y);
        visual.simulate_mouse_move(at, None, Default::default());
        visual.simulate_mouse_down(at, gpui::MouseButton::Left, Default::default());
        visual.simulate_mouse_move(target, gpui::MouseButton::Left, Default::default());
        visual.simulate_mouse_up(target, gpui::MouseButton::Left, Default::default());
        assert!(visual.update(|window, cx| shell::is_hidden(window, cx, "left")));
        let before = ui_lines(trace).len();
        draw(window, &mut app);
        let button = last_button(trace, before).expect("the toggle's button is drawn");
        assert!(button.contains("toggled=false"), "{button}");
        let at = {
            let bounds = visual.debug_bounds("CARD-main").expect("main draws");
            gpui::point(bounds.left(), bounds.center().y)
        };
        let target = gpui::point(px(240.), at.y);
        visual.simulate_mouse_move(at, None, Default::default());
        visual.simulate_mouse_down(at, gpui::MouseButton::Left, Default::default());
        visual.simulate_mouse_move(target, gpui::MouseButton::Left, Default::default());
        visual.simulate_mouse_up(target, gpui::MouseButton::Left, Default::default());
        assert!(!visual.update(|window, cx| shell::is_hidden(window, cx, "left")));
        let before = ui_lines(trace).len();
        draw(window, &mut app);
        let button = last_button(trace, before).expect("the toggle's button is drawn");
        assert!(button.contains("toggled=true"), "{button}");

        // A reset drops the toggle's own hide with the user layer, and the
        // button follows the default back.
        click_toggle(&mut visual, "toggle_left");
        assert!(visual.update(|window, cx| shell::is_hidden(window, cx, "left")));
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| host.reset_layout(window, cx))
            .unwrap();
        assert_eq!(
            visual.update(|window, cx| shell::user_layer_len(window, cx)),
            0
        );
        assert!(!visual.update(|window, cx| shell::is_hidden(window, cx, "left")));
        let before = ui_lines(trace).len();
        draw(window, &mut app);
        let button = last_button(trace, before).expect("the toggle's button is drawn");
        assert!(button.contains("toggled=true"), "{button}");
        let errs = diag_messages(trace, log::Level::Error);
        assert!(errs.is_empty(), "{errs:?}");
    });
}

// The operations a toggle records are saved and restored at the next start,
// and the toggles' state follows the restored tree.
#[gpui::test]
fn the_toggles_operations_are_saved_and_restored(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let layout_path = temp.path().join("data").join("layout.json");
        // `left` and `extra` share the slot of `side`, `extra` hidden at
        // start; a toggle for each, both `alone`.
        let place = |app: &mut TestAppContext, host: &shell::Extension| {
            app.update(|cx| {
                host.place_root(cx, "root", "yard.row");
                host.place(cx, "side", "yard.column", "root", "children");
                host.place(cx, "left", "tour.card", "side", "children");
                host.place(cx, "extra", "tour.card", "side", "children");
                host.place(cx, "main", "tour.card", "root", "children");
                host.place_with_props(
                    cx,
                    "toggle_left",
                    "yard.toggle",
                    "root",
                    "children",
                    json!({"node": "left", "icon": "info", "alone": true}),
                );
                host.place_with_props(
                    cx,
                    "toggle_extra",
                    "yard.toggle",
                    "root",
                    "children",
                    json!({"node": "extra", "icon": "plus", "alone": true}),
                );
                host.hide_at_start(cx, "extra");
            });
        };
        {
            let mut app = cx.new_app();
            app.update(|cx| shell::set_layout_file(cx, layout_path.clone()));
            let (host, _views) = extension(&mut app);
            place(&mut app, &host);
            let window = open_and_draw(&mut app);
            let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
            click_toggle(&mut visual, "toggle_extra");
            assert_eq!(
                visual.update(|window, cx| shell::user_layer_len(window, cx)),
                2
            );
            // The `hide` of `left` is saved before the `show` of `extra`.
            let ops = saved_ops(&app, &layout_path);
            assert_eq!(ops.len(), 2, "{ops:?}");
            assert!(is_hide(&ops[0], "left"), "{ops:?}");
            assert!(is_show(&ops[1], "extra"), "{ops:?}");
        }
        {
            let mut app = cx.new_app();
            app.update(|cx| shell::set_layout_file(cx, layout_path.clone()));
            let (host, _views) = extension(&mut app);
            place(&mut app, &host);
            let window = open_and_draw(&mut app);
            // The layer is restored: `extra` shown and `left` hidden, and the
            // toggles follow — exactly one of them is toggled.
            assert!(
                gpui::AnyWindowHandle::from(window)
                    .update(&mut app, |_, window, cx| shell::is_hidden(
                        window, cx, "left"
                    ))
                    .unwrap()
            );
            assert!(
                !gpui::AnyWindowHandle::from(window)
                    .update(&mut app, |_, window, cx| shell::is_hidden(
                        window, cx, "extra"
                    ))
                    .unwrap()
            );
            assert_eq!(
                gpui::AnyWindowHandle::from(window)
                    .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
                    .unwrap(),
                2
            );
            let before = ui_lines(trace).len();
            draw(window, &mut app);
            let buttons = icon_buttons(&ui_lines(trace)[before..]);
            assert_eq!(
                buttons
                    .iter()
                    .filter(|line| line.contains("toggled=true"))
                    .count(),
                1,
                "{buttons:?}"
            );
            // A reset drops the layer: `left` shown and `extra` hidden again.
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| host.reset_layout(window, cx))
                .unwrap();
            assert_eq!(
                gpui::AnyWindowHandle::from(window)
                    .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
                    .unwrap(),
                0
            );
            assert!(
                !gpui::AnyWindowHandle::from(window)
                    .update(&mut app, |_, window, cx| shell::is_hidden(
                        window, cx, "left"
                    ))
                    .unwrap()
            );
            assert!(
                gpui::AnyWindowHandle::from(window)
                    .update(&mut app, |_, window, cx| shell::is_hidden(
                        window, cx, "extra"
                    ))
                    .unwrap()
            );
            let before = ui_lines(trace).len();
            draw(window, &mut app);
            let buttons = icon_buttons(&ui_lines(trace)[before..]);
            assert_eq!(
                buttons
                    .iter()
                    .filter(|line| line.contains("toggled=true"))
                    .count(),
                1,
                "{buttons:?}"
            );
        }
        let errs = diag_messages(trace, log::Level::Error);
        assert!(errs.is_empty(), "{errs:?}");
    });
}

#[gpui::test]
fn toggle_resolves_lucide_and_ellipsis_icons_and_refuses_unknown_names(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let (host, _views) = extension(&mut app);
        app.update(|cx| {
            host.place_root(cx, "root", "yard.row");
            host.place(cx, "target", "tour.card", "root", "children");
            for (node, icon) in [
                ("toggle_calendar", "calendar"),
                ("toggle_arrow", "arrow_down_0_1"),
                ("toggle_ellipsis", "ellipsis"),
                ("toggle_unknown", "nope"),
                ("toggle_excluded", "x"),
                ("toggle_keycap", "delete"),
            ] {
                host.place_with_props(
                    cx,
                    node,
                    "yard.toggle",
                    "root",
                    "children",
                    json!({ "node": "target", "icon": icon }),
                );
            }
        });

        let window = open_and_draw(&mut app);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);

        for selector in ["ICON-Calendar", "ICON-ArrowDown01", "ICON-Ellipsis"] {
            assert!(
                visual.debug_bounds(selector).is_some(),
                "yard.toggle must resolve and draw {selector}"
            );
        }

        let warned = diag_messages(trace, log::Level::Warn);
        for (node, bad_icon) in [
            ("toggle_unknown", "nope"),
            ("toggle_excluded", "x"),
            ("toggle_keycap", "delete"),
        ] {
            assert!(
                warned
                    .iter()
                    .any(|line| line.contains(node) && line.contains(bad_icon)),
                "expected warning for unknown toggle icon {bad_icon:?} on {node}, got: {warned:?}"
            );
        }
        let errs = diag_messages(trace, log::Level::Error);
        assert!(errs.is_empty(), "{errs:?}");
    });
}
