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
            "yard-shell-toggle-rules-{}-{}-{nanos:x}",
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

fn toggle_bounds(visual: &mut gpui::VisualTestContext, toggle: &str) -> gpui::Bounds<gpui::Pixels> {
    let selector = match toggle {
        "toggle_titled" => "ICON-Info",
        "toggle_plain" | "toggle_extra" => "ICON-Plus",
        "toggle_custom" => "ICON-Warning",
        "toggle_right" => "ICON-Check",
        _ => panic!("unknown fixture toggle {toggle}"),
    };
    visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("toggle {toggle} is drawn"))
}

fn click_toggle(visual: &mut gpui::VisualTestContext, toggle: &str) {
    let bounds = toggle_bounds(visual, toggle);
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

// The `toggled` flag of one toggle's button, from the last `rendering icon
// button` line since `before` whose `id` is that toggle's.
fn toggled_of(trace: &Trace, before: usize, toggle: &str) -> Option<bool> {
    let id = format!("id=toggle:{toggle} ");
    icon_buttons(
        &trace_text::collect_lines(
            trace,
            &trace_text::LineOptions {
                targets: &["yard_ui"],
                min_level: tracing::Level::TRACE,
                group: trace_text::GroupFormat::NAME_STRIP_ALL_PATHS,
                fields: trace_text::FieldFormat::STRIP_ALL_PATHS,
                message_quotes: trace_text::Quotes::Keep,
                records: None,
            },
        )[before..],
    )
    .into_iter()
    .rev()
    .find(|line| line.contains(&id))
    .map(|line| line.contains("toggled=true"))
}

fn ui_mark(trace: &Trace) -> usize {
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
    .len()
}

// The titles of the tooltips shown since the trace began, from their
// `tooltip-show{title}` groups.
fn tooltips(trace: &Trace) -> Vec<String> {
    trace
        .groups()
        .into_iter()
        .filter_map(|group| {
            trace_text::group_label(&group, trace_text::GroupFormat::NAME_STRIP_ALL_PATHS)
                .strip_prefix("tooltip-show title=")
                .map(str::to_owned)
        })
        .collect()
}

// A card that gives its tab title.
struct TitledCard;

impl gpui::Render for TitledCard {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::div().size_full()
    }
}

impl shell::Titled for TitledCard {
    fn title(&self, _: &gpui::App) -> gpui::SharedString {
        "Titled Node".into()
    }
}

fn hover(visual: &mut gpui::VisualTestContext, toggle: &str) {
    let bounds = toggle_bounds(visual, toggle);
    visual.simulate_mouse_move(
        gpui::point(bounds.left() + px(8.), bounds.top() + px(8.)),
        None,
        gpui::Modifiers::default(),
    );
    visual
        .executor()
        .advance_clock(std::time::Duration::from_secs(2));
    visual.run_until_parked();
}

// A problem that does not change warns once, whatever props update comes in
// between; a problem that changes warns again.
#[gpui::test]
fn a_toggle_warns_once_per_problem_across_props_updates(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let (host, _views) = extension(&mut app);
        app.update(|cx| {
            host.place_root(cx, "root", "yard.row");
            host.place(cx, "main", "tour.card", "root", "children");
            host.place_with_props(
                cx,
                "toggle_ghost",
                "yard.toggle",
                "root",
                "children",
                json!({"node": "ghost", "icon": "info"}),
            );
            host.place_with_props(
                cx,
                "toggle_self",
                "yard.toggle",
                "root",
                "children",
                json!({"node": "toggle_self", "icon": "info"}),
            );
        });
        let window = open_and_draw(&mut app);
        let count = |toggle: &str| {
            diag_messages(trace, log::Level::Warn)
                .into_iter()
                .filter(|warn| warn.contains(toggle))
                .count()
        };
        assert_eq!(
            count("toggle_ghost"),
            1,
            "{:?}",
            diag_messages(trace, log::Level::Warn)
        );
        assert_eq!(
            count("toggle_self"),
            1,
            "{:?}",
            diag_messages(trace, log::Level::Warn)
        );

        // Only the tooltip changes: the missing target is the same problem.
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                host.set_props(window, cx, "toggle_ghost", json!({"tooltip": "Ghost"}))
            })
            .unwrap();
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                host.set_props(window, cx, "toggle_ghost", json!({"alone": true}))
            })
            .unwrap();
        draw(window, &mut app);
        draw(window, &mut app);
        assert_eq!(
            count("toggle_ghost"),
            1,
            "{:?}",
            diag_messages(trace, log::Level::Warn)
        );

        // Naming itself, then a missing node: two problems, two WARNs.
        gpui::AnyWindowHandle::from(window)
            .update(&mut app, |_, window, cx| {
                host.set_props(window, cx, "toggle_self", json!({"node": "nowhere"}))
            })
            .unwrap();
        draw(window, &mut app);
        draw(window, &mut app);
        assert_eq!(
            count("toggle_self"),
            2,
            "{:?}",
            diag_messages(trace, log::Level::Warn)
        );
        assert!(
            diag_messages(trace, log::Level::Warn)
                .iter()
                .any(|warn| warn.contains("nowhere")),
            "{:?}",
            diag_messages(trace, log::Level::Warn)
        );
        assert!(
            diag_messages(trace, log::Level::Error).is_empty(),
            "{:?}",
            diag_messages(trace, log::Level::Error)
        );
    });
}

