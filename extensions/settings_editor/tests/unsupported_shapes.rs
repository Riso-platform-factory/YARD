#![cfg(feature = "dev")]

#[path = "support/contracts.rs"]
mod support;

use gpui::TestAppContext;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use support::Fixture;

type NestedStrings = Vec<Vec<String>>;
type ObjectList = Vec<Entry>;
type NestedMap = std::collections::BTreeMap<String, Vec<String>>;

#[derive(Clone, Default, Deserialize, Serialize, JsonSchema)]
struct Entry {
    name: String,
}

#[derive(Clone, Deserialize, Serialize, JsonSchema)]
struct DeepObject {
    matrix: NestedStrings,
}

#[derive(Clone, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Shapes {
    matrix: NestedStrings,
    records: ObjectList,
    mixed: Value,
    map_of_lists: NestedMap,
    deep: DeepObject,
}
impl Default for Shapes {
    fn default() -> Self {
        Self {
            matrix: vec![vec!["one".into()]],
            records: vec![Entry { name: "one".into() }],
            mixed: json!(["text", 42, {"nested":true}]),
            map_of_lists: NestedMap::from([("one".into(), vec!["text".into()])]),
            deep: DeepObject {
                matrix: vec![vec!["one".into()]],
            },
        }
    }
}
impl yard_settings::Settings for Shapes {
    const KEY: &'static str = "shapes";
}

fn assert_fallback(cx: &mut TestAppContext, field: &str, raw_selector: &'static str) {
    let mut f = Fixture::with(cx, "{}", |cx| {
        yard_shell::Extension::new(cx, "shapes")
            .unwrap()
            .register_editable_settings::<Shapes>(cx);
    });
    f.open();
    f.click("settings-nav:app:shapes");
    f.search(field);
    let tree = f.tree();
    assert!(
        tree.nodes
            .iter()
            .any(|(_, n)| n.role() == gpui::Role::Button
                && n.label().is_some_and(|s| s.contains("settings.json"))),
        "unsupported {field} needs the developer Edit in settings.json fallback: {tree:?}"
    );
    assert!(
        tree.nodes.iter().any(|(_, n)| {
            [n.label(), n.description()]
                .into_iter()
                .flatten()
                .any(|text| {
                    let text = text.to_lowercase();
                    text.contains("developer")
                        && (text.contains("unsupported")
                            || text.contains("mixed")
                            || text.contains("nested")
                            || text.contains("complex"))
                })
        }),
        "fallback help must explain why {field} is only editable by developers"
    );
    assert!(
        raw_selector.is_empty() || f.visual.debug_bounds(raw_selector).is_none(),
        "unsupported {field} must not expose a raw JSON text editor"
    );
    assert!(
        !tree
            .nodes
            .iter()
            .any(|(_, n)| n.role() == gpui::Role::TextInput
                && n.value()
                    .is_some_and(|v| v.starts_with('[') || v.starts_with('{'))),
        "unsupported values must never be raw JSON inputs"
    );
    assert_eq!(f.bytes(), b"{}");
}

#[gpui::test]
fn nested_string_list_uses_explained_developer_fallback(cx: &mut TestAppContext) {
    assert_fallback(cx, "matrix", "item:shapes.matrix:0");
}
#[gpui::test]
fn object_list_uses_explained_developer_fallback(cx: &mut TestAppContext) {
    assert_fallback(cx, "records", "item:shapes.records:0");
}
#[gpui::test]
fn mixed_json_value_uses_explained_developer_fallback(cx: &mut TestAppContext) {
    assert_fallback(cx, "mixed", "");
}
#[gpui::test]
fn map_of_lists_uses_explained_developer_fallback(cx: &mut TestAppContext) {
    assert_fallback(cx, "map_of_lists", "value:shapes.map_of_lists:one");
}

#[gpui::test]
fn object_with_unsupported_nested_property_uses_explained_developer_fallback(
    cx: &mut TestAppContext,
) {
    assert_fallback(cx, "deep", "field:shapes.deep.matrix");
}
