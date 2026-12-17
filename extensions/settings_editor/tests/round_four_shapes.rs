#![cfg(feature = "dev")]

#[path = "support/contracts.rs"]
mod support;

use gpui::TestAppContext;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use support::Fixture;

#[derive(Default, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Shapes {
    mixed: Value,
    nested: Value,
}
impl yard_settings::Settings for Shapes {
    const KEY: &'static str = "shapes";
}

fn fixture(cx: &mut TestAppContext) -> Fixture {
    Fixture::with(
        cx,
        r#"{"shapes":{"mixed":{"enabled":true,"label":"text"},"nested":{"palette":{"known":"red","extra":"blue"}}}}"#,
        |cx| {
            yard_shell::Extension::new(cx, "shapes")
                .unwrap()
                .register_editable_settings::<Shapes>(cx);
            yard_settings::update_described_schema::<Shapes>(cx, |schema| {
                let properties = schema
                    .as_object_mut()
                    .unwrap()
                    .get_mut("properties")
                    .unwrap();
                properties["mixed"] = json!({"type":"object", "properties":{"enabled":{"type":"boolean"}},"additionalProperties":{"type":"string"}});
                properties["nested"] = json!({"type":"object","properties":{"palette":{"type":"object","properties":{"known":{"type":"string"}},"additionalProperties":{"type":"string"}}},"additionalProperties":false});
                true
            });
        },
    )
}

fn explained_fallback(f: &mut Fixture, field: &str) {
    f.open();
    f.click("settings-nav:app:shapes");
    f.search(field);
    let tree = f.tree();
    assert!(
        tree.nodes
            .iter()
            .any(|(_, n)| n.role() == gpui::Role::Button
                && n.label().is_some_and(|s| s.contains("settings.json"))),
        "{field} needs Edit in settings.json"
    );
    assert!(
        tree.nodes.iter().any(|(_, n)| [n.label(), n.description()]
            .into_iter()
            .flatten()
            .any(|s| s.to_lowercase().contains("developer"))),
        "explain the developer fallback"
    );
    assert!(
        f.visual
            .debug_bounds("value:shapes.mixed:enabled")
            .is_none()
    );
    assert!(
        f.visual
            .debug_bounds("field:shapes.nested.palette.known")
            .is_none()
    );
}

#[gpui::test]
fn mixed_named_and_additional_scalar_schemas_use_explained_fallback(cx: &mut TestAppContext) {
    let mut f = fixture(cx);
    let bytes = f.bytes();
    explained_fallback(&mut f, "mixed");
    assert_eq!(f.bytes(), bytes);
}

#[gpui::test]
fn nested_suggested_key_map_uses_explained_fallback(cx: &mut TestAppContext) {
    let mut f = fixture(cx);
    let bytes = f.bytes();
    explained_fallback(&mut f, "nested");
    assert_eq!(f.bytes(), bytes);
}

#[gpui::test]
fn nested_plain_map_with_explicit_empty_properties_uses_map_controls(cx: &mut TestAppContext) {
    let raw = r#"{"shapes":{"nested":{"palette":{"extra":"blue"}}}}"#;
    let mut f = Fixture::with(cx, raw, |cx| {
        yard_shell::Extension::new(cx, "shapes")
            .unwrap()
            .register_editable_settings::<Shapes>(cx);
        yard_settings::update_described_schema::<Shapes>(cx, |schema| {
            let properties = schema
                .as_object_mut()
                .unwrap()
                .get_mut("properties")
                .unwrap();
            properties["nested"] = json!({
                "type": "object",
                "properties": {
                    "palette": {
                        "type": "object",
                        "properties": {},
                        "additionalProperties": {"type": "string"}
                    }
                },
                "additionalProperties": false
            });
            true
        });
    });
    f.open();
    f.click("settings-nav:app:shapes");
    f.search("nested");
    assert_eq!(f.bytes(), raw.as_bytes(), "rendering must not write");
    let tree = f.tree();
    for text in ["extra", "blue"] {
        assert!(
            tree.nodes.iter().any(|(_, node)| {
                node.role() == gpui::Role::TextInput && node.value() == Some(text)
            }),
            "nested plain map must show the saved key/value {text:?}"
        );
    }
    for selector in [
        "add:shapes.nested.palette",
        "key:shapes.nested.palette:extra",
        "value:shapes.nested.palette:extra",
        "remove:shapes.nested.palette:extra",
    ] {
        assert!(
            f.visual.debug_bounds(selector).is_some(),
            "nested plain map must expose {selector}"
        );
    }
    assert!(
        !tree.nodes.iter().any(|(_, node)| {
            node.role() == gpui::Role::TextInput
                && node
                    .value()
                    .is_some_and(|value| value.starts_with('{') || value.starts_with('['))
        }),
        "nested plain map must not use a raw JSON text input"
    );
    f.edit_with_keyboard("value:shapes.nested.palette:extra", "green");
    assert_eq!(
        f.json(),
        json!({"shapes": {"nested": {"palette": {"extra": "green"}}}}),
        "map edits must save through the nested parent field"
    );
    let published = f
        .visual
        .update(|_, cx| yard_settings::saved_section(cx, "shapes").unwrap());
    assert_eq!(published, f.json()["shapes"]);
}