// The tooltip is the node's title when it has one, else its ID, and the
// `tooltip` prop overrides both.
#[gpui::test]
fn a_toggles_tooltip_is_its_prop_else_the_nodes_title_else_its_id(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let (host, _views) = extension(&mut app);
        app.update(|cx| {
            host.register(cx, "tour.titled", &[], |_, _, _, cx| {
                cx.new(|_| TitledCard).into()
            });
            host.register_title::<TitledCard>(cx, "tour.titled");
            host.place_root(cx, "root", "yard.row");
            host.place(cx, "titled", "tour.titled", "root", "children");
            host.place(cx, "plain", "tour.card", "root", "children");
            for (toggle, props) in [
                ("toggle_titled", json!({"node": "titled", "icon": "info"})),
                ("toggle_plain", json!({"node": "plain", "icon": "plus"})),
                (
                    "toggle_custom",
                    json!({"node": "plain", "icon": "warning", "tooltip": "Custom Tip"}),
                ),
            ] {
                host.place_with_props(cx, toggle, "yard.toggle", "root", "children", props);
            }
        });
        let window = open_and_draw(&mut app);
        let mut visual = gpui::VisualTestContext::from_window(window.into(), &app);
        for (toggle, title) in [
            ("toggle_titled", "Titled Node"),
            ("toggle_plain", "plain"),
            ("toggle_custom", "Custom Tip"),
        ] {
            visual.simulate_mouse_move(gpui::point(px(450.), px(200.)), None, Default::default());
            visual.run_until_parked();
            hover(&mut visual, toggle);
            let shown = tooltips(trace);
            assert!(
                shown.iter().any(|shown| shown == title),
                "{toggle} shows the tooltip {title}: {shown:?}"
            );
        }
        assert!(
            diag_messages(trace, log::Level::Error).is_empty(),
            "{:?}",
            diag_messages(trace, log::Level::Error)
        );
    });
}

// With `alone`, a required sibling cannot be hidden: its `hide` is refused
// with the INFO of required nodes, it stays shown, and the node is shown.
#[gpui::test]
fn with_alone_a_required_sibling_stays_shown_and_the_node_is_still_shown(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let mut app = cx.new_app();
        let (host, _views) = extension(&mut app);
        app.update(|cx| {
            host.place_root(cx, "root", "yard.row");
            host.place(cx, "side", "yard.column", "root", "children");
            host.place(cx, "pinned", "tour.required", "side", "children");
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
        let before = shell_lines(trace).len();
        click_toggle(&mut visual, "toggle_extra");
        let lines = shell_lines(trace)[before..].to_vec();
        assert!(
            lines.iter().any(|line| line
                .starts_with("layout-op extension=yard node=pinned op=hide: INFO")
                && line.contains("cannot be hidden: it is required")),
            "missing the refused hide of pinned in {lines:#?}"
        );
        assert!(!visual.update(|window, cx| shell::is_hidden(window, cx, "pinned")));
        assert!(!visual.update(|window, cx| shell::is_hidden(window, cx, "extra")));
        assert_eq!(
            visual.update(|window, cx| shell::user_layer_len(window, cx)),
            1
        );
        let before = ui_mark(trace);
        draw(window, &mut app);
        assert!(visual.debug_bounds("CARD-pinned").is_some());
        assert!(visual.debug_bounds("CARD-extra").is_some());
        assert_eq!(toggled_of(trace, before, "toggle_extra"), Some(true));
        assert!(
            diag_messages(trace, log::Level::Error).is_empty(),
            "{:?}",
            diag_messages(trace, log::Level::Error)
        );
    });
}

