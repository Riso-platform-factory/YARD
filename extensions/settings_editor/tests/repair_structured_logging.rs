#[path = "support/structured_schema.rs"]
mod schema;
#[path = "support/contracts.rs"]
mod support;
use gpui::TestAppContext;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use support::Fixture;

type Values = BTreeMap<String, String>;
type Spans = BTreeMap<u64, (String, tracing::Level, Values)>;
#[derive(Default)]
struct Fields(Values);
impl tracing::field::Visit for Fields {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().into(), format!("{value:?}"));
    }
}
#[derive(Debug)]
struct Event {
    level: tracing::Level,
    fields: Values,
    stack: Vec<u64>,
    target: String,
}
#[derive(Default)]
struct Capture {
    spans: Spans,
    stack: Vec<u64>,
    events: Vec<Event>,
    nested_writes: Vec<Vec<u64>>,
}
#[derive(Clone, Default)]
struct Trace(Arc<Mutex<Capture>>);
impl tracing::Subscriber for Trace {
    fn register_callsite(
        &self,
        _: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        tracing::subscriber::Interest::sometimes()
    }
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, a: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        let mut fields = Fields::default();
        a.record(&mut fields);
        let mut c = self.0.lock().unwrap();
        let id = c.spans.len() as u64 + 1;
        if a.metadata().name() == "settings-write" || a.metadata().name() == "settings-reload" {
            let stack = c.stack.clone();
            c.nested_writes.push(stack);
        }
        c.spans.insert(
            id,
            (a.metadata().name().into(), *a.metadata().level(), fields.0),
        );
        tracing::span::Id::from_u64(id)
    }
    fn record(&self, id: &tracing::span::Id, r: &tracing::span::Record<'_>) {
        let mut fields = Fields::default();
        r.record(&mut fields);
        self.0
            .lock()
            .unwrap()
            .spans
            .get_mut(&id.into_u64())
            .unwrap()
            .2
            .extend(fields.0);
    }
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn enter(&self, id: &tracing::span::Id) {
        self.0.lock().unwrap().stack.push(id.into_u64());
    }
    fn exit(&self, id: &tracing::span::Id) {
        assert_eq!(self.0.lock().unwrap().stack.pop(), Some(id.into_u64()));
    }
    fn event(&self, e: &tracing::Event<'_>) {
        let mut fields = Fields::default();
        e.record(&mut fields);
        let mut c = self.0.lock().unwrap();
        let stack = c.stack.clone();
        c.events.push(Event {
            level: *e.metadata().level(),
            fields: fields.0,
            stack,
            target: e.metadata().target().into(),
        });
    }
}
fn keys(fields: &Values) -> Vec<&str> {
    fields.keys().map(String::as_str).collect()
}
#[gpui::test]
fn lifecycle_groups_surround_structured_writes_and_repairs_with_safe_fields(
    cx: &mut TestAppContext,
) {
    let trace = Trace::default();
    tracing::subscriber::with_default(trace.clone(), || {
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
        f.draw(); // validation refusal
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
    });
    let c = trace.0.lock().unwrap();
    assert!(c.stack.is_empty());
    for group in ["settings-editor-change", "settings-repair"] {
        let spans: Vec<_> = c.spans.iter().filter(|(_, s)| s.0 == group).collect();
        assert!(!spans.is_empty(), "missing {group}");
        for (id, (_, level, fields)) in spans {
            assert_eq!(*level, tracing::Level::INFO);
            assert_eq!(keys(fields), ["kind"]);
            let allowed: &[&str] = if group == "settings-repair" {
                &["field", "section"]
            } else {
                &["item", "rename", "add", "draft", "list_action", "remove"]
            };
            assert!(
                allowed
                    .iter()
                    .any(|kind| fields["kind"] == format!("{kind:?}"))
            );
            assert!(
                c.events.iter().any(|e| e.stack.contains(id)),
                "group surrounds result"
            );
        }
        assert!(
            c.nested_writes
                .iter()
                .any(|stack| stack.iter().any(|id| c.spans[id].0 == group)),
            "{group} surrounds actual write/reload work"
        );
    }
    let mut seen = Vec::new();
    for e in &c.events {
        let message = e.fields.get("message").map(String::as_str).unwrap_or("");
        let contract = match message {
            "structured commit completed" => Some((
                "settings-editor-change",
                tracing::Level::DEBUG,
                vec!["count", "kind", "message"],
            )),
            "diagnosed repair targets" => Some((
                "settings-repair",
                tracing::Level::DEBUG,
                vec!["count", "message"],
            )),
            "repair completed"
                if e.fields
                    .get("kind")
                    .is_some_and(|kind| kind == "\"refused\"") =>
            {
                Some((
                    "settings-repair",
                    tracing::Level::INFO,
                    vec!["kind", "message"],
                ))
            }
            "refused" if e.target.contains("structured") => Some((
                "settings-editor-change",
                tracing::Level::INFO,
                vec!["count", "kind", "message"],
            )),
            "repair completed" => Some((
                "settings-repair",
                tracing::Level::DEBUG,
                vec!["count", "kind", "message"],
            )),
            "prepared accessibility nodes" | "recording accessibility nodes" => {
                assert_eq!(e.level, tracing::Level::TRACE);
                assert_eq!(keys(&e.fields), ["count", "message"]);
                seen.push(message);
                None
            }
            _ => None,
        };
        if let Some((group, level, fields)) = contract {
            assert_eq!(e.level, level);
            assert_eq!(keys(&e.fields), fields);
            assert!(
                e.stack.iter().any(|id| c.spans[id].0 == group),
                "event inside {group}"
            );
            if message == "structured commit completed" {
                assert_eq!(e.fields["count"], "1");
                assert!(
                    ["written", "unchanged", "refused"]
                        .iter()
                        .any(|kind| e.fields["kind"] == format!("{kind:?}"))
                );
            }
            if message == "refused" {
                assert_eq!(e.fields["count"], "0");
                assert_eq!(e.fields["kind"], "\"number\"");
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
                    !format!("{:?}", e.fields).contains(secret),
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
    assert!(c.events.iter().any(|e| {
        e.level == tracing::Level::INFO
            && e.fields
                .get("message")
                .is_some_and(|message| message == "repair completed")
    }));
    assert!(seen.contains(&"refused"));
    for outcome in ["written", "refused"] {
        assert!(c.events.iter().any(|e| {
            e.fields
                .get("message")
                .is_some_and(|m| m == "structured commit completed")
                && e.fields.get("kind").is_some_and(|v| v.contains(outcome))
        }));
    }
}
