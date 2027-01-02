use gpui::{
    AnyWindowHandle, App, AppContext, Empty, TestAppContext, Window, WindowHandle, px, size,
};
use serde_json::json;
use std::{cell::RefCell, rc::Rc};
use yard_layout::{NodeId, Position};
use yard_log_capture::{Trace, TraceGroup};
use yard_shell::{self as shell, Extension, Shell};

yard_log_capture::install_before_main!();

fn has_field(group: &TraceGroup, key: &str, expected: &str) -> bool {
    group
        .fields
        .get(key)
        .is_some_and(|value| value.trim_matches('"') == expected)
}

fn assert_info_in_group(
    trace: &Trace,
    start: usize,
    label: &str,
    group_name: &str,
    fields: &[(&str, &str)],
    text: &str,
) {
    let groups = trace.groups();
    let found = trace.lines()[start..].iter().any(|line| {
        if line.level != tracing::Level::INFO {
            return false;
        }
        let matches_text =
            line.message.contains(text) || line.fields.values().any(|value| value.contains(text));
        if !matches_text {
            return false;
        }
        let Some(group_id) = line.group else {
            return false;
        };
        let Some(group) = groups.iter().find(|group| group.id == group_id) else {
            return false;
        };
        group.name == group_name
            && fields
                .iter()
                .all(|(key, expected)| has_field(group, key, expected))
    });
    assert!(
        found,
        "{label}: expected INFO containing {text:?} in group {group_name} {fields:?}; got lines={:?}, groups={:?}",
        &trace.lines()[start..],
        groups
    );
}

fn assert_group_opened(
    trace: &Trace,
    start_groups: usize,
    label: &str,
    group_name: &str,
    fields: &[(&str, &str)],
) {
    let groups = trace.groups();
    let found = groups[start_groups..].iter().any(|group| {
        group.name == group_name
            && fields
                .iter()
                .all(|(key, expected)| has_field(group, key, expected))
    });
    assert!(
        found,
        "{label}: expected group {group_name} {fields:?}; got {:?}",
        &groups[start_groups..]
    );
}

fn check_no_window_commands(
    window: AnyWindowHandle,
    ext: &Extension,
    cx: &mut TestAppContext,
    trace: &Trace,
    label: &str,
) {
    let mut check = |name: &str,
                     group_name: &str,
                     fields: &[(&str, &str)],
                     call: &mut dyn FnMut(&mut Window, &mut App)| {
        let start = trace.lines().len();
        window.update(cx, |_, window, cx| call(window, cx)).unwrap();
        assert_info_in_group(
            trace,
            start,
            &format!("{label}: {name}"),
            group_name,
            fields,
            "no window",
        );
    };
    check(
        "set_props",
        "layout-op",
        &[("op", "props"), ("node", "a"), ("extension", "tour")],
        &mut |window, cx| ext.set_props(window, cx, "a", json!({ "title": "nope" })),
    );
    check(
        "remove",
        "layout-op",
        &[("op", "remove"), ("node", "a"), ("extension", "tour")],
        &mut |window, cx| ext.remove(window, cx, "a"),
    );
    check(
        "move_node",
        "layout-op",
        &[("op", "move"), ("node", "a"), ("extension", "tour")],
        &mut |window, cx| ext.move_node(window, cx, "a", "root", "children", 1),
    );
    check(
        "move_to",
        "layout-op",
        &[("op", "move"), ("node", "a"), ("extension", "tour")],
        &mut |window, cx| ext.move_to(window, cx, "a", "root", "children", Position::First),
    );
    check(
        "set_hidden(true)",
        "layout-op",
        &[("op", "hide"), ("node", "a"), ("extension", "tour")],
        &mut |window, cx| ext.set_hidden(window, cx, "a", true),
    );
    check(
        "set_hidden(false)",
        "layout-op",
        &[("op", "show"), ("node", "a"), ("extension", "tour")],
        &mut |window, cx| ext.set_hidden(window, cx, "a", false),
    );
    check(
        "set_zoomed",
        "zoom",
        &[("node", "a"), ("extension", "tour")],
        &mut |window, cx| ext.set_zoomed(window, cx, "a"),
    );
    check(
        "zoom_out",
        "zoom-out",
        &[("extension", "tour")],
        &mut |window, cx| ext.zoom_out(window, cx),
    );
}

