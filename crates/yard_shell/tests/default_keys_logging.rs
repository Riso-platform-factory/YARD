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

#[cfg(target_os = "macos")]
const BINDINGS: &[(&str, &str)] = &[
    ("shift-escape", "ToggleZoom"),
    ("cmd-}", "SelectNextTab"),
    ("alt-cmd-right", "SelectNextTab"),
    ("cmd-{", "SelectPreviousTab"),
    ("alt-cmd-left", "SelectPreviousTab"),
    ("cmd-k cmd-left", "FocusLeft"),
    ("cmd-k cmd-right", "FocusRight"),
    ("cmd-k cmd-up", "FocusUp"),
    ("cmd-k cmd-down", "FocusDown"),
    ("cmd-=", "IncreaseInterfaceSize"),
    ("cmd-+", "IncreaseInterfaceSize"),
    ("cmd--", "DecreaseInterfaceSize"),
    ("cmd-0", "ResetInterfaceSize"),
    ("escape", "Dismiss"),
    ("cmd-q", "Quit"),
    ("cmd-shift-n", "NewWindow"),
    ("cmd-z", "Undo"),
    ("cmd-shift-z", "Redo"),
];

#[cfg(not(target_os = "macos"))]
const BINDINGS: &[(&str, &str)] = &[
    ("shift-escape", "ToggleZoom"),
    ("ctrl-pagedown", "SelectNextTab"),
    ("ctrl-pageup", "SelectPreviousTab"),
    ("ctrl-k ctrl-left", "FocusLeft"),
    ("ctrl-k ctrl-right", "FocusRight"),
    ("ctrl-k ctrl-up", "FocusUp"),
    ("ctrl-k ctrl-down", "FocusDown"),
    ("ctrl-=", "IncreaseInterfaceSize"),
    ("ctrl-+", "IncreaseInterfaceSize"),
    ("ctrl--", "DecreaseInterfaceSize"),
    ("ctrl-0", "ResetInterfaceSize"),
    ("escape", "Dismiss"),
    ("ctrl-q", "Quit"),
    ("ctrl-shift-n", "NewWindow"),
    ("ctrl-z", "Undo"),
    ("ctrl-y", "Redo"),
    ("ctrl-shift-z", "Redo"),
];

#[gpui::test]
fn bind_default_keys_logs_a_keys_bind_group_with_a_debug_line_per_binding(cx: &mut TestAppContext) {
    let (groups, lines) = yard_log_capture::capture_logs(|trace| {
        // The startup binds the default keys inside `app-init`.
        let _group = tracing::info_span!("app-init").entered();
        cx.update(yard_shell::bind_default_keys);
        let groups = trace.groups();
        let lines = trace
            .lines()
            .into_iter()
            .filter(|l| l.target.starts_with("yard_shell") && l.level != tracing::Level::TRACE)
            .map(|l| line_label(&groups, &l))
            .collect::<Vec<_>>();
        (groups, lines)
    });
    let count = cx.read(|cx| yard_keymap::binding_specs(cx).len());
    let group = format!("INFO keys-bind count={count}");
    let spans: Vec<String> = groups.iter().map(group_label).collect();
    assert_eq!(
        spans.iter().filter(|span| **span == group).count(),
        1,
        "one `{group}` group in {spans:#?}"
    );
    let keys_bind = groups
        .iter()
        .find(|g| group_label(g) == group)
        .expect("keys-bind group");
    assert!(keys_bind.entered, "`keys-bind` must be entered");
    let stack = format!("INFO app-init > {group}");
    let inside: Vec<&str> = lines
        .iter()
        .map(String::as_str)
        .filter(|line| group_of(line) == group)
        .collect();
    assert_eq!(inside.len(), count, "lines inside `{group}`: {lines:#?}");
    for (keys, action) in BINDINGS {
        assert_eq!(
            inside
                .iter()
                .filter(|line| {
                    stack_of(line) == stack
                        && line.contains(": DEBUG")
                        && line.contains(keys)
                        && line.contains(action)
                        && line.contains(if *action == "Dismiss" {
                            "ModalLayer"
                        } else if *action == "Quit" {
                            ""
                        } else {
                            "Shell"
                        })
                })
                .count(),
            1,
            "`{group}` must name {keys} for {action} once in {inside:#?}"
        );
    }
    assert!(
        !lines.iter().any(|line| line.contains(": ERROR")),
        "unexpected error in {lines:#?}"
    );
}
