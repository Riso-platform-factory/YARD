use gpui::{AnyWindowHandle, TestAppContext};
use std::collections::BTreeMap;
use tracing::Level;
use yard_log_capture::{TraceGroup, TraceLine};

yard_log_capture::install_before_main!();

fn field_matches(fields: &BTreeMap<String, String>, key: &str, expected: &str) -> bool {
    fields
        .get(key)
        .is_some_and(|value| value.trim_matches('"') == expected)
}

fn has_group(
    groups: &[TraceGroup],
    parent_name: Option<&str>,
    name: &str,
    fields: &[(&str, &str)],
) -> bool {
    let by_id: BTreeMap<u64, &TraceGroup> = groups.iter().map(|g| (g.id, g)).collect();
    groups.iter().any(|group| {
        group.name == name
            && parent_name.is_none_or(|expected| {
                group
                    .parent
                    .and_then(|id| by_id.get(&id))
                    .is_some_and(|parent| parent.name == expected)
            })
            && fields
                .iter()
                .all(|&(key, value)| field_matches(&group.fields, key, value))
    })
}

fn has_line(
    lines: &[TraceLine],
    groups: &[TraceGroup],
    group_name: &str,
    group_fields: &[(&str, &str)],
    level: Level,
    message: &str,
    fields: &[(&str, &str)],
) -> bool {
    let by_id: BTreeMap<u64, &TraceGroup> = groups.iter().map(|g| (g.id, g)).collect();
    lines.iter().any(|line| {
        let in_group = line
            .group
            .and_then(|id| by_id.get(&id))
            .is_some_and(|group| {
                group.name == group_name
                    && group_fields
                        .iter()
                        .all(|&(key, value)| field_matches(&group.fields, key, value))
            });
        in_group
            && line.level == level
            && line.message == message
            && fields
                .iter()
                .all(|&(key, value)| field_matches(&line.fields, key, value))
    })
}

fn is_observed_target(target: &str) -> bool {
    target.starts_with("yard_shell")
        || target.starts_with("yard_layout")
        || target.starts_with("yard_ui")
        || target.starts_with("window_tour")
}

