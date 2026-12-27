use gpui::TestAppContext;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use yard_settings::{
    PolicyRead, PolicySource, Settings, WriteOutcome, WriteRefusal, get, init, is_managed, load,
    load_policies, register_described, reset, reset_value, watch, write, write_value,
};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-settings-policy-{}-{}-{nanos:x}",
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
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Clone)]
struct FakePolicySource {
    name: &'static str,
    state: Arc<Mutex<PolicyRead>>,
    reads: Arc<AtomicUsize>,
}

impl FakePolicySource {
    fn loaded(entries: impl IntoIterator<Item = (&'static str, Value)>) -> Self {
        let map = entries
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect();
        Self::new("fake", PolicyRead::Loaded(map))
    }

    fn missing() -> Self {
        Self::new("fake", PolicyRead::Missing)
    }

    fn unreadable(reason: &'static str) -> Self {
        Self::new("fake", PolicyRead::Unreadable(reason))
    }

    fn new(name: &'static str, state: PolicyRead) -> Self {
        Self {
            name,
            state: Arc::new(Mutex::new(state)),
            reads: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn set(&self, state: PolicyRead) {
        *self.state.lock().unwrap() = state;
    }

    fn read_count(&self) -> usize {
        self.reads.load(Ordering::SeqCst)
    }
}

impl PolicySource for FakePolicySource {
    fn name(&self) -> &'static str {
        self.name
    }

    fn read(&self) -> PolicyRead {
        self.reads.fetch_add(1, Ordering::SeqCst);
        self.state.lock().unwrap().clone()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum ThemeMode {
    #[default]
    System,
    Dark,
    Light,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Theme {
    mode: ThemeMode,
    dark: String,
    light: String,
    ui_font_size: Option<f32>,
    color_customizations: Value,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            mode: ThemeMode::System,
            dark: "One Dark".into(),
            light: "One Light".into(),
            ui_font_size: None,
            color_customizations: json!({}),
        }
    }
}

impl Settings for Theme {
    const KEY: &'static str = "theme";
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Network {
    proxy: Option<String>,
}

impl Settings for Network {
    const KEY: &'static str = "network";
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Updates {
    automatic: bool,
}

impl Default for Updates {
    fn default() -> Self {
        Self { automatic: true }
    }
}

impl Settings for Updates {
    const KEY: &'static str = "updates";
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
struct Extensions(BTreeMap<String, Value>);

impl Settings for Extensions {
    const KEY: &'static str = "extensions";
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default)]
struct Custom {
    flag: bool,
    page_size: u32,
    items: Vec<String>,
    nested: BTreeMap<String, Value>,
}

impl Default for Custom {
    fn default() -> Self {
        Self {
            flag: false,
            page_size: 10,
            items: vec!["one".into()],
            nested: BTreeMap::from([("alpha".into(), json!(1))]),
        }
    }
}

impl Settings for Custom {
    const KEY: &'static str = "custom";
}

fn setup_sections(cx: &mut gpui::App, path: PathBuf, source: &FakePolicySource) {
    init(cx);
    load(cx, path);
    load_policies(cx, source);
    register_described::<Theme>(cx);
    register_described::<Network>(cx);
    register_described::<Updates>(cx);
}

#[gpui::test]
fn each_policy_takes_effect_and_locks_only_its_field(cx: &mut TestAppContext) {
    let temp = TempDir::new();

    // ThemeMode accepts system, dark, and light; ProxyUrl accepts http, https, socks5, socks5h;
    // AutomaticUpdates accepts true and false.
    let cases = [
        (
            "system",
            ThemeMode::System,
            "http://proxy.example.test:8080",
            false,
        ),
        (
            "dark",
            ThemeMode::Dark,
            "https://proxy.example.test:8443",
            true,
        ),
        ("light", ThemeMode::Light, "socks5://127.0.0.1:1080", false),
        (
            "dark",
            ThemeMode::Dark,
            "socks5h://proxy.example.test:1080",
            true,
        ),
    ];

    for (index, (mode_str, expected_mode, proxy_url, automatic)) in cases.into_iter().enumerate() {
        let path = temp.path().join(format!("case-{index}.json"));
        let source = FakePolicySource::loaded([
            ("ThemeMode", json!(mode_str)),
            ("ProxyUrl", json!(proxy_url)),
            ("AutomaticUpdates", json!(automatic)),
        ]);

        let app = cx.new_app();
        app.update(|cx| setup_sections(cx, path, &source));

        app.read(|cx| {
            let theme = get::<Theme>(cx);
            assert_eq!(theme.mode, expected_mode);
            assert_eq!(theme.dark, "One Dark");
            assert_eq!(theme.light, "One Light");
            assert_eq!(get::<Network>(cx).proxy.as_deref(), Some(proxy_url));
            assert_eq!(get::<Updates>(cx).automatic, automatic);

            assert!(is_managed(cx, "theme", "mode"));
            assert!(is_managed(cx, "network", "proxy"));
            assert!(is_managed(cx, "updates", "automatic"));

            // Sibling fields in the same section and unrelated sections are not locked.
            assert!(!is_managed(cx, "theme", "dark"));
            assert!(!is_managed(cx, "theme", "light"));
            assert!(!is_managed(cx, "theme", "ui_font_size"));
            assert!(!is_managed(cx, "theme", "color_customizations"));
            assert!(!is_managed(cx, "custom", "flag"));
        });
    }
}

#[gpui::test]
fn invalid_theme_mode_values_refused_alone_while_siblings_apply(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let invalid_modes = [
        json!("ultraviolet"),
        json!("Dark"),
        json!("LIGHT"),
        json!(""),
        json!("auto"),
        json!(true),
        json!(123),
        json!(null),
        json!(["dark"]),
        json!({"mode": "dark"}),
    ];

    for (index, bad_mode) in invalid_modes.into_iter().enumerate() {
        let path = temp.path().join(format!("bad-mode-{index}.json"));
        fs::write(&path, r#"{"theme": {"mode": "light"}}"#).unwrap();
        let source = FakePolicySource::loaded([
            ("ThemeMode", bad_mode.clone()),
            ("ProxyUrl", json!("http://corp.example.test:8080")),
            ("AutomaticUpdates", json!(false)),
        ]);

        let app = cx.new_app();
        app.update(|cx| setup_sections(cx, path, &source));

        app.read(|cx| {
            assert_eq!(
                get::<Theme>(cx).mode,
                ThemeMode::Light,
                "invalid ThemeMode {bad_mode} must not override user value"
            );
            assert!(
                !is_managed(cx, "theme", "mode"),
                "invalid ThemeMode {bad_mode} must not lock theme.mode"
            );
            assert_eq!(
                get::<Network>(cx).proxy.as_deref(),
                Some("http://corp.example.test:8080"),
                "valid ProxyUrl must still apply alongside invalid ThemeMode {bad_mode}"
            );
            assert!(is_managed(cx, "network", "proxy"));
            assert!(!get::<Updates>(cx).automatic);
            assert!(is_managed(cx, "updates", "automatic"));
        });
    }
}

#[gpui::test]
fn invalid_proxy_urls_and_credentials_refused_alone_while_siblings_apply(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let invalid_proxies = [
        // Empty / whitespace.
        json!(""),
        json!("   "),
        // Refused schemes or syntax.
        json!("ftp://proxy.example.test:21"),
        json!("socks4://proxy.example.test:1080"),
        json!("file:///etc/hosts"),
        json!("http:///no-host"),
        json!("not-a-proxy-url"),
        // Path, query, fragment, port 0, control chars.
        json!("http://proxy.example.test:8080/path"),
        json!("http://proxy.example.test:8080?token=1"),
        json!("http://proxy.example.test:8080#frag"),
        json!("http://proxy.example.test:0"),
        json!("http://proxy.example.test:8080\n"),
        // Userinfo: username+password, username only, password only, empty userinfo marker.
        json!("http://alice:secret@proxy.example.test:8080"),
        json!("http://alice@proxy.example.test:8080"),
        json!("http://:secret@proxy.example.test:8080"),
        json!("http://@proxy.example.test:8080"),
        json!("socks5://alice:secret@127.0.0.1:1080"),
        // Wrong JSON types.
        json!(null),
        json!(8080),
        json!(true),
        json!(["http://proxy.example.test:8080"]),
        json!({"url": "http://proxy.example.test:8080"}),
    ];

    for (index, bad_proxy) in invalid_proxies.into_iter().enumerate() {
        let path = temp.path().join(format!("bad-proxy-{index}.json"));
        fs::write(
            &path,
            r#"{"network": {"proxy": "http://user.example.test:3128"}}"#,
        )
        .unwrap();
        let source = FakePolicySource::loaded([
            ("ThemeMode", json!("dark")),
            ("ProxyUrl", bad_proxy.clone()),
            ("AutomaticUpdates", json!(false)),
        ]);

        let app = cx.new_app();
        app.update(|cx| setup_sections(cx, path, &source));

        app.read(|cx| {
            assert_eq!(
                get::<Network>(cx).proxy.as_deref(),
                Some("http://user.example.test:3128"),
                "invalid ProxyUrl {bad_proxy} must not override user value"
            );
            assert!(
                !is_managed(cx, "network", "proxy"),
                "invalid ProxyUrl {bad_proxy} must not lock network.proxy"
            );
            assert_eq!(get::<Theme>(cx).mode, ThemeMode::Dark);
            assert!(is_managed(cx, "theme", "mode"));
            assert!(!get::<Updates>(cx).automatic);
            assert!(is_managed(cx, "updates", "automatic"));
        });
    }
}

#[gpui::test]
fn invalid_automatic_updates_values_refused_alone_while_siblings_apply(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let invalid_booleans = [
        json!("false"),
        json!("true"),
        json!(0),
        json!(1),
        json!(null),
        json!([false]),
        json!({"automatic": false}),
    ];

    for (index, bad_bool) in invalid_booleans.into_iter().enumerate() {
        let path = temp.path().join(format!("bad-bool-{index}.json"));
        let source = FakePolicySource::loaded([
            ("ThemeMode", json!("light")),
            ("ProxyUrl", json!("http://corp.example.test:8080")),
            ("AutomaticUpdates", bad_bool.clone()),
        ]);

        let app = cx.new_app();
        app.update(|cx| setup_sections(cx, path, &source));

        app.read(|cx| {
            assert!(
                get::<Updates>(cx).automatic,
                "invalid AutomaticUpdates {bad_bool} must leave default true"
            );
            assert!(
                !is_managed(cx, "updates", "automatic"),
                "invalid AutomaticUpdates {bad_bool} must not lock updates.automatic"
            );
            assert_eq!(get::<Theme>(cx).mode, ThemeMode::Light);
            assert!(is_managed(cx, "theme", "mode"));
            assert_eq!(
                get::<Network>(cx).proxy.as_deref(),
                Some("http://corp.example.test:8080")
            );
            assert!(is_managed(cx, "network", "proxy"));
        });
    }
}

#[gpui::test]
fn unknown_policy_names_refused_alone_while_known_policies_apply(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    let source = FakePolicySource::loaded([
        ("UnknownPolicy", json!("anything")),
        ("UpdateChannel", json!("preview")),
        ("ThemeDark", json!("Solarized Dark")),
        ("theme.mode", json!("light")),
        ("thememode", json!("light")),
        ("network.proxy", json!("http://wrong.example.test:9999")),
        ("updates.automatic", json!(true)),
        ("ThemeMode", json!("dark")),
        ("ProxyUrl", json!("http://corp.example.test:8080")),
        ("AutomaticUpdates", json!(false)),
    ]);

    cx.update(|cx| setup_sections(cx, path, &source));

    cx.read(|cx| {
        assert_eq!(get::<Theme>(cx).mode, ThemeMode::Dark);
        assert_eq!(get::<Theme>(cx).dark, "One Dark");
        assert_eq!(
            get::<Network>(cx).proxy.as_deref(),
            Some("http://corp.example.test:8080")
        );
        assert!(!get::<Updates>(cx).automatic);

        assert!(is_managed(cx, "theme", "mode"));
        assert!(is_managed(cx, "network", "proxy"));
        assert!(is_managed(cx, "updates", "automatic"));
        assert!(!is_managed(cx, "theme", "dark"));
        assert!(!is_managed(cx, "updates", "channel"));
        assert!(!is_managed(cx, "unknown", "policy"));
    });
}

#[gpui::test]
fn arrays_objects_extension_settings_and_arbitrary_keys_never_lockable(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    fs::write(
        &path,
        r#"{
            "theme": {"dark": "User Dark", "color_customizations": {"accent": "blue"}},
            "extensions": {"notes": true},
            "custom": {"flag": true, "page_size": 20, "items": ["a", "b"], "nested": {"k": "v"}}
        }"#,
    )
    .unwrap();

    let source = FakePolicySource::loaded([
        ("extensions", json!({"notes": false})),
        ("Extensions", json!({"notes": false})),
        ("extensions.notes", json!(false)),
        ("ExtensionsNotes", json!(false)),
        ("theme.color_customizations", json!({"accent": "red"})),
        ("ThemeColorCustomizations", json!({"accent": "red"})),
        ("theme.dark", json!("Locked Dark")),
        ("ThemeDark", json!("Locked Dark")),
        ("custom", json!({"flag": false})),
        ("custom.items", json!(["locked"])),
        ("CustomItems", json!(["locked"])),
        ("custom.nested", json!({"k": "locked"})),
        ("CustomNested", json!({"k": "locked"})),
        ("custom.flag", json!(false)),
        ("CustomFlag", json!(false)),
    ]);

    cx.update(|cx| {
        setup_sections(cx, path.clone(), &source);
        register_described::<Extensions>(cx);
        register_described::<Custom>(cx);
    });

    cx.read(|cx| {
        assert!(!is_managed(cx, "extensions", "notes"));
        assert!(!is_managed(cx, "theme", "color_customizations"));
        assert!(!is_managed(cx, "theme", "dark"));
        assert!(!is_managed(cx, "custom", "items"));
        assert!(!is_managed(cx, "custom", "nested"));
        assert!(!is_managed(cx, "custom", "flag"));

        assert_eq!(get::<Theme>(cx).dark, "User Dark");
        assert_eq!(
            get::<Theme>(cx).color_customizations,
            json!({"accent": "blue"})
        );
        assert_eq!(get::<Extensions>(cx).0.get("notes"), Some(&json!(true)));
        assert_eq!(
            get::<Custom>(cx).items,
            vec!["a".to_owned(), "b".to_owned()]
        );
        assert_eq!(get::<Custom>(cx).nested.get("k"), Some(&json!("v")));
        assert!(get::<Custom>(cx).flag);
    });

    // None of them are locked, so writes still succeed.
    let task = cx.update(|cx| write_value(cx, "custom", "items", json!(["c"])));
    assert_eq!(settle(cx, task), WriteOutcome::Written);
    let task = cx.update(|cx| write_value(cx, "custom", "nested", json!({"k": "updated"})));
    assert_eq!(settle(cx, task), WriteOutcome::Written);
    let task = cx.update(|cx| write_value(cx, "theme", "dark", json!("Edited Dark")));
    assert_eq!(settle(cx, task), WriteOutcome::Written);
}

#[gpui::test]
fn layer_order_default_then_user_then_policy_and_restored_when_policy_removed(
    cx: &mut TestAppContext,
) {
    let temp = TempDir::new();
    let missing_user_path = temp.path().join("absent.json");
    let user_path = temp.path().join("settings.json");
    fs::write(
        &user_path,
        r#"{
            "theme": {"mode": "light", "dark": "User Dark"},
            "network": {"proxy": "http://user.example.test:3128"},
            "updates": {"automatic": false}
        }"#,
    )
    .unwrap();

    // 1. Defaults alone (no user file, missing policy source).
    let defaults_app = cx.new_app();
    defaults_app.update(|cx| setup_sections(cx, missing_user_path, &FakePolicySource::missing()));
    defaults_app.read(|cx| {
        assert_eq!(get::<Theme>(cx).mode, ThemeMode::System);
        assert_eq!(get::<Network>(cx).proxy, None);
        assert!(get::<Updates>(cx).automatic);
        assert!(!is_managed(cx, "theme", "mode"));
        assert!(!is_managed(cx, "network", "proxy"));
        assert!(!is_managed(cx, "updates", "automatic"));
    });

    // 2. User values win over defaults when policy source is missing or unreadable.
    for source in [
        FakePolicySource::missing(),
        FakePolicySource::unreadable("unreadable-source"),
    ] {
        let user_app = cx.new_app();
        user_app.update(|cx| setup_sections(cx, user_path.clone(), &source));
        user_app.read(|cx| {
            assert_eq!(get::<Theme>(cx).mode, ThemeMode::Light);
            assert_eq!(get::<Theme>(cx).dark, "User Dark");
            assert_eq!(
                get::<Network>(cx).proxy.as_deref(),
                Some("http://user.example.test:3128")
            );
            assert!(!get::<Updates>(cx).automatic);
            assert!(!is_managed(cx, "theme", "mode"));
            assert!(!is_managed(cx, "network", "proxy"));
            assert!(!is_managed(cx, "updates", "automatic"));
        });
    }

    // 3. Policy wins over user values, while unmanaged user fields still apply.
    let policy_source = FakePolicySource::loaded([
        ("ThemeMode", json!("dark")),
        ("ProxyUrl", json!("http://corp.example.test:8080")),
        ("AutomaticUpdates", json!(true)),
    ]);
    let managed_app = cx.new_app();
    managed_app.update(|cx| setup_sections(cx, user_path.clone(), &policy_source));
    managed_app.read(|cx| {
        assert_eq!(get::<Theme>(cx).mode, ThemeMode::Dark);
        assert_eq!(get::<Theme>(cx).dark, "User Dark");
        assert_eq!(
            get::<Network>(cx).proxy.as_deref(),
            Some("http://corp.example.test:8080")
        );
        assert!(get::<Updates>(cx).automatic);
        assert!(is_managed(cx, "theme", "mode"));
        assert!(is_managed(cx, "network", "proxy"));
        assert!(is_managed(cx, "updates", "automatic"));
    });

    // 4. When the policy is gone at the next start, the user's saved choices show again.
    let restored_app = cx.new_app();
    restored_app.update(|cx| setup_sections(cx, user_path, &FakePolicySource::missing()));
    restored_app.read(|cx| {
        assert_eq!(get::<Theme>(cx).mode, ThemeMode::Light);
        assert_eq!(get::<Theme>(cx).dark, "User Dark");
        assert_eq!(
            get::<Network>(cx).proxy.as_deref(),
            Some("http://user.example.test:3128")
        );
        assert!(!get::<Updates>(cx).automatic);
        assert!(!is_managed(cx, "theme", "mode"));
        assert!(!is_managed(cx, "network", "proxy"));
        assert!(!is_managed(cx, "updates", "automatic"));
    });
    let task = restored_app.update(|cx| write_value(cx, "theme", "mode", json!("system")));
    assert_eq!(settle(&restored_app, task), WriteOutcome::Written);
}

#[gpui::test]
fn broken_user_file_or_broken_section_never_removes_a_policy(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let policy_source = FakePolicySource::loaded([
        ("ThemeMode", json!("dark")),
        ("ProxyUrl", json!("http://corp.example.test:8080")),
        ("AutomaticUpdates", json!(false)),
    ]);

    let broken_files = [
        ("invalid-json", "{ not valid json"),
        ("non-object-root", "[1, 2, 3]"),
        (
            "non-object-sections",
            r#"{"theme": 5, "network": true, "updates": []}"#,
        ),
        (
            "broken-sibling-field",
            r#"{
                "theme": {"mode": "light", "ui_font_size": "not-a-number"},
                "network": {"proxy": 8080},
                "updates": {"automatic": "not-a-bool"}
            }"#,
        ),
        (
            "broken-managed-field",
            r#"{"theme": {"mode": "bogus", "dark": "User Dark"}}"#,
        ),
    ];

    for (label, contents) in broken_files {
        let path = temp.path().join(format!("{label}.json"));
        fs::write(&path, contents).unwrap();

        let app = cx.new_app();
        app.update(|cx| setup_sections(cx, path, &policy_source));
        app.read(|cx| {
            assert_eq!(
                get::<Theme>(cx).mode,
                ThemeMode::Dark,
                "policy ThemeMode must still apply for {label}"
            );
            assert_eq!(
                get::<Network>(cx).proxy.as_deref(),
                Some("http://corp.example.test:8080"),
                "policy ProxyUrl must still apply for {label}"
            );
            assert!(
                !get::<Updates>(cx).automatic,
                "policy AutomaticUpdates must still apply for {label}"
            );
            assert!(is_managed(cx, "theme", "mode"));
            assert!(is_managed(cx, "network", "proxy"));
            assert!(is_managed(cx, "updates", "automatic"));
            if label == "broken-managed-field" {
                assert_eq!(
                    get::<Theme>(cx).dark,
                    "User Dark",
                    "unlocked sibling theme.dark must follow user file for {label}"
                );
                assert_eq!(
                    get::<Theme>(cx).light,
                    "One Light",
                    "unset unlocked sibling theme.light must keep default for {label}"
                );
                assert!(!is_managed(cx, "theme", "dark"));
                assert!(!is_managed(cx, "theme", "light"));
            }
        });
    }

    // During live reload, breaking the user file, breaking a section, or deleting the file
    // must never remove a policy either.
    let reload_path = temp.path().join("live-broken.json");
    fs::write(
        &reload_path,
        r#"{"theme": {"mode": "light", "dark": "Initial Dark"}}"#,
    )
    .unwrap();

    let app = cx.new_app();
    app.update(|cx| {
        setup_sections(cx, reload_path.clone(), &policy_source);
        watch(cx);
    });

    for contents in [
        "{ broken json",
        r#"{"theme": 42}"#,
        r#"{"theme": {"mode": "light", "ui_font_size": "nope"}}"#,
    ] {
        fs::write(&reload_path, contents).unwrap();
        app.executor().advance_clock(Duration::from_secs(1));
        app.run_until_parked();

        app.read(|cx| {
            assert_eq!(get::<Theme>(cx).mode, ThemeMode::Dark);
            assert_eq!(
                get::<Network>(cx).proxy.as_deref(),
                Some("http://corp.example.test:8080")
            );
            assert!(!get::<Updates>(cx).automatic);
        });
    }

    fs::remove_file(&reload_path).unwrap();
    app.executor().advance_clock(Duration::from_secs(1));
    app.run_until_parked();
    app.read(|cx| {
        assert_eq!(get::<Theme>(cx).mode, ThemeMode::Dark);
        assert_eq!(get::<Theme>(cx).dark, "One Dark");
        assert_eq!(
            get::<Network>(cx).proxy.as_deref(),
            Some("http://corp.example.test:8080")
        );
        assert!(!get::<Updates>(cx).automatic);
    });
}

#[gpui::test]
fn policies_read_once_at_start_while_user_file_reloads_live_under_locks(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    fs::write(
        &path,
        r#"{
            "theme": {"mode": "light", "dark": "Initial Dark"},
            "network": {"proxy": "http://initial.example.test:3128"}
        }"#,
    )
    .unwrap();

    let source = FakePolicySource::loaded([
        ("ThemeMode", json!("dark")),
        ("ProxyUrl", json!("http://corp.example.test:8080")),
    ]);

    let first_app = cx.new_app();
    first_app.update(|cx| {
        setup_sections(cx, path.clone(), &source);
        watch(cx);
    });
    assert_eq!(source.read_count(), 1, "policies are read once at start");

    // Mutate the fake source after startup; it must NOT take effect in the running app.
    source.set(PolicyRead::Loaded(BTreeMap::from([
        ("ThemeMode".into(), json!("light")),
        ("AutomaticUpdates".into(), json!(false)),
    ])));
    first_app.executor().advance_clock(Duration::from_secs(2));
    first_app.run_until_parked();

    assert_eq!(
        source.read_count(),
        1,
        "policy source must not be polled after startup"
    );
    first_app.read(|cx| {
        assert_eq!(get::<Theme>(cx).mode, ThemeMode::Dark);
        assert_eq!(
            get::<Network>(cx).proxy.as_deref(),
            Some("http://corp.example.test:8080")
        );
        assert!(get::<Updates>(cx).automatic);
        assert!(is_managed(cx, "theme", "mode"));
        assert!(is_managed(cx, "network", "proxy"));
        assert!(!is_managed(cx, "updates", "automatic"));
    });

    // Outside edit to the user file: unmanaged fields reload live, locked fields stay locked,
    // and the saved user choice is preserved for the next start.
    fs::write(
        &path,
        r#"{
            "theme": {"mode": "system", "dark": "Live Reloaded Dark"},
            "network": {"proxy": "http://outside-edit.example.test:9000"}
        }"#,
    )
    .unwrap();
    first_app.executor().advance_clock(Duration::from_secs(1));
    first_app.run_until_parked();

    first_app.read(|cx| {
        assert_eq!(
            get::<Theme>(cx).dark,
            "Live Reloaded Dark",
            "unmanaged field must still reload live"
        );
        assert_eq!(
            get::<Theme>(cx).mode,
            ThemeMode::Dark,
            "locked theme.mode must not change on outside user-file edit"
        );
        assert_eq!(
            get::<Network>(cx).proxy.as_deref(),
            Some("http://corp.example.test:8080"),
            "locked network.proxy must not change on outside user-file edit"
        );
    });

    // New start with the policy removed shows the outside-edited user choices.
    let unlocked_app = cx.new_app();
    unlocked_app.update(|cx| setup_sections(cx, path.clone(), &FakePolicySource::missing()));
    unlocked_app.read(|cx| {
        assert_eq!(get::<Theme>(cx).mode, ThemeMode::System);
        assert_eq!(get::<Theme>(cx).dark, "Live Reloaded Dark");
        assert_eq!(
            get::<Network>(cx).proxy.as_deref(),
            Some("http://outside-edit.example.test:9000")
        );
    });

    // New start with the mutated fake source picks up the new policies.
    let restarted_app = cx.new_app();
    restarted_app.update(|cx| setup_sections(cx, path, &source));
    assert_eq!(source.read_count(), 2);
    restarted_app.read(|cx| {
        assert_eq!(get::<Theme>(cx).mode, ThemeMode::Light);
        assert_eq!(
            get::<Network>(cx).proxy.as_deref(),
            Some("http://outside-edit.example.test:9000")
        );
        assert!(!get::<Updates>(cx).automatic);
        assert!(is_managed(cx, "theme", "mode"));
        assert!(!is_managed(cx, "network", "proxy"));
        assert!(is_managed(cx, "updates", "automatic"));
    });
}

#[gpui::test]
fn writes_and_resets_of_locked_fields_refused_before_touching_file_while_other_fields_writable(
    cx: &mut TestAppContext,
) {
    let temp = TempDir::new();
    let path = temp.path().join("settings.json");
    fs::write(
        &path,
        r#"{"theme": {"mode": "light", "dark": "User Dark"}, "network": {"proxy": "http://user.example.test:3128"}}"#,
    )
    .unwrap();
    let fixed_mtime = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(fixed_mtime)
        .unwrap();
    let before_bytes = fs::read(&path).unwrap();
    let before_mtime = fs::metadata(&path).unwrap().modified().unwrap();

    let source = FakePolicySource::loaded([
        ("ThemeMode", json!("dark")),
        ("ProxyUrl", json!("http://corp.example.test:8080")),
        ("AutomaticUpdates", json!(false)),
    ]);

    cx.update(|cx| {
        setup_sections(cx, path.clone(), &source);
        register_described::<Custom>(cx);
    });

    // 1. Editor-facing `write_value` and `reset_value` refuse with `WriteRefusal::Managed`,
    //    even when writing the same value as the policy or resetting an absent user field.
    let managed_attempts = [
        ("theme", "mode", json!("light")),
        ("theme", "mode", json!("dark")),
        ("network", "proxy", json!("http://other.example.test:3128")),
        ("network", "proxy", json!("http://corp.example.test:8080")),
        ("updates", "automatic", json!(true)),
        ("updates", "automatic", json!(false)),
    ];
    for (section, field, value) in managed_attempts {
        let task = cx.update(|cx| write_value(cx, section, field, value.clone()));
        assert_eq!(
            settle(cx, task),
            WriteOutcome::Refused(WriteRefusal::Managed),
            "write_value({section}.{field} = {value}) must refuse with Managed"
        );
        let task = cx.update(|cx| reset_value(cx, section, field));
        assert_eq!(
            settle(cx, task),
            WriteOutcome::Refused(WriteRefusal::Managed),
            "reset_value({section}.{field}) must refuse with Managed"
        );
    }

    // 2. Typed callers (`write::<T>` and `reset::<T>`) are also refused before touching the file.
    let tasks = cx.update(|cx| {
        vec![
            write::<Theme>(cx, "mode", json!("light")),
            reset::<Theme>(cx, "mode"),
            write::<Network>(cx, "proxy", json!("http://typed.example.test:3128")),
            reset::<Network>(cx, "proxy"),
            write::<Updates>(cx, "automatic", json!(true)),
            reset::<Updates>(cx, "automatic"),
        ]
    });
    for task in tasks {
        let _ = settle(cx, task);
    }

    assert_eq!(fs::read(&path).unwrap(), before_bytes);
    assert_eq!(
        fs::metadata(&path).unwrap().modified().unwrap(),
        before_mtime
    );
    cx.read(|cx| {
        assert_eq!(get::<Theme>(cx).mode, ThemeMode::Dark);
        assert_eq!(
            get::<Network>(cx).proxy.as_deref(),
            Some("http://corp.example.test:8080")
        );
        assert!(!get::<Updates>(cx).automatic);
    });

    // 3. Other fields in the same section and other sections remain writable and resettable.
    let task = cx.update(|cx| write_value(cx, "theme", "dark", json!("Edited Dark")));
    assert_eq!(settle(cx, task), WriteOutcome::Written);
    let task = cx.update(|cx| write_value(cx, "custom", "page_size", json!(42)));
    assert_eq!(settle(cx, task), WriteOutcome::Written);
    cx.read(|cx| {
        assert_eq!(get::<Theme>(cx).dark, "Edited Dark");
        assert_eq!(get::<Theme>(cx).mode, ThemeMode::Dark);
        assert_eq!(get::<Custom>(cx).page_size, 42);
    });
    let task = cx.update(|cx| reset_value(cx, "theme", "dark"));
    assert_eq!(settle(cx, task), WriteOutcome::Written);
    cx.read(|cx| {
        assert_eq!(get::<Theme>(cx).dark, "One Dark");
        assert_eq!(get::<Theme>(cx).mode, ThemeMode::Dark);
    });

    // 4. On a missing settings file, refused writes/resets never create the file.
    let missing_path = temp.path().join("never-created.json");
    let missing_app = cx.new_app();
    missing_app.update(|cx| setup_sections(cx, missing_path.clone(), &source));
    let task = missing_app.update(|cx| write_value(cx, "theme", "mode", json!("light")));
    assert_eq!(
        settle(&missing_app, task),
        WriteOutcome::Refused(WriteRefusal::Managed)
    );
    let task = missing_app.update(|cx| reset_value(cx, "theme", "mode"));
    assert_eq!(
        settle(&missing_app, task),
        WriteOutcome::Refused(WriteRefusal::Managed)
    );
    let (write_task, reset_task) = missing_app.update(|cx| {
        (
            write::<Theme>(cx, "mode", json!("light")),
            reset::<Theme>(cx, "mode"),
        )
    });
    let _ = settle(&missing_app, write_task);
    let _ = settle(&missing_app, reset_task);
    assert!(
        !missing_path.exists(),
        "refused write/reset on locked field must not create settings.json"
    );

    // 5. On a malformed settings file, locked writes/resets still refuse with `Managed`
    //    (before reading or touching the file), leaving bytes and mtime intact.
    let broken_path = temp.path().join("broken.json");
    let broken_bytes = b"{ not valid json";
    fs::write(&broken_path, broken_bytes).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&broken_path)
        .unwrap()
        .set_modified(fixed_mtime)
        .unwrap();
    let broken_mtime = fs::metadata(&broken_path).unwrap().modified().unwrap();

