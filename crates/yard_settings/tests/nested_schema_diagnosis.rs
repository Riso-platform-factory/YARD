use gpui::TestAppContext;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use yard_settings::Settings;

#[derive(Default, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Probe {
    payload: Value,
}
impl Settings for Probe {
    const KEY: &'static str = "diagnosis_probe";
}

fn diagnose(cx: &mut TestAppContext, schema: Value, payload: Value) -> Vec<String> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "s44-diagnosis-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("settings.json");
    let bytes = json!({"diagnosis_probe":{"payload":payload}}).to_string();
    std::fs::write(&path, &bytes).unwrap();
    let result = cx.update(|cx| {
        yard_settings::init(cx);
        yard_settings::load(cx, path.clone());
        yard_settings::register::<Probe>(cx);
        yard_settings::describe_with_schema::<Probe>(cx, |root| {
            if let Some(definitions) = schema.get("definitions") {
                root.insert("definitions".into(), definitions.clone());
            }
            root.as_object_mut().unwrap().get_mut("properties").unwrap()["payload"] = schema;
        });
        yard_settings::invalid_fields(cx, Probe::KEY)
    });
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        bytes,
        "diagnosis never rewrites saved data"
    );
    std::fs::remove_dir_all(dir).unwrap();
    result
}

fn invalid(cx: &mut TestAppContext, schema: Value, value: Value) {
    assert_eq!(
        diagnose(cx, schema, value),
        ["payload"],
        "diagnose the owning field at any depth"
    );
}

#[gpui::test]
fn diagnoses_wrong_nested_object_property(cx: &mut TestAppContext) {
    invalid(
        cx,
        json!({"type":"object","properties":{"background":{"type":"string"}}}),
        json!({"background":42}),
    );
}
#[gpui::test]
fn diagnoses_wrong_pattern_property_scope(cx: &mut TestAppContext) {
    invalid(
        cx,
        json!({"type":"object","patternProperties":{"^\\[.*\\]$":{"type":"object","additionalProperties":{"type":"string"}}}}),
        json!({"[One Dark]":42}),
    );
}
#[gpui::test]
fn diagnoses_wrong_additional_map_value(cx: &mut TestAppContext) {
    invalid(
        cx,
        json!({"type":"object","additionalProperties":{"type":"string"}}),
        json!({"custom":42}),
    );
}
#[gpui::test]
fn diagnoses_wrong_item_below_array_and_object(cx: &mut TestAppContext) {
    invalid(
        cx,
        json!({"type":"object","properties":{"items":{"type":"array","items":{"type":"number"}}}}),
        json!({"items":[1, "wrong"]}),
    );
}
#[gpui::test]
fn diagnoses_value_matching_no_anyof_branch(cx: &mut TestAppContext) {
    invalid(
        cx,
        json!({"anyOf":[{"type":"string"},{"type":"number"}]}),
        json!([true]),
    );
}
#[gpui::test]
fn diagnoses_value_matching_no_oneof_branch(cx: &mut TestAppContext) {
    invalid(
        cx,
        json!({"oneOf":[{"type":"boolean"},{"type":"object"}]}),
        json!(42),
    );
}

#[gpui::test]
fn diagnoses_value_outside_union_enum_branches(cx: &mut TestAppContext) {
    invalid(
        cx,
        json!({"anyOf":[{"enum":["one"]},{"enum":[2]}]}),
        json!(true),
    );
}

#[gpui::test]
fn valid_shapes_are_never_diagnosed_invalid(cx: &mut TestAppContext) {
    for (schema, value) in [
        (json!({}), json!({"any":[null,1,"text"]})),
        (json!({"type":["null","string"]}), Value::Null),
        (json!({"type":["null","string"]}), json!("text")),
        (json!({"type":"number"}), json!(42)),
        (json!({"type":"integer"}), json!(42.0)),
        (json!({"type":"boolean"}), json!(false)),
        (
            json!({"type":"array","items":{"type":"number"}}),
            json!([1, 2.5]),
        ),
        (
            json!({"type":"object","properties":{"known":{"type":"string"}}}),
            json!({"known":"yes","extra":false}),
        ),
        (
            json!({"type":"object","additionalProperties":true}),
            json!({"extra":[true]}),
        ),
        (
            json!({"type":"object","additionalProperties":{"type":"number"}}),
            json!({"x":1}),
        ),
        (
            json!({"anyOf":[{"type":"string"},{"type":"number"}]}),
            json!(2),
        ),
        (
            json!({"anyOf":[{"enum":["one"]},{"enum":[2]}]}),
            json!("one"),
        ),
        (
            json!({"anyOf":[{"type":"null"},{"type":"object"}]}),
            Value::Null,
        ),
        (
            json!({"oneOf":[{"type":"string"},{"type":"boolean"}]}),
            json!(true),
        ),
        (
            json!({"type":"object","patternProperties":{"^\\[.*\\]$":{"type":"object","additionalProperties":{"type":"string"}}}}),
            json!({"[One Dark]":{"background":"#123456"}}),
        ),
    ] {
        let mut app = cx.new_app();
        assert!(
            diagnose(&mut app, schema.clone(), value.clone()).is_empty(),
            "allowed value rejected: schema={schema}, value={value}"
        );
    }
}