fn open_plain(cx: &mut TestAppContext) -> AnyWindowHandle {
    let task = cx.update(|cx| cx.open_window(Default::default(), |_, cx| cx.new(|_| Empty)));
    let slot = Rc::new(RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    slot.borrow_mut().take().unwrap().unwrap().into()
}

fn open_shell(cx: &mut TestAppContext) -> WindowHandle<Shell> {
    let task = cx.update(|cx| cx.open_window(Default::default(), shell::new_shell));
    let slot = Rc::new(RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    let window = slot.borrow_mut().take().unwrap().unwrap();
    cx.simulate_window_resize(window.into(), size(px(900.), px(600.)));
    window
}

fn setup(app: &mut TestAppContext) -> Extension {
    app.update(|cx| {
        yard_ui::init(cx);
        let ext = Extension::new(cx, "tour").unwrap();
        ext.register(cx, "tour.panel", &["children"], |_, _, _, cx| {
            cx.new(|_| Empty).into()
        });
        ext.place_root(cx, "root", "yard.row");
        ext.place(cx, "a", "tour.panel", "root", "children");
        ext.place(cx, "b", "tour.panel", "root", "children");
        ext.place(cx, "c", "tour.panel", "root", "children");
        ext
    })
}

fn error_messages(trace: &Trace) -> Vec<String> {
    trace
        .records()
        .into_iter()
        .filter(|record| {
            (record.target.starts_with("yard_shell") || record.target.starts_with("yard_layout"))
                && record.level == log::Level::Error
        })
        .map(|record| record.message)
        .chain(
            trace
                .lines()
                .into_iter()
                .filter(|line| {
                    (line.target.starts_with("yard_shell")
                        || line.target.starts_with("yard_layout"))
                        && line.level == tracing::Level::ERROR
                })
                .map(|line| line.message),
        )
        .collect()
}

#[gpui::test]
fn commands_on_a_window_without_a_shell_log_no_window_and_change_nothing(cx: &mut TestAppContext) {
    yard_log_capture::capture_trace(|trace| {
        let mut app = cx.new_app();
        let ext = setup(&mut app);

        let plain = open_plain(&mut app);
        let before = app.read(shell::default_layout);
        check_no_window_commands(plain, &ext, &mut app, trace, "before any shell window");
        assert_eq!(app.read(shell::default_layout), before);

        let shell_window = open_shell(&mut app);
        AnyWindowHandle::from(shell_window)
            .update(&mut app, |_, window, cx| {
                assert!(!shell::is_hidden(window, cx, "a"));
                assert_eq!(shell::zoomed(window, cx), None);
            })
            .unwrap();
        shell_window
            .update(&mut app, |_, window, _| window.remove_window())
            .unwrap();
        app.run_until_parked();

        check_no_window_commands(plain, &ext, &mut app, trace, "after shell window closed");
        assert_eq!(app.read(shell::default_layout), before);

        let errors = error_messages(trace);
        assert!(errors.is_empty(), "unexpected ERROR logs: {errors:?}");
    });
}

#[gpui::test]
fn commands_on_an_inactive_window_open_their_groups_and_log_refusals_at_info(
    cx: &mut TestAppContext,
) {
    yard_log_capture::capture_logs(|trace| {
        let mut app = cx.new_app();
        let ext = setup(&mut app);

        // Refusals for `hide_at_start` and `zoom_at_start` before any window opens.
        let before_refusals = trace.lines().len();
        app.update(|cx| {
            ext.hide_at_start(cx, "root");
            ext.hide_at_start(cx, "missing");
            ext.zoom_at_start(cx, "root");
            ext.zoom_at_start(cx, "missing");
            ext.hide_at_start(cx, "a");
            ext.zoom_at_start(cx, "a");
        });
        for expected in [
            "the root cannot be hidden or shown",
            "the node is not in the tree",
            "the root already fills the body",
            "the node is hidden or under a hidden node",
        ] {
            let found = trace.lines()[before_refusals..]
                .iter()
                .any(|line| line.level == tracing::Level::INFO && line.message.contains(expected));
            assert!(
                found,
                "expected INFO containing {expected:?}; got {:?}",
                &trace.lines()[before_refusals..]
            );
        }

        let first = open_shell(&mut app);
        let second = open_shell(&mut app);
        second
            .update(&mut app, |_, window, _| window.activate_window())
            .unwrap();
        app.run_until_parked();

        // Once a window was opened, `hide_at_start` and `zoom_at_start` are refused at INFO.
        for (name, call) in [
            (
                "hide_at_start",
                Box::new(|cx: &mut App| ext.hide_at_start(cx, "b")) as Box<dyn FnOnce(&mut App)>,
            ),
            (
                "zoom_at_start",
                Box::new(|cx: &mut App| ext.zoom_at_start(cx, "b")) as Box<dyn FnOnce(&mut App)>,
            ),
        ] {
            let start = trace.lines().len();
            app.update(call);
            let logged_info = trace.lines()[start..]
                .iter()
                .any(|line| line.level == tracing::Level::INFO);
            assert!(
                logged_info,
                "{name} after window opened did not log at INFO: {:?}",
                &trace.lines()[start..]
            );
        }

        let first_any: AnyWindowHandle = first.into();
        let check_group = |app: &mut TestAppContext,
                           name: &str,
                           group_name: &str,
                           fields: &[(&str, &str)],
                           call: &mut dyn FnMut(&mut Window, &mut App)| {
            let start = trace.groups().len();
            first_any
                .update(app, |_, window, cx| call(window, cx))
                .unwrap();
            assert_group_opened(trace, start, name, group_name, fields);
        };

        check_group(
            &mut app,
            "set_props",
            "layout-op",
            &[("op", "props"), ("node", "b"), ("extension", "tour")],
            &mut |window, cx| ext.set_props(window, cx, "b", json!({ "label": "ok" })),
        );
        check_group(
            &mut app,
            "move_node",
            "layout-op",
            &[("op", "move"), ("node", "b"), ("extension", "tour")],
            &mut |window, cx| ext.move_node(window, cx, "b", "root", "children", 2),
        );
        check_group(
            &mut app,
            "move_to",
            "layout-op",
            &[("op", "move"), ("node", "c"), ("extension", "tour")],
            &mut |window, cx| ext.move_to(window, cx, "c", "root", "children", Position::First),
        );
        check_group(
            &mut app,
            "set_hidden(false)",
            "layout-op",
            &[("op", "show"), ("node", "a"), ("extension", "tour")],
            &mut |window, cx| ext.set_hidden(window, cx, "a", false),
        );
        check_group(
            &mut app,
            "set_hidden(true)",
            "layout-op",
            &[("op", "hide"), ("node", "a"), ("extension", "tour")],
            &mut |window, cx| ext.set_hidden(window, cx, "a", true),
        );
        check_group(
            &mut app,
            "set_zoomed",
            "zoom",
            &[("node", "b"), ("extension", "tour")],
            &mut |window, cx| ext.set_zoomed(window, cx, "b"),
        );
        check_group(
            &mut app,
            "zoom_out",
            "zoom-out",
            &[("extension", "tour")],
            &mut |window, cx| ext.zoom_out(window, cx),
        );
        check_group(
            &mut app,
            "remove",
            "layout-op",
            &[("op", "remove"), ("node", "c"), ("extension", "tour")],
            &mut |window, cx| ext.remove(window, cx, "c"),
        );

        let check_refusal =
            |app: &mut TestAppContext,
             name: &str,
             group_name: &str,
             fields: &[(&str, &str)],
             text: &str,
             call: &mut dyn FnMut(&mut Window, &mut App)| {
                let start = trace.lines().len();
                first_any
                    .update(app, |_, window, cx| call(window, cx))
                    .unwrap();
                assert_info_in_group(trace, start, name, group_name, fields, text);
            };

        check_refusal(
            &mut app,
            "hide root",
            "layout-op",
            &[("op", "hide"), ("node", "root"), ("extension", "tour")],
            "the root cannot be hidden or shown",
            &mut |window, cx| ext.set_hidden(window, cx, "root", true),
        );
        check_refusal(
            &mut app,
            "remove root",
            "layout-op",
            &[("op", "remove"), ("node", "root"), ("extension", "tour")],
            "the root cannot be removed",
            &mut |window, cx| ext.remove(window, cx, "root"),
        );
        check_refusal(
            &mut app,
            "props missing",
            "layout-op",
            &[("op", "props"), ("node", "missing"), ("extension", "tour")],
            "the node is not in the tree",
            &mut |window, cx| ext.set_props(window, cx, "missing", json!({ "x": 1 })),
        );
        check_refusal(
            &mut app,
            "move missing",
            "layout-op",
            &[("op", "move"), ("node", "missing"), ("extension", "tour")],
            "the node is not in the tree",
            &mut |window, cx| ext.move_node(window, cx, "missing", "root", "children", 0),
        );
        check_refusal(
            &mut app,
            "move beside ghost",
            "layout-op",
            &[("op", "move"), ("node", "b"), ("extension", "tour")],
            "ghost is not in root.children",
            &mut |window, cx| {
                ext.move_to(
                    window,
                    cx,
                    "b",
                    "root",
                    "children",
                    Position::Before(NodeId::parse("ghost").unwrap()),
                );
            },
        );
        check_refusal(
            &mut app,
            "zoom root",
            "zoom",
            &[("node", "root"), ("extension", "tour")],
            "the root already fills the body",
            &mut |window, cx| ext.set_zoomed(window, cx, "root"),
        );
        check_refusal(
            &mut app,
            "zoom missing",
            "zoom",
            &[("node", "missing"), ("extension", "tour")],
            "the node is not in the tree",
            &mut |window, cx| ext.set_zoomed(window, cx, "missing"),
        );

        let errors = error_messages(trace);
        assert!(errors.is_empty(), "unexpected ERROR logs: {errors:?}");
    });
}
