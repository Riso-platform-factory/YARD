use gpui::TestAppContext;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use yard_settings::WriteOutcome;

yard_log_capture::install_before_main!();

type Content = serde_json::Map<String, Value>;

#[derive(Default, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Sample {
    folders: Vec<String>,
    greeting: String,
}
impl yard_settings::Settings for Sample {
    const KEY: &'static str = "sample";
}

#[gpui::test]
fn duplicate_target_members_refuse_repair_and_write_without_leaks(cx: &mut TestAppContext) {
    let mut failures = Vec::new();
    for (index, (raw, repair)) in [
        (
            r#"{"sample":{},"sample":42,"other":"PRIVATE_DUPLICATE_TEXT"}"#,
            true,
        ),
        (
            r#"{"sample":{"folders":[]},"sample":{"folders":42},"other":"PRIVATE_DUPLICATE_TEXT"}"#,
            true,
        ),
        (
            r#"{"sample":{"greeting":"first"},"sample":{"greeting":"PRIVATE_DUPLICATE_TEXT"}}"#,
            false,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let app = cx.new_app();
        let path = std::env::temp_dir().join(format!(
            "duplicate-target-members-{}-{index}.json",
            std::process::id()
        ));
        std::fs::write(&path, raw).unwrap();
        let outcome = yard_log_capture::capture_logs(|trace| {
            let outcome = {
                let task = app.update(|cx| {
                    yard_settings::init(cx);
                    yard_settings::load(cx, path.clone());
                    yard_settings::register_described::<Sample>(cx);
                    if repair {
                        yard_settings::repair_value(cx, "sample", None)
                    } else {
                        yard_settings::write_value(cx, "sample", "greeting", json!("replacement"))
                    }
                });
                let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
                let out = slot.clone();
                app.update(|cx| {
                    cx.spawn(async move |_| {
                        *out.borrow_mut() = Some(task.await);
                    })
                    .detach();
                });
                app.run_until_parked();
                slot.borrow_mut().take().expect("task did not complete")
            };
            trace.assert_absent(
                &["PRIVATE_DUPLICATE_TEXT"],
                &format!("case {index}: private text in logs"),
            );
            outcome
        });
        let bytes = std::fs::read(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        let disk: Value = serde_json::from_slice(&bytes).unwrap();
        let published = app.read(|cx| {
            let content: Content = ["sample", "other"]
                .into_iter()
                .filter_map(|key| {
                    yard_settings::saved_section(cx, key).map(|value| (key.into(), value))
                })
                .collect();
            Value::Object(content)
        });
        if outcome == WriteOutcome::Written && disk != published {
            failures.push(format!(
                "case {index}: Written disk {disk:?} disagrees with published {published:?}"
            ));
        }
        if !matches!(outcome, WriteOutcome::Refused(_)) {
            failures.push(format!(
                "case {index}: duplicate target accepted: {outcome:?}"
            ));
        }
        if bytes != raw.as_bytes() {
            failures.push(format!("case {index}: refusal changed bytes"));
        }
        if format!("{outcome:?}").contains("PRIVATE_DUPLICATE_TEXT") {
            failures.push(format!("case {index}: private text in refusal"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
