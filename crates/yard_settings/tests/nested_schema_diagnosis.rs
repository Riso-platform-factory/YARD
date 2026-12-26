#[path = "../../../extensions/settings_editor/tests/support/repair_policy.rs"]
mod policy;

use gpui::TestAppContext;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};
use yard_settings::{Settings, get, init, invalid_fields, load, load_policies, register_described};

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Nested {
    background: String,
}

impl Default for Nested {
    fn default() -> Self {
        Self {
            background: "#000000".into(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct NestedProbe {
    nested: Nested,
    greeting: String,
}

impl Settings for NestedProbe {
    const KEY: &'static str = "nested_probe";
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct NestedArray {
    items: Vec<f64>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct NestedArrayProbe {
    nested: NestedArray,
    greeting: String,
}

impl Settings for NestedArrayProbe {
    const KEY: &'static str = "nested_array_probe";
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct MapProbe {
    colors: BTreeMap<String, String>,
    greeting: String,
}

impl Settings for MapProbe {
    const KEY: &'static str = "map_probe";
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct TypedShapesProbe {
    nullable_text: Option<String>,
    numbers: BTreeMap<String, f64>,
    items: Vec<f64>,
    nested: Nested,
}

impl Settings for TypedShapesProbe {
    const KEY: &'static str = "typed_shapes_probe";
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct DeepProbe {
    payload: Value,
}

impl Settings for DeepProbe {
    const KEY: &'static str = "deep_probe";
}

fn temp_settings_path(label: &str) -> std::path::PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "yard-nested-diagnosis-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&dir).unwrap();
    dir.join("settings.json")
}

fn diagnose<T: Settings + Serialize + JsonSchema>(
    cx: &mut TestAppContext,
    saved: Value,
) -> (Vec<String>, std::path::PathBuf) {
    let path = temp_settings_path(T::KEY);
    let bytes = saved.to_string();
    fs::write(&path, &bytes).unwrap();
    let result = cx.update(|cx| {
        init(cx);
        load(cx, path.clone());
        register_described::<T>(cx);
        invalid_fields(cx, T::KEY)
    });
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        bytes,
        "diagnosis never rewrites saved data"
    );
    (result, path)
}

#[gpui::test]
fn diagnoses_wrong_nested_object_property(cx: &mut TestAppContext) {
    let (invalid, path) = diagnose::<NestedProbe>(
        cx,
        json!({"nested_probe": {"nested": {"background": 42}, "greeting": "ok"}}),
    );
    let _ = fs::remove_dir_all(path.parent().unwrap());
    assert_eq!(invalid, ["nested"]);
    cx.read(|cx| {
        assert_eq!(get::<NestedProbe>(cx).greeting, "ok");
        assert_eq!(get::<NestedProbe>(cx).nested, Nested::default());
    });
}

#[gpui::test]
fn diagnoses_wrong_item_below_array_and_object(cx: &mut TestAppContext) {
    let (invalid, path) = diagnose::<NestedArrayProbe>(
        cx,
        json!({"nested_array_probe": {"nested": {"items": [1, "wrong"]}, "greeting": "ok"}}),
    );
    let _ = fs::remove_dir_all(path.parent().unwrap());
    assert_eq!(invalid, ["nested"]);
    cx.read(|cx| {
        assert_eq!(get::<NestedArrayProbe>(cx).greeting, "ok");
        assert_eq!(get::<NestedArrayProbe>(cx).nested, NestedArray::default());
    });
}

#[gpui::test]
fn diagnoses_wrong_additional_map_value(cx: &mut TestAppContext) {
    let (invalid, path) = diagnose::<MapProbe>(
        cx,
        json!({"map_probe": {"colors": {"custom": 42}, "greeting": "ok"}}),
    );
    let _ = fs::remove_dir_all(path.parent().unwrap());
    assert_eq!(invalid, ["colors"]);
    cx.read(|cx| {
        assert_eq!(get::<MapProbe>(cx).greeting, "ok");
        assert!(get::<MapProbe>(cx).colors.is_empty());
    });
}

#[gpui::test]
fn valid_typed_nested_and_array_shapes_are_not_diagnosed_invalid(cx: &mut TestAppContext) {
    for saved in [
        json!({"typed_shapes_probe": {"nullable_text": null}}),
        json!({"typed_shapes_probe": {"nullable_text": "text"}}),
        json!({"typed_shapes_probe": {"numbers": {"x": 1, "y": 2.5}}}),
        json!({"typed_shapes_probe": {"items": [1, 2.5]}}),
        json!({"typed_shapes_probe": {"nested": {"background": "#123456", "extra": false}}}),
    ] {
        let mut app = cx.new_app();
        let (invalid, path) = diagnose::<TypedShapesProbe>(&mut app, saved.clone());
        let _ = fs::remove_dir_all(path.parent().unwrap());
        assert!(
            invalid.is_empty(),
            "valid typed value rejected: {saved}, invalid={invalid:?}"
        );
    }
}

#[test]
fn too_deep_value_finishes_without_stack_overflow() {
    if std::env::var("YARD_BOUNDED_DIAGNOSIS").as_deref() == Ok("deep") {
        let path = temp_settings_path("deep");
        let mut raw = String::from(r#"{"deep_probe":{"payload":"#);
        for _ in 0..160 {
            raw.push_str(r#"{"nested":"#);
        }
        raw.push('1');
        for _ in 0..160 {
            raw.push('}');
        }
        raw.push_str("}}");
        fs::write(&path, &raw).unwrap();
        let cx = TestAppContext::build(gpui::TestDispatcher::new(0), None);
        cx.update(|cx| {
            init(cx);
            load(cx, path.clone());
            register_described::<DeepProbe>(cx);
            let _ = invalid_fields(cx, DeepProbe::KEY);
        });
        let _ = fs::remove_dir_all(path.parent().unwrap());
        return;
    }

    // Isolate unbounded recursion so a failure cannot hang the Cargo test binary.
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "too_deep_value_finishes_without_stack_overflow",
            "--nocapture",
        ])
        .env("YARD_BOUNDED_DIAGNOSIS", "deep")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let start = std::time::Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success(), "deep diagnosis child failed: {status}");
            return;
        }
        if start.elapsed() > Duration::from_secs(5) {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("deep diagnosis exceeded the five-second work bound");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[gpui::test]
fn mixed_policy_diagnosis_ignores_locked_bad_field_and_reports_unlocked_bad_sibling(
    cx: &mut TestAppContext,
) {
    let path = temp_settings_path("mixed-policy");
    let raw = r#"{"theme":{"mode":42,"ui_font_size":"bad","dark":"keep"}}"#;
    fs::write(&path, raw).unwrap();
    cx.update(|cx| {
        init(cx);
        load(cx, path.clone());
        load_policies(cx, &policy::Source);
        register_described::<policy::DarkFirst>(cx);
    });
    cx.read(|cx| {
        assert_eq!(invalid_fields(cx, "theme"), vec!["ui_font_size"]);
        let theme = get::<policy::DarkFirst>(cx);
        assert_eq!(theme.mode, "dark");
        assert_eq!(theme.dark, "keep");
        assert_eq!(theme.ui_font_size, 0);
    });
    assert_eq!(fs::read_to_string(&path).unwrap(), raw);
    let _ = fs::remove_dir_all(path.parent().unwrap());
}
