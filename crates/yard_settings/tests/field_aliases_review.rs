use gpui::TestAppContext;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::fs;
use yard_settings::{
    Settings, WriteOutcome, get, init, invalid_fields, load, register_described, reset_value,
    write_value,
};

// A combined removal and insertion has no public writer operation.
#[allow(dead_code)]
#[path = "../src/edit.rs"]
mod edit;

#[derive(Default, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Renamed {
    label: String,
}

impl Settings for Renamed {
    const KEY: &'static str = "sample";
    const FIELD_ALIASES: &'static [(&'static str, &'static str)] =
        &[("first", "label"), ("second", "label")];
}

#[test]
fn inserting_a_field_does_not_reuse_an_unrelated_removed_key() {
    let input = br#"{
  "sample": {
    "unrelated": 1, // unrelated note
    "kept": 2
  }
}"#;
    let (document, mut content) = edit::Document::parse(input).unwrap();
    content["sample"] = json!({"kept": 2, "label": "new"});
    let bytes = document
        .apply("sample", Some("label"), Renamed::FIELD_ALIASES, &content)
        .unwrap();
    assert_eq!(edit::parse_object(&bytes).unwrap(), content);
    let text = String::from_utf8(bytes).unwrap();
    assert!(
        text.contains("    // unrelated note\n    \"kept\": 2,\n    \"label\": \"new\""),
        "{text}"
    );
}

#[test]
fn replacing_a_current_value_drops_its_inner_comments_even_when_an_alias_is_removed() {
    let input = br#"{"sample":{"old_cfg":1,"cfg":{"a":/* replaced */1} /* kept */}}"#;
    let (document, mut content) = edit::Document::parse(input).unwrap();
    content["sample"] = json!({"cfg": {"a": 2}});
    let bytes = document
        .apply("sample", Some("cfg"), &[("old_cfg", "cfg")], &content)
        .unwrap();
    assert_eq!(edit::parse_object(&bytes).unwrap(), content);
    let text = String::from_utf8(bytes).unwrap();
    assert!(!text.contains("/* replaced */"), "{text}");
    assert!(text.contains("/* kept */"), "{text}");
}

#[cfg(debug_assertions)]
#[gpui::test]
#[should_panic(expected = "duplicate former name")]
fn duplicate_former_names_are_rejected(cx: &mut TestAppContext) {
    #[derive(Default, Deserialize)]
    struct Duplicate {}
    impl Settings for Duplicate {
        const KEY: &'static str = "duplicate";
        const FIELD_ALIASES: &'static [(&'static str, &'static str)] =
            &[("old", "one"), ("old", "two")];
    }
    cx.update(|cx| {
        init(cx);
        yard_settings::register::<Duplicate>(cx);
    });
}

#[gpui::test]
async fn declared_order_selects_the_saved_value_and_its_position(cx: &mut TestAppContext) {
    let path = std::env::temp_dir().join(format!("yard-alias-order-{}.json", std::process::id()));
    for (before, after) in [("first", "second"), ("second", "first")] {
        for other in [json!("loser"), json!(42)] {
            let value = |name: &str| {
                if name == "first" {
                    json!("winner")
                } else {
                    other.clone()
                }
            };
            let input = format!(
                "{{\"sample\":{{\"{before}\":{},\"kept\":1,\"{after}\":{}}}}}",
                value(before),
                value(after)
            );
            for reset in [false, true] {
                fs::write(&path, &input).unwrap();
                let app = cx.new_app();
                app.update(|cx| {
                    init(cx);
                    load(cx, path.clone());
                    register_described::<Renamed>(cx);
                    assert_eq!(get::<Renamed>(cx).label, "winner", "{input}");
                    assert!(invalid_fields(cx, "sample").is_empty(), "{input}");
                });
                let task = app.update(|cx| {
                    if reset {
                        reset_value(cx, "sample", "label")
                    } else {
                        write_value(cx, "sample", "label", json!("updated"))
                    }
                });
                assert_eq!(task.await, WriteOutcome::Written);
                let text = fs::read_to_string(&path).unwrap();
                let expected = if reset {
                    r#"{"sample":{"kept":1}}"#
                } else if before == "first" {
                    r#"{"sample":{"label":"updated","kept":1}}"#
                } else {
                    r#"{"sample":{"kept":1,"label":"updated"}}"#
                };
                assert_eq!(text, expected, "{input}");
            }
        }
    }
    fs::remove_file(path).unwrap();
}
