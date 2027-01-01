use gpui::TestAppContext;
use yard_log_capture::{TraceGroup, TraceLine};

yard_log_capture::install_before_main!();

fn group_label(group: &TraceGroup) -> String {
    let mut s = format!("{} {}", group.level, group.name);
    for (k, v) in &group.fields {
        use std::fmt::Write;
        write!(s, " {k}={v}").unwrap();
    }
    s.replace('"', "")
}

fn stack_label(groups: &[TraceGroup], group_id: Option<u64>) -> String {
    let mut parts = Vec::new();
    let mut cur = group_id;
    while let Some(id) = cur {
        let Some(g) = groups.iter().find(|g| g.id == id) else {
            break;
        };
        parts.push(group_label(g));
        cur = g.parent;
    }
    if parts.is_empty() {
        return String::from("none");
    }
    parts.reverse();
    parts.join(" > ")
}

fn line_label(groups: &[TraceGroup], line: &TraceLine) -> String {
    let mut s = format!(
        "{}: {} message={}",
        stack_label(groups, line.group),
        line.level,
        line.message
    );
    for (k, v) in &line.fields {
        use std::fmt::Write;
        write!(s, " {k}={v}").unwrap();
    }
    s.replace('"', "")
}

/// The innermost group enclosing `line`, or "" when no group is open.
fn group_of(line: &str) -> &str {
    line.split_once(": ")
        .and_then(|(stack, _)| stack.rsplit(" > ").next())
        .unwrap_or("")
}

/// Every group enclosing `line`, outermost first, joined by " > ".
fn stack_of(line: &str) -> &str {
    line.split_once(": ").map(|(stack, _)| stack).unwrap_or("")
}

/// The spans ever created whose name starts with `prefix`, quotes stripped.
fn spans_named(trace: &yard_log_capture::Trace, prefix: &str) -> Vec<String> {
    trace
        .groups()
        .iter()
        .map(group_label)
        .filter(|span| span.starts_with(prefix))
        .collect()
}

/// The menus the application's composition root gives the startup: the
/// application's own menu and `View` with the shell's actions.
fn menus() -> Vec<gpui::Menu> {
    vec![
        gpui::Menu::new("yard").items(vec![gpui::MenuItem::action("Quit yard", yard_shell::Quit)]),
        gpui::Menu::new("View").items(vec![
            gpui::MenuItem::action("Zoom", yard_shell::ToggleZoom),
            gpui::MenuItem::action("Hide Node", yard_shell::Hide),
            gpui::MenuItem::separator(),
            gpui::MenuItem::action("Select Next Tab", yard_shell::SelectNextTab),
            gpui::MenuItem::action("Select Previous Tab", yard_shell::SelectPreviousTab),
            gpui::MenuItem::separator(),
            gpui::MenuItem::action("Focus Left", yard_shell::FocusLeft),
            gpui::MenuItem::action("Focus Right", yard_shell::FocusRight),
            gpui::MenuItem::action("Focus Up", yard_shell::FocusUp),
            gpui::MenuItem::action("Focus Down", yard_shell::FocusDown),
        ]),
    ]
}

// `yard::Quit`'s key: `cmd-q` on macOS, `ctrl-q` elsewhere.
#[cfg(target_os = "macos")]
const QUIT_KEY: &str = "cmd-q";
#[cfg(not(target_os = "macos"))]
const QUIT_KEY: &str = "ctrl-q";