    let broken_app = cx.new_app();
    broken_app.update(|cx| setup_sections(cx, broken_path.clone(), &source));
    let task = broken_app.update(|cx| write_value(cx, "theme", "mode", json!("light")));
    assert_eq!(
        settle(&broken_app, task),
        WriteOutcome::Refused(WriteRefusal::Managed)
    );
    let task = broken_app.update(|cx| reset_value(cx, "network", "proxy"));
    assert_eq!(
        settle(&broken_app, task),
        WriteOutcome::Refused(WriteRefusal::Managed)
    );
    assert_eq!(fs::read(&broken_path).unwrap(), broken_bytes);
    assert_eq!(
        fs::metadata(&broken_path).unwrap().modified().unwrap(),
        broken_mtime
    );
}

fn assert_saved_theme_file(path: &Path, expected_dark: Option<&str>) {
    let raw = fs::read_to_string(path).unwrap();
    let saved: Value = serde_json::from_str(&raw).unwrap();
    let expected = match expected_dark {
        Some(dark) => json!({ "theme": { "mode": "bogus", "dark": dark } }),
        None => json!({ "theme": { "mode": "bogus" } }),
    };
    assert_eq!(
        saved, expected,
        "user settings file must keep saved locked field untouched and never write policy values; got:\n{raw}"
    );
    assert_eq!(
        saved["theme"]["mode"].as_str().map(str::as_bytes),
        Some(b"bogus".as_slice()),
        "saved locked theme.mode must keep \"bogus\" byte for byte; got:\n{raw}"
    );
    assert!(
        raw.contains("\"bogus\""),
        "raw file must keep \"bogus\" byte for byte; got:\n{raw}"
    );
    if expected_dark.is_none() {
        assert!(
            !raw.contains("\"dark\""),
            "no policy value may be written into the user file; got:\n{raw}"
        );
    }
}