fn run_child(case: Option<&str>) {
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "title_bar_case_places_three_nodes_after_window_frame",
            "--nocapture",
        ])
        .env("WINDOW_TOUR_TEST_CHILD", case.unwrap_or("unset"));
    match case {
        Some(value) => {
            command.env("WINDOW_TOUR", value);
        }
        None => {
            command.env_remove("WINDOW_TOUR");
        }
    }
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "child {case:?} failed:\n{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[gpui::test]
fn title_bar_case_places_three_nodes_after_window_frame(cx: &mut TestAppContext) {
    let Ok(mode) = std::env::var("WINDOW_TOUR_TEST_CHILD") else {
        run_child(None);
        run_child(Some(""));
        run_child(Some("title-bar"));
        run_child(Some("status-bar"));
        run_child(Some("status-items"));
        run_child(Some("modal-layer"));
        run_child(Some("toasts"));
        run_child(Some("prompts"));
        run_child(Some("unknown"));
        return;
    };

    cx.update(yard_ui::init);

    let (groups, lines, diagnostics) = yard_log_capture::capture_logs(|trace| {
        let ext = cx.update(|cx| {
            yard_shell::bind_default_keys(cx);
            let ext = yard_shell::Extension::new(cx, "window_tour").unwrap();
            window_tour::init(cx, &ext);
            ext
        });
        if matches!(
            mode.as_str(),
            "title-bar"
                | "status-bar"
                | "status-items"
                | "modal-layer"
                | "toasts"
                | "prompts"
                | "unknown"
        ) {
            let window = {
                let __yard_open = cx.update(|cx| {
                    cx.open_window(
                        gpui::WindowOptions {
                            titlebar: Some(yard_ui::titlebar_options("yard")),
                            ..Default::default()
                        },
                        yard_shell::new_shell,
                    )
                });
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
            cx.simulate_window_resize(window.into(), gpui::size(gpui::px(800.), gpui::px(600.)));
            let handle = AnyWindowHandle::from(window);
            handle
                .update(cx, |_, window, cx| {
                    ext.open_page(window, cx, "tour:window_tour")
                })
                .unwrap();
            assert_eq!(
                handle
                    .update(cx, |_, window, cx| yard_shell::open_pages(window, cx))
                    .unwrap(),
                ["tour:window_tour"]
            );
            handle
                .update(cx, |_, window, cx| {
                    window.refresh();
                    let _ = window.draw(cx);
                })
                .unwrap();
            let mut visual = gpui::VisualTestContext::from_window(handle, cx);
            if mode == "prompts" {
                let ask = visual.debug_bounds("ASK-PROMPT").expect("ask button");
                visual.simulate_click(ask.center(), Default::default());
                assert!(visual.has_pending_prompt());
                visual.simulate_prompt_answer("Don't Save");
                visual.run_until_parked();
                assert!(!visual.has_pending_prompt());

                let twice = visual.debug_bounds("ASK-TWICE").expect("ask twice button");
                visual.simulate_click(twice.center(), Default::default());
                assert!(visual.has_pending_prompt());
                visual.simulate_prompt_answer("OK");
                visual.run_until_parked();
                assert!(visual.has_pending_prompt());
                visual.simulate_prompt_answer("No");
                visual.run_until_parked();
                assert!(!visual.has_pending_prompt());
            }
            if mode == "toasts" {
                for selector in ["SHOW-TOAST-info", "SHOW-TOAST-warning", "SHOW-TOAST-error"] {
                    let button = visual.debug_bounds(selector).unwrap();
                    visual.simulate_click(button.center(), Default::default());
                    visual.update(|window, cx| {
                        window.refresh();
                        let _ = window.draw(cx);
                        assert!(yard_shell::has_toast(window, cx));
                    });
                }
                assert!(visual.debug_bounds("TOAST-ACTION").is_none());
                let dismiss = visual.debug_bounds("TOAST-DISMISS").unwrap();
                visual.simulate_click(dismiss.center(), Default::default());
                visual.update(|window, cx| {
                    window.refresh();
                    let _ = window.draw(cx);
                    assert!(yard_shell::has_toast(window, cx));
                });

                let action = visual.debug_bounds("TOAST-ACTION").unwrap();
                visual.simulate_click(action.center(), Default::default());
                visual.update(|window, cx| {
                    window.refresh();
                    let _ = window.draw(cx);
                    assert!(yard_shell::has_toast(window, cx));
                });

                assert!(visual.debug_bounds("TOAST-ACTION").is_none());
                let dismiss = visual.debug_bounds("TOAST-DISMISS").unwrap();
                visual.simulate_click(dismiss.center(), Default::default());
                visual.update(|window, cx| {
                    window.refresh();
                    let _ = window.draw(cx);
                    assert!(!yard_shell::has_toast(window, cx));
                });
            } else if mode == "modal-layer" {
                let card = visual.debug_bounds("window-tour-card").unwrap();
                visual.simulate_click(
                    gpui::point(card.right() - gpui::px(10.), card.bottom() - gpui::px(10.)),
                    Default::default(),
                );
                visual.update(|window, cx| {
                    window.refresh();
                    let _ = window.draw(cx);
                });

                let open = visual.debug_bounds("OPEN-MODAL").expect("open modal");
                visual.simulate_click(open.center(), Default::default());
                visual.update(|window, cx| {
                    window.refresh();
                    let _ = window.draw(cx);
                    assert!(yard_shell::has_modal(window, cx));
                });
                let done = visual.debug_bounds("MODAL-DONE").expect("done button");
                visual.simulate_click(done.center(), Default::default());
                visual.update(|window, cx| {
                    window.refresh();
                    let _ = window.draw(cx);
                    assert!(!yard_shell::has_modal(window, cx));
                });

                let open = visual.debug_bounds("OPEN-MODAL").unwrap();
                visual.simulate_click(open.center(), Default::default());
                visual.update(|window, cx| {
                    window.refresh();
                    let _ = window.draw(cx);
                    assert!(yard_shell::has_modal(window, cx));
                });
                let close = visual.debug_bounds("ICON-Close").expect("close button");
                visual.simulate_click(close.center(), Default::default());
                visual.update(|window, cx| {
                    window.refresh();
                    let _ = window.draw(cx);
                    assert!(!yard_shell::has_modal(window, cx));
                });

                let dimmed = visual
                    .debug_bounds("OPEN-DIMMED-MODAL")
                    .expect("open dimmed modal");
                visual.simulate_click(dimmed.center(), Default::default());
                visual.update(|window, cx| {
                    window.refresh();
                    let _ = window.draw(cx);
                    assert!(yard_shell::has_modal(window, cx));
                });
                visual.simulate_keystrokes("escape");
                visual.update(|window, cx| {
                    window.refresh();
                    let _ = window.draw(cx);
                    assert!(!yard_shell::has_modal(window, cx));
                });
            } else if mode == "unknown" {
                assert!(visual.debug_bounds("window-tour-card").is_none());
                assert!(visual.debug_bounds("yard-item-ping").is_none());
            } else if mode != "prompts" {
                let ping = visual
                    .debug_bounds("yard-item-ping")
                    .expect("ping item is drawn in its bar");
                visual.simulate_click(ping.center(), Default::default());
                if mode == "status-bar" {
                    let before = visual.debug_bounds("window-tour-card").unwrap();
                    let region_before = visual
                        .update(|window, cx| yard_shell::node_bounds(window, cx, "body"))
                        .unwrap();
                    let status_height = visual.debug_bounds("yard-status-bar").unwrap().size.height;
                    let toggle = visual
                        .debug_bounds("STATUS-VISIBILITY")
                        .expect("visibility toggle");
                    assert!(
                        toggle.size.width < before.size.width / 2.,
                        "the toggle keeps its own width"
                    );
                    visual.simulate_click(toggle.center(), Default::default());
                    visual.update(|window, cx| {
                        window.refresh();
                        let _ = window.draw(cx);
                    });
                    assert!(visual.debug_bounds("yard-item-ping").is_none());
                    let region_after = visual
                        .update(|window, cx| yard_shell::node_bounds(window, cx, "body"))
                        .unwrap();
                    assert_eq!(
                        region_after.size.height - region_before.size.height,
                        status_height
                    );
                    assert_eq!(
                        visual.debug_bounds("window-tour-card").unwrap().size.height,
                        before.size.height
                    );
                    visual.simulate_click(toggle.center(), Default::default());
                    visual.update(|window, cx| {
                        window.refresh();
                        let _ = window.draw(cx);
                    });
                    assert!(visual.debug_bounds("yard-item-ping").is_some());
                    assert!(visual.debug_bounds("yard-item-title").is_some());
                    assert_eq!(visual.debug_bounds("window-tour-card").unwrap(), before);
                }
            }
        }
        let lines: Vec<TraceLine> = trace
            .lines()
            .into_iter()
            .filter(|line| is_observed_target(&line.target))
            .collect();
        let diagnostics: Vec<String> = trace
            .records()
            .into_iter()
            .filter(|record| {
                record.target.starts_with("window_tour") || record.target.starts_with("yard_shell")
            })
            .map(|record| format!("{} {}", record.level, record.message))
            .collect();
        (trace.groups(), lines, diagnostics)
    });
    let by_id: BTreeMap<u64, &TraceGroup> = groups.iter().map(|g| (g.id, g)).collect();

    // Every extension creation places the shell's window-frame group first.
    for (name, fields) in [
        (
            "root-place",
            &[("node", "window"), ("component", "yard.window")][..],
        ),
        (
            "node-place",
            &[
                ("node", "title_bar"),
                ("component", "yard.title_bar"),
                ("parent", "window"),
                ("slot", "title_bar"),
            ][..],
        ),
        (
            "node-place",
            &[
                ("node", "body"),
                ("component", "yard.body"),
                ("parent", "window"),
                ("slot", "body"),
            ][..],
        ),
    ] {
        assert!(
            has_group(&groups, Some("window-frame"), name, fields),
            "missing `window-frame > {name} {fields:?}` in {groups:?}"
        );
    }

    match mode.as_str() {
        "unset" | "" => {
            assert!(
                !lines.iter().any(|line| {
                    line.message == "node placed"
                        && field_matches(&line.fields, "extension", "window_tour")
                }),
                "expected no window_tour placements when WINDOW_TOUR={mode:?}, got {lines:?}"
            );
            assert!(
                diagnostics.is_empty(),
                "unexpected diagnostics: {diagnostics:?}"
            );
        }
        "title-bar" => {
            for (group, group_fields, level, message) in [
                (
                    "item-register",
                    &[
                        ("extension", "window_tour"),
                        ("id", "title"),
                        ("bar", "title"),
                        ("side", "left"),
                    ][..],
                    Level::DEBUG,
                    "registered",
                ),
                (
                    "item-register",
                    &[
                        ("extension", "window_tour"),
                        ("id", "ping"),
                        ("bar", "title"),
                        ("side", "right"),
                    ][..],
                    Level::DEBUG,
                    "registered",
                ),
                (
                    "extension-action",
                    &[
                        ("extension", "window_tour"),
                        ("action", "window_tour::Ping"),
                    ][..],
                    Level::INFO,
                    "ping",
                ),
            ] {
                assert!(
                    has_line(&lines, &groups, group, group_fields, level, message, &[]),
                    "missing `{group} {group_fields:?}: {level} {message}` in {lines:#?}"
                );
            }
            assert!(
                diagnostics.is_empty(),
                "unexpected diagnostics: {diagnostics:?}"
            );
        }
        "status-bar" | "status-items" => {
            let root_placed = lines.iter().any(|line| {
                field_matches(&line.fields, "node", "root")
                    && field_matches(&line.fields, "component", "window_tour.card")
            });
            assert!(!root_placed, "a page tour must not claim the root");
            for (group, group_fields, level, message) in [
                (
                    "item-register",
                    &[
                        ("extension", "window_tour"),
                        ("id", "title"),
                        ("bar", "status"),
                        ("side", "left"),
                    ][..],
                    Level::DEBUG,
                    "registered",
                ),
                (
                    "item-register",
                    &[
                        ("extension", "window_tour"),
                        ("id", "ping"),
                        ("bar", "status"),
                        ("side", "right"),
                    ][..],
                    Level::DEBUG,
                    "registered",
                ),
                (
                    "extension-action",
                    &[
                        ("extension", "window_tour"),
                        ("action", "window_tour::Ping"),
                    ][..],
                    Level::INFO,
                    "ping",
                ),
            ] {
                assert!(
                    has_line(&lines, &groups, group, group_fields, level, message, &[]),
                    "missing `{group} {group_fields:?}: {level} {message}` in {lines:#?}"
                );
            }
            assert!(
                diagnostics.is_empty(),
                "unexpected diagnostics: {diagnostics:?}"
            );
        }
        "modal-layer" => {
            assert!(
                lines.iter().any(|line| {
                    field_matches(&line.fields, "page", "tour:window_tour")
                        || line
                            .group
                            .and_then(|id| by_id.get(&id))
                            .is_some_and(|g| field_matches(&g.fields, "page", "tour:window_tour"))
                }),
                "missing tour page opening in {lines:#?}"
            );
            for (name, fields) in [
                ("modal-show", &[("modal", "TourModal")][..]),
                ("modal-show", &[("modal", "DimmedTourModal")][..]),
                (
                    "modal-hide",
                    &[("modal", "TourModal"), ("reason", "dismiss-event")][..],
                ),
                (
                    "modal-hide",
                    &[("modal", "DimmedTourModal"), ("reason", "escape")][..],
                ),
            ] {
                assert!(
                    has_group(&groups, None, name, fields),
                    "missing `{name} {fields:?}` in {groups:#?}"
                );
            }
            assert_eq!(
                lines
                    .iter()
                    .filter(|line| line.level == Level::INFO && line.message == "modal closed")
                    .count(),
                2,
                "expected two `modal closed` lines (Done and Close) in {lines:#?}"
            );
            assert!(
                lines
                    .iter()
                    .any(|line| line.message.contains("focus restored")),
                "missing `focus restored` in {lines:#?}"
            );
            assert!(
                lines
                    .iter()
                    .any(|line| field_matches(&line.fields, "dimmed", "false")),
                "missing non-dimmed draw trace in {lines:#?}"
            );
            assert!(
                lines
                    .iter()
                    .any(|line| field_matches(&line.fields, "dimmed", "true")),
                "missing dimmed draw trace in {lines:#?}"
            );
            assert!(
                diagnostics.is_empty(),
                "unexpected diagnostics: {diagnostics:?}"
            );
        }
        "toasts" => {
            for (name, fields) in [
                ("toast-show", &[("kind", "info")][..]),
                (
                    "toast-enqueue",
                    &[("kind", "warning"), ("waiting", "1")][..],
                ),
                ("toast-enqueue", &[("kind", "error"), ("waiting", "2")][..]),
                ("toast-show", &[("kind", "warning")][..]),
                ("toast-show", &[("kind", "error")][..]),
                (
                    "toast-hide",
                    &[("kind", "info"), ("reason", "dismiss-button")][..],
                ),
                (
                    "toast-hide",
                    &[("kind", "warning"), ("reason", "dismiss-button")][..],
                ),
                ("toast-action", &[("kind", "error")][..]),
                ("toast-hide", &[("kind", "error"), ("reason", "action")][..]),
            ] {
                assert!(
                    has_group(&groups, None, name, fields),
                    "missing `{name} {fields:?}` in {groups:?}"
                );
            }
            let show_error = groups
                .iter()
                .find(|g| g.name == "toast-show" && field_matches(&g.fields, "kind", "error"))
                .expect("missing toast-show kind=\"error\"");
            let show_warning = groups
                .iter()
                .find(|g| g.name == "toast-show" && field_matches(&g.fields, "kind", "warning"))
                .expect("missing toast-show kind=\"warning\"");
            assert!(
                show_error.order < show_warning.order,
                "expected toast-show kind=\"error\" before toast-show kind=\"warning\" in {groups:?}"
            );
            assert!(
                groups.iter().all(|g| {
                    !g.fields.values().any(|v| v.contains("Retry"))
                        && !field_matches(&g.fields, "reason", "replaced")
                }) && lines.iter().all(|line| {
                    !line.message.contains("Retry")
                        && !line.fields.values().any(|v| v.contains("Retry"))
                        && !field_matches(&line.fields, "reason", "replaced")
                }),
                "toast logs omit the action label and replacement reason"
            );
            let retry: Vec<_> = lines
                .iter()
                .filter(|line| line.level == Level::INFO && line.message == "retry clicked")
                .collect();
            assert_eq!(retry.len(), 1);
            assert_eq!(
                retry[0]
                    .group
                    .and_then(|id| by_id.get(&id))
                    .map(|g| g.name.as_str()),
                Some("toast-action")
            );
            assert!(
                diagnostics.is_empty(),
                "unexpected diagnostics: {diagnostics:?}"
            );
        }
        "prompts" => {
            assert!(
                lines.iter().any(|line| {
                    field_matches(&line.fields, "page", "tour:window_tour")
                        || line
                            .group
                            .and_then(|id| by_id.get(&id))
                            .is_some_and(|g| field_matches(&g.fields, "page", "tour:window_tour"))
                }),
                "missing tour page opening in {lines:#?}"
            );
            for fields in [
                &[("level", "warning"), ("buttons", "3"), ("default", "0")][..],
                &[("level", "info"), ("buttons", "1"), ("default", "0")][..],
                &[("level", "info"), ("buttons", "2"), ("default", "0")][..],
            ] {
                assert!(
                    groups.iter().any(|group| {
                        group.name == "prompt"
                            && group.fields.len() == fields.len()
                            && fields
                                .iter()
                                .all(|&(key, value)| field_matches(&group.fields, key, value))
                    }),
                    "missing `prompt {fields:?}` in {groups:#?}"
                );
            }
            for (group_fields, level, answer) in [
                (
                    &[("level", "warning"), ("buttons", "3"), ("default", "0")][..],
                    Level::DEBUG,
                    "1",
                ),
                (
                    &[("level", "warning"), ("buttons", "3"), ("default", "0")][..],
                    Level::INFO,
                    "1",
                ),
                (
                    &[("level", "info"), ("buttons", "1"), ("default", "0")][..],
                    Level::DEBUG,
                    "0",
                ),
                (
                    &[("level", "info"), ("buttons", "1"), ("default", "0")][..],
                    Level::INFO,
                    "0",
                ),
                (
                    &[("level", "info"), ("buttons", "2"), ("default", "0")][..],
                    Level::DEBUG,
                    "1",
                ),
                (
                    &[("level", "info"), ("buttons", "2"), ("default", "0")][..],
                    Level::INFO,
                    "1",
                ),
            ] {
                assert!(
                    has_line(
                        &lines,
                        &groups,
                        "prompt",
                        group_fields,
                        level,
                        "answered",
                        &[("answer", answer)],
                    ),
                    "missing `prompt {group_fields:?}: {level} answered answer={answer}` in {lines:#?}"
                );
            }
            assert!(
                diagnostics.is_empty(),
                "unexpected diagnostics: {diagnostics:?}"
            );
        }
        "unknown" => {
            assert_eq!(
                diagnostics.len(),
                1,
                "expected one warning: {diagnostics:?}"
            );
            assert!(
                diagnostics[0].starts_with("WARN ")
                    && diagnostics[0].contains("unknown")
                    && diagnostics[0].contains(
                        "title-bar, status-bar, status-items, modal-layer, toasts, prompts"
                    ),
                "unexpected diagnostic: {}",
                diagnostics[0]
            );
        }
        other => panic!("unexpected mode {other}"),
    }
}