#[gpui::test]
fn the_shell_logs_menus_set_keys_bind_and_app_quit(cx: &mut TestAppContext) {
    cx.update(yard_ui::init);
    let mut bound_keys = 0;
    let prior_bindings = cx.read(|cx| yard_keymap::binding_specs(cx).len());
    let (groups, lines, records) = yard_log_capture::capture_logs(|trace| {
        {
            // The startup binds the default keys and handles `Quit` in
            // `app-init`, and sets the menus after the extensions run, inside
            // `app-startup`.
            let _startup = tracing::info_span!("app-startup").entered();
            cx.update(|cx| {
                {
                    let _init = tracing::info_span!("app-init").entered();
                    yard_shell::bind_default_keys(cx);
                    bound_keys = yard_keymap::binding_specs(cx).len() - prior_bindings;
                    yard_shell::handle_quit(cx);
                }
                {
                    let _load = tracing::info_span!("extensions-load").entered();
                }
                yard_shell::set_menus(cx, menus());
            });
        }
        cx.update(|cx| cx.dispatch_action(&yard_shell::Quit));
        assert_eq!(
            spans_named(trace, "INFO app-quit").len(),
            1,
            "`Quit` with no window opens `app-quit` once"
        );
        let window = {
            let __yard_open = cx
                .update(|cx| cx.open_window(gpui::WindowOptions::default(), yard_shell::new_shell));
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
            .update(cx, |_, window, _| window.activate_window())
            .unwrap();
        cx.update(|cx| {
            assert_eq!(
                cx.active_window(),
                Some(window.into()),
                "the shell window is the active window"
            )
        });
        window
            .update(cx, |_, window, cx| {
                window.dispatch_action(Box::new(yard_shell::Quit), cx)
            })
            .unwrap();
        assert_eq!(
            spans_named(trace, "INFO app-quit").len(),
            2,
            "`Quit` with a window open opens `app-quit` once more"
        );
        let groups = trace.groups();
        let lines = trace
            .lines()
            .into_iter()
            .filter(|l| l.target.starts_with("yard_shell") && l.level != tracing::Level::TRACE)
            .map(|l| line_label(&groups, &l))
            .collect::<Vec<_>>();
        let records = trace
            .records()
            .into_iter()
            .filter(|r| r.target.starts_with("yard"))
            .collect::<Vec<_>>();
        (groups, lines, records)
    });
    let spans: Vec<String> = groups.iter().map(group_label).collect();
    for g in groups
        .iter()
        .filter(|g| matches!(g.name.as_str(), "menus-set" | "keys-bind" | "app-quit"))
    {
        assert!(g.entered, "`{}` must be entered: {g:#?}", g.name);
    }
    // `menus-set{count}` opens once inside `app-startup`, after
    // `extensions-load`, with one `menu` line per menu: `index` and `items`,
    // the number of its items, separators included.
    let menus_group = "INFO menus-set count=2";
    assert_eq!(
        spans.iter().filter(|span| **span == menus_group).count(),
        1,
        "one `{menus_group}` group in {spans:#?}"
    );
    let loaded = spans
        .iter()
        .position(|span| span.starts_with("INFO extensions-load"))
        .expect("the `extensions-load` group");
    let set = spans
        .iter()
        .position(|span| span.as_str() == menus_group)
        .expect("the `menus-set` group");
    assert!(
        loaded < set,
        "`menus-set` comes after `extensions-load` in {spans:#?}"
    );
    let menus_stack = format!("INFO app-startup > {menus_group}");
    let inside: Vec<&str> = lines
        .iter()
        .map(String::as_str)
        .filter(|line| group_of(line) == menus_group)
        .collect();
    assert_eq!(inside.len(), 2, "lines inside `{menus_group}`: {lines:#?}");
    for (index, items) in [("index=0", "items=1"), ("index=1", "items=10")] {
        assert_eq!(
            inside
                .iter()
                .filter(|line| {
                    stack_of(line) == menus_stack
                        && line.contains(": DEBUG")
                        && line.contains(index)
                        && line.contains(items)
                        && line.contains("message=menu")
                })
                .count(),
            1,
            "`{menus_group}` must log `menu` for {index} with {items} once in {inside:#?}"
        );
    }
    // `keys-bind` counts one more key, and its `bound` line for `yard::Quit`
    // names no key context.
    let keys_group = format!("INFO keys-bind count={bound_keys}");
    assert_eq!(
        spans.iter().filter(|span| **span == keys_group).count(),
        1,
        "one `{keys_group}` group in {spans:#?}"
    );
    let keys_stack = format!("INFO app-startup > INFO app-init > {keys_group}");
    let inside: Vec<&str> = lines
        .iter()
        .map(String::as_str)
        .filter(|line| group_of(line) == keys_group.as_str())
        .collect();
    assert_eq!(
        inside.len(),
        bound_keys,
        "lines inside `{keys_group}`: {lines:#?}"
    );
    let quit: Vec<&str> = inside
        .iter()
        .filter(|line| {
            stack_of(line) == keys_stack
                && line.contains(": DEBUG")
                && line.contains(QUIT_KEY)
                && line.contains("Quit")
                && line.contains("message=bound")
        })
        .copied()
        .collect();
    assert_eq!(quit.len(), 1, "one `bound` line for `Quit` in {inside:#?}");
    assert!(
        !quit[0].contains("Shell") && !quit[0].contains("ModalLayer"),
        "the `Quit` binding names no key context: {}",
        quit[0]
    );
    assert!(
        !lines
            .iter()
            .any(|line| line.contains(": ERROR") || line.contains(": WARN")),
        "nothing at ERROR or WARN in {lines:#?}"
    );
    assert!(
        records.is_empty(),
        "unexpected diagnostic record in {records:#?}"
    );
}