#[gpui::test]
fn invalid_saved_locked_field_preserves_unlocked_siblings_on_load(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let policy_source = FakePolicySource::loaded([("ThemeMode", json!("dark"))]);

    let load_path = temp.path().join("load-invalid-locked.json");
    fs::write(
        &load_path,
        r#"{"theme":{"mode":"bogus","dark":"User Dark"}}"#,
    )
    .unwrap();

    let load_app = cx.new_app();
    load_app.update(|cx| setup_sections(cx, load_path, &policy_source));
    load_app.read(|cx| {
        assert_eq!(get::<Theme>(cx).mode, ThemeMode::Dark);
        assert_eq!(
            get::<Theme>(cx).dark,
            "User Dark",
            "unlocked theme.dark must follow user file even when saved locked theme.mode is invalid"
        );
        assert!(is_managed(cx, "theme", "mode"));
        assert!(!is_managed(cx, "theme", "dark"));
    });
}

#[gpui::test]
fn live_reload_making_saved_locked_field_invalid_preserves_unlocked_siblings(
    cx: &mut TestAppContext,
) {
    let temp = TempDir::new();
    let policy_source = FakePolicySource::loaded([("ThemeMode", json!("dark"))]);

    let reload_path = temp.path().join("reload-invalid-locked.json");
    fs::write(
        &reload_path,
        r#"{"theme":{"mode":"light","dark":"User Dark"}}"#,
    )
    .unwrap();

    let reload_app = cx.new_app();
    reload_app.update(|cx| {
        setup_sections(cx, reload_path.clone(), &policy_source);
        watch(cx);
    });
    reload_app.read(|cx| {
        assert_eq!(get::<Theme>(cx).mode, ThemeMode::Dark);
        assert_eq!(get::<Theme>(cx).dark, "User Dark");
    });

    fs::write(
        &reload_path,
        r#"{"theme":{"mode":"bogus","dark":"User Dark"}}"#,
    )
    .unwrap();
    reload_app.executor().advance_clock(Duration::from_secs(1));
    reload_app.run_until_parked();

    reload_app.read(|cx| {
        assert_eq!(get::<Theme>(cx).mode, ThemeMode::Dark);
        assert_eq!(
            get::<Theme>(cx).dark,
            "User Dark",
            "live reload making saved locked theme.mode invalid must preserve unlocked theme.dark"
        );
    });

    fs::write(
        &reload_path,
        r#"{"theme":{"mode":"still-bogus","dark":"Updated Dark"}}"#,
    )
    .unwrap();
    reload_app.executor().advance_clock(Duration::from_secs(1));
    reload_app.run_until_parked();

    reload_app.read(|cx| {
        assert_eq!(get::<Theme>(cx).mode, ThemeMode::Dark);
        assert_eq!(
            get::<Theme>(cx).dark,
            "Updated Dark",
            "live reload must still update unlocked theme.dark while saved locked theme.mode is invalid"
        );
    });
}

