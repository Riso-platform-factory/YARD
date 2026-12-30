use gpui::TestAppContext;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_settings::{
    PolicyRead, PolicySource, Settings, WriteOutcome, WriteRefusal, debug_write_count,
    described_sections, edit, get, init, invalid_fields, is_managed, json_schema, load,
    load_policies, register, register_described, repair_value, reset_value, watch, write_value,
};

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-settings-field-aliases-{label}-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).ok(); // best-effort test cleanup
    }
}

fn settle<T: 'static>(cx: &TestAppContext, task: gpui::Task<T>) -> T {
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            *out.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    slot.borrow_mut().take().expect("task did not complete")
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Aliased {
    label: String,
    count: u32,
    enabled: bool,
}

impl Default for Aliased {
    fn default() -> Self {
        Self {
            label: "default-label".into(),
            count: 5,
            enabled: true,
        }
    }
}

impl Settings for Aliased {
    const KEY: &'static str = "aliased";
    const FIELD_ALIASES: &'static [(&'static str, &'static str)] =
        &[("old_label", "label"), ("legacy_count", "count")];
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct ThemeAliased {
    mode: String,
    accent: String,
}

impl Default for ThemeAliased {
    fn default() -> Self {
        Self {
            mode: "system".into(),
            accent: "blue".into(),
        }
    }
}

impl Settings for ThemeAliased {
    const KEY: &'static str = "theme";
    const FIELD_ALIASES: &'static [(&'static str, &'static str)] = &[("old_mode", "mode")];
}

struct ThemeModePolicy;

impl PolicySource for ThemeModePolicy {
    fn name(&self) -> &'static str {
        "field-alias-test"
    }

