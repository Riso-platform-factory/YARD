#[path = "support/structured_schema.rs"]
mod schema;
#[path = "support/contracts.rs"]
mod support;
use gpui::TestAppContext;
use support::Fixture;
use yard_log_capture::{TraceGroup, group_and_descendants};

yard_log_capture::install_before_main!();

fn clean(value: &str) -> &str {
    value.trim_matches('"')
}

fn ancestor_named(groups: &[TraceGroup], group_id: Option<u64>, name: &str) -> bool {
    let Some(group_id) = group_id else {
        return false;
    };
    groups
        .iter()
        .any(|g| g.name == name && group_and_descendants(groups, g.id).contains(&group_id))
}

#[gpui::test]
fn lifecycle_groups_surround_structured_writes_and_repairs_with_safe_fields(
    cx: &mut TestAppContext,
) {
    yard_log_capture::capture_logs(|trace| {
        let mut f = Fixture::new(
            cx,
            r#"{"sample":{"colours":{"PRIVATE_KEY_87":"PRIVATE_VALUE_12"}}}"#,
        );
        f.open();
        f.click("settings-nav:app:sample");
        f.edit_with_keyboard("item:sample.folders:0", "PRIVATE_ITEM_35");
        f.focus("item:sample.folders:0");
        f.visual.simulate_keystrokes(support::ALL);
        f.visual.simulate_keystrokes("backspace");
        f.visual.simulate_keystrokes("enter");
        f.draw();
        f.focus("move-down:sample.folders:0");
        f.visual.simulate_keystrokes("enter");
        f.draw();
        f.focus("remove:sample.colours:PRIVATE_KEY_87");
        f.visual.simulate_keystrokes("enter");
        f.draw();
        let mut app = cx.new_app();
        let mut repair = Fixture::new(
            &mut app,
            r#"{"sample":{"folders":42,"greeting":"PRIVATE_REPAIR_99"}}"#,
        );
        repair.open();
        repair.click("settings-nav:app:sample");
        let settle_visual =
            |visual: &mut gpui::VisualTestContext,
             task: gpui::Task<yard_settings::WriteOutcome>| {
                let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
                let out = slot.clone();
                visual.update(|_, cx| {
                    cx.spawn(async move |_| {
                        *out.borrow_mut() = Some(task.await);
                    })
                    .detach();
                });
                visual.run_until_parked();
                slot.borrow_mut().take().expect("task did not complete")
            };
        let task = repair
            .visual
            .update(|_, cx| yard_settings::repair_value(cx, "sample", Some("folders")));
        assert_eq!(
            settle_visual(&mut repair.visual, task),
            yard_settings::WriteOutcome::Written
        );
        let task = repair
            .visual
            .update(|_, cx| yard_settings::repair_value(cx, "sample", None));
        assert_eq!(
            settle_visual(&mut repair.visual, task),
            yard_settings::WriteOutcome::Unchanged
        );
        let mut refused_app = cx.new_app();
        let mut refused = Fixture::new(&mut refused_app, r#"{"sample":{"folders":42}}"#);
        refused.open();
        std::fs::remove_file(&refused.path).unwrap();
        std::fs::create_dir(&refused.path).unwrap();
        let task = refused
            .visual
            .update(|_, cx| yard_settings::repair_value(cx, "sample", None));
        assert!(matches!(
            settle_visual(&mut refused.visual, task),
            yard_settings::WriteOutcome::Refused(_)
        ));
        let mut numeric_app = cx.new_app();
        let mut numeric = Fixture::with(&mut numeric_app, "{}", schema::register);
        numeric.open();
        numeric.click("settings-nav:app:schema_probe");
        numeric.edit_with_keyboard("item:schema_probe.numbers:0", "101");

        let groups = trace.groups();
        let lines = trace.lines();
        for group_name in ["settings-editor-change", "settings-repair"] {
            let matching: Vec<_> = groups.iter().filter(|g| g.name == group_name).collect();
            assert!(!matching.is_empty(), "missing {group_name}");
            for span in &matching {
                assert_eq!(span.level, tracing::Level::INFO);
                assert!(span.entered, "{group_name} must be entered");
                assert_eq!(
                    span.fields.keys().map(String::as_str).collect::<Vec<_>>(),
                    ["kind"]
                );
                let allowed: &[&str] = if group_name == "settings-repair" {
                    &["field", "section"]
                } else {
                    &["item", "rename", "add", "draft", "list_action", "remove"]
                };
                assert!(
                    allowed
                        .iter()
                        .any(|kind| clean(&span.fields["kind"]) == *kind)
                );
                let subtree = group_and_descendants(&groups, span.id);
                assert!(
                    lines
                        .iter()
                        .any(|e| e.group.is_some_and(|id| subtree.contains(&id))),
                    "group surrounds result"
                );
            }
            assert!(
                groups.iter().any(|g| {
                    (g.name == "settings-write" || g.name == "settings-reload")
                        && ancestor_named(&groups, g.parent, group_name)
                }),
                "{group_name} surrounds actual write/reload work"
            );
        }

        let mut seen = Vec::new();
        for e in &lines {
            let message = e.message.as_str();
            let contract = match message {
                "structured commit completed" => Some((
                    "settings-editor-change",
                    tracing::Level::DEBUG,
                    vec!["count", "kind"],
                )),
                "diagnosed repair targets" => {
                    Some(("settings-repair", tracing::Level::DEBUG, vec!["count"]))
                }
                "repair completed"
                    if e.fields
                        .get("kind")
                        .is_some_and(|kind| clean(kind) == "refused") =>
                {
                    Some(("settings-repair", tracing::Level::INFO, vec!["kind"]))
                }
                "refused" if e.target.contains("structured") => Some((
                    "settings-editor-change",
                    tracing::Level::INFO,
                    vec!["count", "kind"],
                )),
                "repair completed" => Some((
                    "settings-repair",
                    tracing::Level::DEBUG,
                    vec!["count", "kind"],
                )),
                "prepared accessibility nodes" | "recording accessibility nodes" => {
                    assert_eq!(e.level, tracing::Level::TRACE);
                    assert_eq!(
                        e.fields.keys().map(String::as_str).collect::<Vec<_>>(),
                        ["count"]
                    );
                    seen.push(message);
                    None
                }
                _ => None,
            };
            if let Some((group_name, level, fields)) = contract {
                assert_eq!(e.level, level);
                assert_eq!(
                    e.fields.keys().map(String::as_str).collect::<Vec<_>>(),
                    fields
                );
                assert!(
                    ancestor_named(&groups, e.group, group_name),
                    "event inside {group_name}"
                );
                if message == "structured commit completed" {
                    assert_eq!(clean(&e.fields["count"]), "1");
                    assert!(
                        ["written", "unchanged", "refused"]
                            .iter()
                            .any(|kind| clean(&e.fields["kind"]) == *kind)
                    );
                }
                if message == "refused" {
                    assert_eq!(clean(&e.fields["count"]), "0");
                    assert_eq!(clean(&e.fields["kind"]), "number");
                }
                seen.push(message);
            }
            if e.target.starts_with("settings_editor")
                || e.target.starts_with("yard_ui::a11y_producer")
                || message.contains("repair")
            {
                for secret in [
                    "PRIVATE_KEY_87",
                    "PRIVATE_VALUE_12",
                    "PRIVATE_ITEM_35",
                    "PRIVATE_REPAIR_99",
                    support::ERROR,
                ] {
                    assert!(
                        !format!("{:?}", e.fields).contains(secret) && !e.message.contains(secret),
                        "private field or announcement in {e:?}"
                    );
                }
            }
        }
        for message in [
            "structured commit completed",
            "diagnosed repair targets",
            "repair completed",
            "prepared accessibility nodes",
            "recording accessibility nodes",
        ] {
            assert!(seen.contains(&message), "exercise {message}");
        }
        assert!(
            lines
                .iter()
                .any(|e| e.level == tracing::Level::INFO && e.message == "repair completed")
        );
        assert!(seen.contains(&"refused"));
        for outcome in ["written", "refused"] {
            assert!(lines.iter().any(|e| {
                e.message == "structured commit completed"
                    && e.fields
                        .get("kind")
                        .is_some_and(|v| clean(v).contains(outcome))
            }));
        }
    });
}