#[gpui::test]
fn writing_unlocked_sibling_succeeds_with_invalid_saved_locked_field(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let policy_source = FakePolicySource::loaded([("ThemeMode", json!("dark"))]);
    let initial = r#"{"theme":{"mode":"bogus","dark":"User Dark"}}"#;

    // 1. Untyped write (`write_value`).
    let untyped_path = temp.path().join("untyped-write.json");
    fs::write(&untyped_path, initial).unwrap();
    let untyped_app = cx.new_app();
    untyped_app.update(|cx| setup_sections(cx, untyped_path.clone(), &policy_source));
    untyped_app.read(|cx| {
        assert!(is_managed(cx, "theme", "mode"));
        assert!(!is_managed(cx, "theme", "dark"));
    });

    let task = untyped_app.update(|cx| write_value(cx, "theme", "dark", json!("Edited Dark")));
    assert_eq!(settle(&untyped_app, task), WriteOutcome::Written);
    untyped_app.read(|cx| {
        assert_eq!(get::<Theme>(cx).dark, "Edited Dark");
        assert_eq!(get::<Theme>(cx).mode, ThemeMode::Dark);
    });
    assert_saved_theme_file(&untyped_path, Some("Edited Dark"));

    // 2. Typed write (`write::<Theme>`).
    let typed_path = temp.path().join("typed-write.json");
    fs::write(&typed_path, initial).unwrap();
    let typed_app = cx.new_app();
    typed_app.update(|cx| setup_sections(cx, typed_path.clone(), &policy_source));
    let task = typed_app.update(|cx| write::<Theme>(cx, "dark", json!("Typed Dark")));
    let _ = settle(&typed_app, task);
    typed_app.read(|cx| {
        assert_eq!(get::<Theme>(cx).dark, "Typed Dark");
        assert_eq!(get::<Theme>(cx).mode, ThemeMode::Dark);
    });
    assert_saved_theme_file(&typed_path, Some("Typed Dark"));
}