// A node that stops being empty without any operation, only its view
// notifying, makes its toggle toggled on the next draw.
#[gpui::test]
fn a_toggle_follows_emptiness_that_changes_without_an_operation(cx: &mut TestAppContext) {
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
                json!({"node": "left", "icon": "info"}),
            );
        });
        let window = open_and_draw(&mut app);
        set_empty(&mut app, &views, "left", true);
        let before = ui_mark(trace);
        draw(window, &mut app);
        assert_eq!(toggled_of(trace, before, "toggle_left"), Some(false));
        set_empty(&mut app, &views, "left", false);
        let before = ui_mark(trace);
        draw(window, &mut app);
        assert_eq!(toggled_of(trace, before, "toggle_left"), Some(true));
        assert_eq!(
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| shell::user_layer_len(window, cx))
                .unwrap(),
            0
        );
        assert!(
            diag_messages(trace, log::Level::Error).is_empty(),
            "{:?}",
            diag_messages(trace, log::Level::Error)
        );
    });
}

// After a restore and after a reset, each toggle is toggled exactly as its
// own node is shown, read by the button's ID.
#[gpui::test]
fn each_toggle_follows_its_node_after_restore_and_reset(cx: &mut TestAppContext) {
    captured(cx, |cx, trace| {
        let temp = TempDir::new();
        let layout_path = temp.path().join("data").join("layout.json");
        let place = |app: &mut TestAppContext, host: &shell::Extension| {
            app.update(|cx| {
                host.place_root(cx, "root", "yard.row");
                host.place(cx, "side", "yard.column", "root", "children");
                host.place(cx, "left", "tour.card", "side", "children");
                host.place(cx, "extra", "tour.card", "side", "children");
                host.place(cx, "main", "tour.card", "root", "children");
                host.place(cx, "right", "tour.card", "root", "children");
                for (toggle, node, icon, alone) in [
                    ("toggle_left", "left", "info", true),
                    ("toggle_extra", "extra", "plus", true),
                    ("toggle_right", "right", "check", false),
                ] {
                    host.place_with_props(
                        cx,
                        toggle,
                        "yard.toggle",
                        "root",
                        "children",
                        json!({"node": node, "icon": icon, "alone": alone}),
                    );
                }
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
            click_toggle(&mut visual, "toggle_right");
            assert_eq!(
                visual.update(|window, cx| shell::user_layer_len(window, cx)),
                3
            );
            app.executor()
                .advance_clock(std::time::Duration::from_millis(150));
        }
        {
            let mut app = cx.new_app();
            app.update(|cx| shell::set_layout_file(cx, layout_path.clone()));
            let (host, _views) = extension(&mut app);
            place(&mut app, &host);
            let window = open_and_draw(&mut app);
            let before = ui_mark(trace);
            draw(window, &mut app);
            assert_eq!(toggled_of(trace, before, "toggle_left"), Some(false));
            assert_eq!(toggled_of(trace, before, "toggle_extra"), Some(true));
            assert_eq!(toggled_of(trace, before, "toggle_right"), Some(false));
            gpui::AnyWindowHandle::from(window)
                .update(&mut app, |_, window, cx| host.reset_layout(window, cx))
                .unwrap();
            let before = ui_mark(trace);
            draw(window, &mut app);
            assert_eq!(toggled_of(trace, before, "toggle_left"), Some(true));
            assert_eq!(toggled_of(trace, before, "toggle_extra"), Some(false));
            assert_eq!(toggled_of(trace, before, "toggle_right"), Some(true));
        }
        assert!(
            diag_messages(trace, log::Level::Error).is_empty(),
            "{:?}",
            diag_messages(trace, log::Level::Error)
        );
    });
}