#[gpui::test]
fn unevaluated_numeric_constraints_cannot_make_oneof_invalid(cx: &mut TestAppContext) {
    assert!(
        diagnose(
            cx,
            json!({"oneOf":[{"type":"number","minimum":0},{"type":"number","maximum":-1}]}),
            json!(1)
        )
        .is_empty()
    );
}
#[gpui::test]
fn nullable_oneof_with_length_branches_accepts_every_string(cx: &mut TestAppContext) {
    for value in [Value::Null, json!(""), json!("a"), json!("a long string")] {
        let mut app = cx.new_app();
        assert!(diagnose(&mut app, json!({"oneOf":[{"type":"null"},{"type":"string","minLength":1},{"type":"string","maxLength":0}]}), value.clone()).is_empty(), "allowed string or null rejected: {value}");
    }
}
#[gpui::test]
fn two_matching_oneof_branches_are_allowed(cx: &mut TestAppContext) {
    assert!(
        diagnose(
            cx,
            json!({"oneOf":[{"type":"number"},{"type":"integer"}]}),
            json!(1)
        )
        .is_empty()
    );
}
#[gpui::test]
fn distinct_large_integer_constants_do_not_make_union_invalid(cx: &mut TestAppContext) {
    assert!(
        diagnose(
            cx,
            json!({"oneOf":[{"const":9007199254740992u64},{"const":9007199254740993u64}]}),
            json!(9007199254740993u64)
        )
        .is_empty()
    );
}
#[gpui::test]
fn distinct_large_integer_enum_value_is_invalid(cx: &mut TestAppContext) {
    invalid(
        cx,
        json!({"enum":[9007199254740992u64]}),
        json!(9007199254740993u64),
    );
}
#[gpui::test]
fn integer_and_integral_float_compare_equally(cx: &mut TestAppContext) {
    for (schema, value) in [
        (json!({"const":1}), json!(1.0)),
        (json!({"enum":[1.0]}), json!(1)),
    ] {
        let mut app = cx.new_app();
        assert!(diagnose(&mut app, schema, value).is_empty());
    }
}

fn bounded_diagnosis(case: &str, test_name: &str) {
    if std::env::var("S44_BOUNDED_DIAGNOSIS").as_deref() == Ok(case) {
        let mut cx = TestAppContext::build(gpui::TestDispatcher::new(0), None);
        let schema = if case == "cycle" {
            json!({"$ref":"#/definitions/loop","definitions":{"loop":{"allOf":[{"$ref":"#/definitions/loop"},{"$ref":"#/definitions/loop"}]}}})
        } else {
            let mut schema = json!(false);
            for _ in 0..160 {
                schema = json!({"allOf":[schema]});
            }
            schema
        };
        assert!(
            diagnose(&mut cx, schema, json!(1)).is_empty(),
            "bounded-out schemas are conservatively valid"
        );
        return;
    }
    // Isolate unbounded recursion so a failure cannot hang the Cargo test binary.
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test_name, "--nocapture"])
        .env("S44_BOUNDED_DIAGNOSIS", case)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let start = std::time::Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success(), "{case} diagnosis child failed: {status}");
            return;
        }
        if start.elapsed() > std::time::Duration::from_secs(5) {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("{case} diagnosis exceeded the five-second work bound");
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}
#[test]
fn branching_reference_cycle_finishes_with_valid() {
    bounded_diagnosis("cycle", "branching_reference_cycle_finishes_with_valid");
}
#[test]
fn too_deep_schema_finishes_with_valid() {
    bounded_diagnosis("deep", "too_deep_schema_finishes_with_valid");
}

#[gpui::test]
fn ecma_digit_property_pattern_does_not_reject_arabic_indic_key(cx: &mut TestAppContext) {
    assert!(diagnose(cx,
        json!({"type":"object","patternProperties":{"^\\d+$":false},"additionalProperties":true}),
        json!({"١":1})).is_empty(), "ECMA digit classes are ASCII; skipping an unreadable pattern must also preserve this valid key");
}

#[gpui::test]
fn ecma_non_digit_pattern_accepts_arabic_indic_digit(cx: &mut TestAppContext) {
    assert!(
        diagnose(cx, json!({"type":"string","pattern":"^\\D$"}), json!("١")).is_empty(),
        "U+0661 is not an ECMA ASCII digit, so this string is valid even if the pattern is skipped"
    );
}

#[gpui::test]
fn ecma_word_pattern_is_ascii_or_is_skipped_consistently(cx: &mut TestAppContext) {
    let schema = json!({"type":"string","pattern":"^\\w+$"});
    let mut ascii = cx.new_app();
    assert!(diagnose(&mut ascii, schema.clone(), json!("ASCII_12")).is_empty());
    let mut control = cx.new_app();
    let nonword = diagnose(&mut control, schema.clone(), json!("!"));
    let accented = diagnose(cx, schema, json!("é"));
    // If this exact pattern is skipped, both are valid. If it is evaluated,
    // both are non-word characters under ECMA 262 and must be diagnosed alike.
    assert_eq!(
        accented, nonword,
        "the same word pattern must either apply ASCII semantics to both values or skip both; Unicode word semantics are forbidden"
    );
}

#[gpui::test]
fn explicit_ascii_digit_pattern_accepts_digits(cx: &mut TestAppContext) {
    assert!(
        diagnose(
            cx,
            json!({"type":"string","pattern":"^[0-9]+$"}),
            json!("12")
        )
        .is_empty()
    );
}

#[gpui::test]
fn explicit_ascii_digit_pattern_rejects_nondigit(cx: &mut TestAppContext) {
    invalid(
        cx,
        json!({"type":"string","pattern":"^[0-9]+$"}),
        json!("1a"),
    );
}

#[gpui::test]
fn ecma_nonword_boundaries_accept_accented_nonword(cx: &mut TestAppContext) {
    assert!(
        diagnose(
            cx,
            json!({"type":"string","pattern":"^\\Bé\\B$"}),
            json!("é")
        )
        .is_empty(),
        "ECMA ASCII word boundaries classify é as non-word; skipping an unreadable pattern also preserves it"
    );
}