#[gpui::test]
fn resetting_unlocked_sibling_succeeds_with_invalid_saved_locked_field(cx: &mut TestAppContext) {
    let temp = TempDir::new();
    let policy_source = FakePolicySource::loaded([("ThemeMode", json!("dark"))]);
    let initial = r#"{"theme":{"mode":"bogus","dark":"User Dark"}}"#;

    // 1. Untyped reset (`reset_value`).
    let untyped_path = temp.path().join("untyped-reset.json");
    fs::write(&untyped_path, initial).unwrap();
    let untyped_app = cx.new_app();
    untyped_app.update(|cx| setup_sections(cx, untyped_path.clone(), &policy_source));
    let task = untyped_app.update(|cx| reset_value(cx, "theme", "dark"));
    assert_eq!(settle(&untyped_app, task), WriteOutcome::Written);
    untyped_app.read(|cx| {
        assert_eq!(get::<Theme>(cx).dark, "One Dark");
        assert_eq!(get::<Theme>(cx).mode, ThemeMode::Dark);
    });
    assert_saved_theme_file(&untyped_path, None);

    // 2. Typed reset (`reset::<Theme>`).
    let typed_path = temp.path().join("typed-reset.json");
    fs::write(&typed_path, initial).unwrap();
    let typed_app = cx.new_app();
    typed_app.update(|cx| setup_sections(cx, typed_path.clone(), &policy_source));
    let task = typed_app.update(|cx| reset::<Theme>(cx, "dark"));
    let _ = settle(&typed_app, task);
    typed_app.read(|cx| {
        assert_eq!(get::<Theme>(cx).dark, "One Dark");
        assert_eq!(get::<Theme>(cx).mode, ThemeMode::Dark);
    });
    assert_saved_theme_file(&typed_path, None);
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