    fn read(&self) -> PolicyRead {
        PolicyRead::Loaded(BTreeMap::from([("ThemeMode".into(), json!("dark"))]))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Plain {
    value: String,
}

impl Default for Plain {
    fn default() -> Self {
        Self {
            value: "plain-default".into(),
        }
    }
}

impl Settings for Plain {
    const KEY: &'static str = "plain";
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
#[allow(dead_code)]
struct Chained {
    c: String,
}

impl Settings for Chained {
    const KEY: &'static str = "chained";
    const FIELD_ALIASES: &'static [(&'static str, &'static str)] = &[("a", "b"), ("b", "c")];
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
#[allow(dead_code)]
struct SelfAliased {
    a: String,
}

impl Settings for SelfAliased {
    const KEY: &'static str = "self_aliased";
    const FIELD_ALIASES: &'static [(&'static str, &'static str)] = &[("a", "a")];
}

#[gpui::test]
fn old_key_alone_loads_into_new_field(cx: &mut TestAppContext) {
    let temp = TempDir::new("old-alone");
    let path = temp.path().join("settings.json");
    fs::write(
        &path,
        serde_json::to_vec(&json!({
            "aliased": {
                "old_label": "from-old",
                "legacy_count": 42
            }
        }))
        .unwrap(),
    )
    .unwrap();

    // Plain register path.
    let cx = &cx.new_app();
    cx.update(|cx| {
        init(cx);
        load(cx, path.clone());
        register::<Aliased>(cx);
        assert_eq!(
            get::<Aliased>(cx),
            &Aliased {
                label: "from-old".into(),
                count: 42,
                enabled: true,
            }
        );
    });

    // Described (per-field decoding) path.
    let cx = &cx.new_app();
    cx.update(|cx| {
        init(cx);
        load(cx, path);
        register_described::<Aliased>(cx);
        assert_eq!(
            get::<Aliased>(cx),
            &Aliased {
                label: "from-old".into(),
                count: 42,
                enabled: true,
            }
        );
        assert!(invalid_fields(cx, "aliased").is_empty());
    });
}

#[gpui::test]
fn both_old_and_new_keys_prefer_new_key(cx: &mut TestAppContext) {
    let temp = TempDir::new("both-keys");
    for (name, body) in [
        (
            "old_then_new",
            r#"{"aliased": {"old_label": "old", "label": "new", "legacy_count": 1, "count": 9}}"#,
        ),
        (
            "new_then_old",
            r#"{"aliased": {"label": "new", "old_label": "old", "count": 9, "legacy_count": 1}}"#,
        ),
    ] {
        let path = temp.path().join(format!("{name}.json"));
        fs::write(&path, body).unwrap();

        let cx = &cx.new_app();
        cx.update(|cx| {
            init(cx);
            load(cx, path.clone());
            register::<Aliased>(cx);
            assert_eq!(get::<Aliased>(cx).label, "new", "{name} register");
            assert_eq!(get::<Aliased>(cx).count, 9, "{name} register");
        });

        let cx = &cx.new_app();
        cx.update(|cx| {
            init(cx);
            load(cx, path);
            register_described::<Aliased>(cx);
            assert_eq!(get::<Aliased>(cx).label, "new", "{name} described");
            assert_eq!(get::<Aliased>(cx).count, 9, "{name} described");
            assert!(invalid_fields(cx, "aliased").is_empty(), "{name}");
        });
    }
}

#[gpui::test]
fn managed_policy_on_new_field_wins_over_old_key(cx: &mut TestAppContext) {
    let temp = TempDir::new("managed-policy");
    let path = temp.path().join("settings.json");
    fs::write(
        &path,
        serde_json::to_vec(&json!({
            "theme": {
                "old_mode": "light",
                "accent": "green"
            }
        }))
        .unwrap(),
    )
    .unwrap();

    let cx = &cx.new_app();
    cx.update(|cx| {
        init(cx);
        load(cx, path);
        load_policies(cx, &ThemeModePolicy);
        register_described::<ThemeAliased>(cx);
        assert!(is_managed(cx, "theme", "mode"));
        assert_eq!(get::<ThemeAliased>(cx).mode, "dark");
        assert_eq!(get::<ThemeAliased>(cx).accent, "green");
    });

    let write_task = cx.update(|cx| write_value(cx, "theme", "mode", json!("light")));
    assert_eq!(
        settle(cx, write_task),
        WriteOutcome::Refused(WriteRefusal::Managed)
    );
    let reset_task = cx.update(|cx| reset_value(cx, "theme", "mode"));
    assert_eq!(
        settle(cx, reset_task),
        WriteOutcome::Refused(WriteRefusal::Managed)
    );
    cx.read(|cx| assert_eq!(get::<ThemeAliased>(cx).mode, "dark"));
}

#[gpui::test]
fn wrong_value_under_old_key_skips_only_that_field_and_repair_drops_it(cx: &mut TestAppContext) {
    let temp = TempDir::new("wrong-old-value");
    let path = temp.path().join("settings.json");
    fs::write(
        &path,
        serde_json::to_vec(&json!({
            "aliased": {
                "old_label": 123,
                "count": 9
            }
        }))
        .unwrap(),
    )
    .unwrap();

    let cx = &cx.new_app();
    cx.update(|cx| {
        init(cx);
        load(cx, path.clone());
        register_described::<Aliased>(cx);
        assert_eq!(
            get::<Aliased>(cx),
            &Aliased {
                label: "default-label".into(),
                count: 9,
                enabled: true,
            }
        );
        assert_eq!(invalid_fields(cx, "aliased"), vec!["old_label".to_owned()]);
    });

    let repair = cx.update(|cx| repair_value(cx, "aliased", Some("old_label")));
    assert_eq!(settle(cx, repair), WriteOutcome::Written);

    let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["aliased"], json!({ "count": 9 }));
    cx.read(|cx| {
        assert!(invalid_fields(cx, "aliased").is_empty());
        assert_eq!(get::<Aliased>(cx).label, "default-label");
        assert_eq!(get::<Aliased>(cx).count, 9);
    });
}

#[gpui::test]
fn reading_and_reloading_with_old_key_never_writes_the_file(cx: &mut TestAppContext) {
    let temp = TempDir::new("read-only");
    let path = temp.path().join("settings.json");
    let original = concat!(
        "{\n",
        "  \"aliased\": {\n",
        "    // user comment\n",
        "    \"old_label\": \"legacy\",\n",
        "    \"count\": 7\n",
        "  }\n",
        "}\n",
    );
    fs::write(&path, original).unwrap();

    let cx = &cx.new_app();
    cx.update(|cx| {
        init(cx);
        load(cx, path.clone());
        register_described::<Aliased>(cx);
        watch(cx);
        assert_eq!(get::<Aliased>(cx).label, "legacy");
        assert_eq!(get::<Aliased>(cx).count, 7);
    });

    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();

    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    cx.read(|cx| assert_eq!(debug_write_count(cx), 0));
}

#[gpui::test]
fn writing_new_field_removes_old_key_and_preserves_comments(cx: &mut TestAppContext) {
    let temp = TempDir::new("write-replaces-old");

    // Only old key present, LF and CRLF, comments above/below/on siblings.
    for (eol_name, eol) in [("lf", "\n"), ("crlf", "\r\n")] {
        let input = format!(
            "{{{eol}  \"aliased\": {{{eol}    \"count\": 9, // keep count{eol}    // above field{eol}    \"old_label\": \"legacy\",{eol}    // below field{eol}    \"enabled\": false // keep enabled{eol}  }}{eol}}}{eol}"
        );
        let path = temp.path().join(format!("only_old_{eol_name}.json"));
        fs::write(&path, &input).unwrap();
        let cx = &cx.new_app();
        cx.update(|cx| {
            init(cx);
            load(cx, path.clone());
            register_described::<Aliased>(cx);
        });
        let task = cx.update(|cx| write_value(cx, "aliased", "label", json!("fresh")));
        assert_eq!(settle(cx, task), WriteOutcome::Written, "{eol_name}");

        let actual = fs::read_to_string(&path).unwrap();
        assert!(
            !actual.contains("old_label"),
            "{eol_name}: old key left behind:\n{actual}"
        );
        for kept in [
            format!("    \"count\": 9, // keep count{eol}"),
            format!("    // above field{eol}"),
            format!("    // below field{eol}"),
            format!("    \"enabled\": false // keep enabled{eol}"),
        ] {
            assert!(
                actual.contains(&kept),
                "{eol_name}: missing {kept:?} in:\n{actual:?}"
            );
        }
        let parsed = edit::parse_object(actual.as_bytes()).unwrap();
        assert_eq!(
            parsed["aliased"],
            json!({ "count": 9, "enabled": false, "label": "fresh" }),
            "{eol_name}"
        );
        cx.read(|cx| {
            assert_eq!(
                get::<Aliased>(cx),
                &Aliased {
                    label: "fresh".into(),
                    count: 9,
                    enabled: false,
                },
                "{eol_name}"
            );
        });
    }

    // Inline comment on the old key's line stays byte for byte.
    let inline_input = concat!(
        "{\n",
        "  \"aliased\": {\n",
        "    \"count\": 9, // keep count\n",
        "    \"old_label\": \"legacy\", // inline comment\n",
        "    \"enabled\": false\n",
        "  }\n",
        "}\n",
    );
    let inline_path = temp.path().join("inline.json");
    fs::write(&inline_path, inline_input).unwrap();
    let cx = &cx.new_app();
    cx.update(|cx| {
        init(cx);
        load(cx, inline_path.clone());
        register_described::<Aliased>(cx);
    });
    let task = cx.update(|cx| write_value(cx, "aliased", "label", json!("fresh")));
    assert_eq!(settle(cx, task), WriteOutcome::Written);
    let actual = fs::read_to_string(&inline_path).unwrap();
    assert!(
        !actual.contains("old_label"),
        "old key left behind:\n{actual}"
    );
    assert!(
        actual.contains("// keep count\n"),
        "sibling comment lost:\n{actual}"
    );
    assert!(
        actual.contains("// inline comment"),
        "inline comment lost:\n{actual}"
    );
    let parsed = edit::parse_object(actual.as_bytes()).unwrap();
    assert_eq!(parsed["aliased"]["label"], json!("fresh"));
    assert_eq!(parsed["aliased"]["count"], json!(9));
    assert_eq!(parsed["aliased"]["enabled"], json!(false));

    // Both old and new keys present: writing new updates new and removes old.
    let both_input = concat!(
        "{\n",
        "  \"aliased\": {\n",
        "    // header comment\n",
        "    \"old_label\": \"legacy\",\n",
        "    \"label\": \"current\",\n",
        "    \"count\": 9\n",
        "  }\n",
        "}\n",
    );
    let both_path = temp.path().join("both.json");
    fs::write(&both_path, both_input).unwrap();
    let cx = &cx.new_app();
    cx.update(|cx| {
        init(cx);
        load(cx, both_path.clone());
        register_described::<Aliased>(cx);
    });
    let task = cx.update(|cx| write_value(cx, "aliased", "label", json!("updated")));
    assert_eq!(settle(cx, task), WriteOutcome::Written);
    let actual = fs::read_to_string(&both_path).unwrap();
    assert!(
        !actual.contains("old_label"),
        "old key left behind:\n{actual}"
    );
    assert!(
        actual.contains("    // header comment\n"),
        "comment lost:\n{actual}"
    );
    let parsed = edit::parse_object(actual.as_bytes()).unwrap();
    assert_eq!(parsed["aliased"], json!({ "label": "updated", "count": 9 }));
    cx.read(|cx| assert_eq!(get::<Aliased>(cx).label, "updated"));
}

#[gpui::test]
fn resetting_new_field_removes_old_and_new_keys_to_default(cx: &mut TestAppContext) {
    let temp = TempDir::new("reset-removes-both");
    for (name, input) in [
        (
            "only_old",
            concat!(
                "{\n",
                "  \"aliased\": {\n",
                "    // keep this comment\n",
                "    \"old_label\": \"legacy\",\n",
                "    \"count\": 9\n",
                "  }\n",
                "}\n",
            ),
        ),
        (
            "old_and_new",
            concat!(
                "{\n",
                "  \"aliased\": {\n",
                "    // keep this comment\n",
                "    \"old_label\": \"legacy\",\n",
                "    \"label\": \"current\",\n",
                "    \"count\": 9\n",
                "  }\n",
                "}\n",
            ),
        ),
    ] {
        let path = temp.path().join(format!("{name}.json"));
        fs::write(&path, input).unwrap();
        let cx = &cx.new_app();
        cx.update(|cx| {
            init(cx);
            load(cx, path.clone());
            register_described::<Aliased>(cx);
        });

        let task = cx.update(|cx| reset_value(cx, "aliased", "label"));
        assert_eq!(settle(cx, task), WriteOutcome::Written, "{name}");

        let actual = fs::read_to_string(&path).unwrap();
        assert!(
            !actual.contains("old_label"),
            "{name}: old key left behind:\n{actual}"
        );
        assert!(
            actual.contains("    // keep this comment\n"),
            "{name}: comment lost:\n{actual}"
        );
        let parsed = edit::parse_object(actual.as_bytes()).unwrap();
        assert_eq!(parsed["aliased"], json!({ "count": 9 }), "{name}");
        cx.read(|cx| {
            assert_eq!(get::<Aliased>(cx).label, "default-label", "{name}");
            assert_eq!(get::<Aliased>(cx).count, 9, "{name}");
        });

        // Reloading into a fresh store confirms the default persists.
        let cx = &cx.new_app();
        cx.update(|cx| {
            init(cx);
            load(cx, path);
            register_described::<Aliased>(cx);
            assert_eq!(get::<Aliased>(cx).label, "default-label", "{name} reload");
            assert_eq!(get::<Aliased>(cx).count, 9, "{name} reload");
        });
    }
}

#[gpui::test]
fn schema_lists_only_new_field_names(cx: &mut TestAppContext) {
    let temp = TempDir::new("schema");
    let path = temp.path().join("settings.json");
    let cx = &cx.new_app();
    cx.update(|cx| {
        init(cx);
        load(cx, path);
        register_described::<Aliased>(cx);

        let schema = json_schema(cx);
        let props = schema["properties"]["aliased"]["properties"]
            .as_object()
            .expect("aliased schema properties");
        assert!(props.contains_key("label"));
        assert!(props.contains_key("count"));
        assert!(props.contains_key("enabled"));
        assert!(!props.contains_key("old_label"));
        assert!(!props.contains_key("legacy_count"));
        assert!(props["label"].get("deprecated").is_none());

        let described = described_sections(cx);
        let section = described
            .iter()
            .find(|s| s.key == "aliased")
            .expect("described aliased section");
        let section_props = section.schema["properties"]
            .as_object()
            .expect("described schema properties");
        assert!(section_props.contains_key("label"));
        assert!(!section_props.contains_key("old_label"));
        assert!(!section_props.contains_key("legacy_count"));
    });
}

#[gpui::test]
fn type_without_aliases_has_empty_field_aliases(cx: &mut TestAppContext) {
    assert!(Plain::FIELD_ALIASES.is_empty());
    let temp = TempDir::new("plain");
    let path = temp.path().join("settings.json");
    fs::write(&path, r#"{"plain": {"value": "custom"}}"#).unwrap();
    let cx = &cx.new_app();
    cx.update(|cx| {
        init(cx);
        load(cx, path);
        register_described::<Plain>(cx);
        assert_eq!(get::<Plain>(cx).value, "custom");
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
#[should_panic]
fn chained_aliases_panic_on_register(cx: &mut TestAppContext) {
    let temp = TempDir::new("chained");
    let path = temp.path().join("settings.json");
    let cx = &cx.new_app();
    cx.update(|cx| {
        init(cx);
        load(cx, path);
        register::<Chained>(cx);
    });
}

#[cfg(debug_assertions)]
#[gpui::test]
#[should_panic]
fn self_alias_panics_on_register(cx: &mut TestAppContext) {
    let temp = TempDir::new("self-alias");
    let path = temp.path().join("settings.json");
    let cx = &cx.new_app();
    cx.update(|cx| {
        init(cx);
        load(cx, path);
        register::<SelfAliased>(cx);
    });
}
