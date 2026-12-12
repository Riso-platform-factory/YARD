//! Functional tests for the native managed-config policy readers (#36 part B):
//! macOS CFPreferences, Windows HKLM registry, Linux `/etc/<file name>/policies.json`,
//! `NoPolicySource`, and `#[ignore]` real-source smoke tests for system runners.
//!
//! No non-ignored test ever reads or writes `/Library`, `HKLM`, or `/etc`.
//!
//! Assumed seams in `yard_settings` (under `feature = "dev"`):
//! - `NoPolicySource` (`PolicySource` with `name() == "none"`, `read() -> PolicyRead::Missing`)
//! - `system_policy_source(product: yard_product::Product) -> Box<dyn PolicySource>`
//! - `CfPreferenceValue { String(String), Bool(bool), Other }`
//! - `CfPreferencesBackend { fn is_forced(&self, key: &str, application_id: &str) -> bool; fn copy_value(&self, key: &str, application_id: &str) -> Option<CfPreferenceValue>; }`
//! - `MacosPolicySource::with_backend(product: Product, backend: impl CfPreferencesBackend) -> Self`
//! - `windows_policy_subkey(identifier: &str) -> Option<String>`
//! - `RegistryHive { Hklm }`, `RegistryView { Bit64 }`, `RegistryValue { Sz(String), ExpandSz(String), Dword(u32), Other }`, `RegistryError { NotFound, AccessDenied, Oversized, Other }`
//! - `WindowsRegistryKey { fn read_value(&self, name: &str, max_bytes: usize) -> Result<Option<RegistryValue>, RegistryError>; }`
//! - `WindowsRegistryBackend { fn open_key(&self, hive: RegistryHive, subkey: &str, view: RegistryView) -> Result<Box<dyn WindowsRegistryKey>, RegistryError>; }`
//! - `WindowsPolicySource::with_backend(product: Product, backend: impl WindowsRegistryBackend) -> Self`
//! - `#[cfg(unix)] MAX_POLICY_FILE_BYTES: usize`
//! - `#[cfg(unix)] LinuxPolicyTarget { EtcDir, ProductDir, PolicyFile }`
//! - `#[cfg(unix)] LinuxPolicySource::with_root_and_owner_check(product: Product, root: PathBuf, owner_uid: impl Fn(LinuxPolicyTarget, u32) -> u32 + 'static) -> Self`

#![cfg(feature = "dev")]

use gpui::TestAppContext;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};
use yard_product::Product;
use yard_settings::{
    CfPreferenceValue, CfPreferencesBackend, MacosPolicySource, NoPolicySource, PolicyRead,
    PolicySource, RegistryError, RegistryHive, RegistryValue, RegistryView, Settings,
    WindowsPolicySource, WindowsRegistryBackend, WindowsRegistryKey, get, init, is_managed, load,
    load_policies, register, windows_policy_subkey,
};

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
use yard_settings::system_policy_source;

#[cfg(unix)]
use yard_settings::{LinuxPolicySource, LinuxPolicyTarget, MAX_POLICY_FILE_BYTES};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "yard-policy-readers-{}-{}-{nanos:x}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&path).unwrap();
        // Canonicalize so OS temp symlinks (such as `/var -> /private/var` on macOS)
        // never interfere with no-follow checks inside the fake root.
        let path = fs::canonicalize(&path).unwrap_or(path);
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum ThemeMode {
    #[default]
    System,
    Dark,
    Light,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
struct Theme {
    mode: ThemeMode,
}

impl Settings for Theme {
    const KEY: &'static str = "theme";
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
struct Network {
    proxy: Option<String>,
}

impl Settings for Network {
    const KEY: &'static str = "network";
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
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

fn sample_yard_product() -> Product {
    Product {
        name: "yard",
        version: "0.1.0",
        identifier: "vn.risotech.yard",
    }
}

fn lab_notes_product() -> Product {
    Product {
        name: "Lab Notes Pro",
        version: "1.2.0",
        identifier: "com.Acme.Lab-Notes",
    }
}

fn load_with_user_file(
    cx: &mut TestAppContext,
    user_json: &str,
    source: &dyn PolicySource,
) -> (Theme, Network, Updates, [bool; 3]) {
    let temp = TempDir::new();
    let settings_path = temp.path().join("settings.json");
    fs::write(&settings_path, user_json).unwrap();
    let app = cx.new_app();
    app.update(|cx| {
        init(cx);
        load(cx, settings_path);
        load_policies(cx, source);
        register::<Theme>(cx);
        register::<Network>(cx);
        register::<Updates>(cx);
    });
    app.read(|cx| {
        (
            get::<Theme>(cx).clone(),
            get::<Network>(cx).clone(),
            *get::<Updates>(cx),
            [
                is_managed(cx, "theme", "mode"),
                is_managed(cx, "network", "proxy"),
                is_managed(cx, "updates", "automatic"),
            ],
        )
    })
}

// ---------------------------------------------------------------------------
// macOS CFPreferences reader fakes
// ---------------------------------------------------------------------------

#[derive(Clone, Default)]
struct FakeCfPreferences {
    entries: BTreeMap<(String, String), (bool, Option<CfPreferenceValue>)>,
    queried_app_ids: Arc<Mutex<Vec<String>>>,
}

impl FakeCfPreferences {
    fn insert(&mut self, app_id: &str, key: &str, forced: bool, value: Option<CfPreferenceValue>) {
        self.entries
            .insert((app_id.to_owned(), key.to_owned()), (forced, value));
    }

    fn queried_app_ids(&self) -> Vec<String> {
        self.queried_app_ids
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

impl CfPreferencesBackend for FakeCfPreferences {
    fn is_forced(&self, key: &str, application_id: &str) -> bool {
        self.queried_app_ids
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(application_id.to_owned());
        self.entries
            .get(&(application_id.to_owned(), key.to_owned()))
            .is_some_and(|(forced, _)| *forced)
    }

    fn copy_value(&self, key: &str, application_id: &str) -> Option<CfPreferenceValue> {
        self.queried_app_ids
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(application_id.to_owned());
        self.entries
            .get(&(application_id.to_owned(), key.to_owned()))
            .and_then(|(_, value)| value.clone())
    }
}

#[gpui::test]
fn macos_reader_takes_only_forced_strings_and_booleans_and_ignores_unforced(
    cx: &mut TestAppContext,
) {
    let product = sample_yard_product();
    let user_json = r#"{
        "theme": { "mode": "light" },
        "network": { "proxy": "http://user.example.test:3128" },
        "updates": { "automatic": true }
    }"#;

    // 1. Forced strings and booleans map to policy values and lock their fields.
    let mut forced_prefs = FakeCfPreferences::default();
    forced_prefs.insert(
        product.identifier,
        "ThemeMode",
        true,
        Some(CfPreferenceValue::String("dark".into())),
    );
    forced_prefs.insert(
        product.identifier,
        "ProxyUrl",
        true,
        Some(CfPreferenceValue::String(
            "http://corp-proxy.example.test:8080".into(),
        )),
    );
    forced_prefs.insert(
        product.identifier,
        "AutomaticUpdates",
        true,
        Some(CfPreferenceValue::Bool(false)),
    );
    let source = MacosPolicySource::with_backend(product, forced_prefs);
    assert_eq!(source.name(), "macos");

    let (theme, network, updates, managed) = load_with_user_file(cx, user_json, &source);
    assert_eq!(theme.mode, ThemeMode::Dark);
    assert_eq!(
        network.proxy.as_deref(),
        Some("http://corp-proxy.example.test:8080")
    );
    assert!(!updates.automatic);
    assert_eq!(managed, [true, true, true]);

    // 2. Values present in CFPreferences but NOT forced are ignored completely.
    let mut unforced_only = FakeCfPreferences::default();
    unforced_only.insert(
        product.identifier,
        "ThemeMode",
        false,
        Some(CfPreferenceValue::String("dark".into())),
    );
    unforced_only.insert(
        product.identifier,
        "ProxyUrl",
        false,
        Some(CfPreferenceValue::String(
            "http://unforced.example.test:8080".into(),
        )),
    );
    unforced_only.insert(
        product.identifier,
        "AutomaticUpdates",
        false,
        Some(CfPreferenceValue::Bool(false)),
    );
    let unforced_source = MacosPolicySource::with_backend(product, unforced_only);
    assert_eq!(
        unforced_source.read(),
        PolicyRead::Missing,
        "only unforced values must read as Missing"
    );

    let (theme, network, updates, managed) = load_with_user_file(cx, user_json, &unforced_source);
    assert_eq!(theme.mode, ThemeMode::Light);
    assert_eq!(
        network.proxy.as_deref(),
        Some("http://user.example.test:3128")
    );
    assert!(updates.automatic);
    assert_eq!(managed, [false, false, false]);

    // 3. Mix of forced and unforced keys takes only the forced key.
    let mut mixed = FakeCfPreferences::default();
    mixed.insert(
        product.identifier,
        "ThemeMode",
        false,
        Some(CfPreferenceValue::String("dark".into())),
    );
    mixed.insert(
        product.identifier,
        "AutomaticUpdates",
        true,
        Some(CfPreferenceValue::Bool(false)),
    );
    let mixed_source = MacosPolicySource::with_backend(product, mixed);
    let (theme, network, updates, managed) = load_with_user_file(cx, user_json, &mixed_source);
    assert_eq!(theme.mode, ThemeMode::Light);
    assert_eq!(
        network.proxy.as_deref(),
        Some("http://user.example.test:3128")
    );
    assert!(!updates.automatic);
    assert_eq!(managed, [false, false, true]);

    // 4. Forced CFBoolean true overrides user `updates.automatic = false`.
    let mut forced_true = FakeCfPreferences::default();
    forced_true.insert(
        product.identifier,
        "AutomaticUpdates",
        true,
        Some(CfPreferenceValue::Bool(true)),
    );
    let forced_true_source = MacosPolicySource::with_backend(product, forced_true);
    let (_, _, updates, managed) = load_with_user_file(
        cx,
        r#"{"updates": {"automatic": false}}"#,
        &forced_true_source,
    );
    assert!(updates.automatic);
    assert_eq!(managed, [false, false, true]);
}

#[gpui::test]
fn macos_reader_refuses_other_cf_types_and_wrong_types_without_affecting_siblings(
    cx: &mut TestAppContext,
) {
    let product = sample_yard_product();
    let user_json = r#"{
        "theme": { "mode": "light" },
        "network": { "proxy": "http://user.example.test:3128" },
        "updates": { "automatic": true }
    }"#;

    // Non-string/non-bool CF types (CFNumber, CFArray, CFDictionary, CFData, ...) are refused
    // without blocking valid forced siblings.
    let mut other_types = FakeCfPreferences::default();
    other_types.insert(
        product.identifier,
        "ThemeMode",
        true,
        Some(CfPreferenceValue::Other),
    );
    other_types.insert(
        product.identifier,
        "ProxyUrl",
        true,
        Some(CfPreferenceValue::Bool(true)),
    );
    other_types.insert(
        product.identifier,
        "AutomaticUpdates",
        true,
        Some(CfPreferenceValue::Bool(false)),
    );
    let source = MacosPolicySource::with_backend(product, other_types);
    let (theme, network, updates, managed) = load_with_user_file(cx, user_json, &source);
    assert_eq!(theme.mode, ThemeMode::Light);
    assert_eq!(
        network.proxy.as_deref(),
        Some("http://user.example.test:3128")
    );
    assert!(!updates.automatic);
    assert_eq!(managed, [false, false, true]);

    // CFNumber-like Other for AutomaticUpdates is refused while forced ThemeMode applies.
    let mut other_bool = FakeCfPreferences::default();
    other_bool.insert(
        product.identifier,
        "ThemeMode",
        true,
        Some(CfPreferenceValue::String("dark".into())),
    );
    other_bool.insert(
        product.identifier,
        "AutomaticUpdates",
        true,
        Some(CfPreferenceValue::Other),
    );
    let source = MacosPolicySource::with_backend(product, other_bool);
    let (theme, _, updates, managed) = load_with_user_file(cx, user_json, &source);
    assert_eq!(theme.mode, ThemeMode::Dark);
    assert!(updates.automatic);
    assert_eq!(managed, [true, false, false]);

    // A forced key whose copy_value returns None must not panic or affect valid siblings.
    let mut forced_missing_copy = FakeCfPreferences::default();
    forced_missing_copy.insert(product.identifier, "ThemeMode", true, None);
    forced_missing_copy.insert(
        product.identifier,
        "AutomaticUpdates",
        true,
        Some(CfPreferenceValue::Bool(false)),
    );
    let source = MacosPolicySource::with_backend(product, forced_missing_copy);
    let (theme, _, updates, managed) = load_with_user_file(cx, user_json, &source);
    assert_eq!(theme.mode, ThemeMode::Light);
    assert!(!updates.automatic);
    assert_eq!(managed, [false, false, true]);

    // CFString for AutomaticUpdates is refused while forced ThemeMode applies.
    let mut string_for_bool = FakeCfPreferences::default();
    string_for_bool.insert(
        product.identifier,
        "ThemeMode",
        true,
        Some(CfPreferenceValue::String("dark".into())),
    );
    string_for_bool.insert(
        product.identifier,
        "AutomaticUpdates",
        true,
        Some(CfPreferenceValue::String("false".into())),
    );
    let source = MacosPolicySource::with_backend(product, string_for_bool);
    let (theme, _, updates, managed) = load_with_user_file(cx, user_json, &source);
    assert_eq!(theme.mode, ThemeMode::Dark);
    assert!(updates.automatic);
    assert_eq!(managed, [true, false, false]);
}

#[gpui::test]
fn macos_reader_uses_bundle_identifier_from_product(cx: &mut TestAppContext) {
    let yard = sample_yard_product();
    let lab = lab_notes_product();

    let mut prefs_for_lab = FakeCfPreferences::default();
    prefs_for_lab.insert(
        lab.identifier,
        "ThemeMode",
        true,
        Some(CfPreferenceValue::String("dark".into())),
    );

    let yard_backend = prefs_for_lab.clone();
    let yard_source = MacosPolicySource::with_backend(yard, yard_backend.clone());
    assert_eq!(yard_source.read(), PolicyRead::Missing);
    let yard_queries = yard_backend.queried_app_ids();
    assert!(!yard_queries.is_empty());
    assert!(
        yard_queries.iter().all(|id| id == yard.identifier),
        "yard reader must query only {:?}, saw {yard_queries:?}",
        yard.identifier
    );

    prefs_for_lab
        .queried_app_ids
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
    let lab_backend = prefs_for_lab.clone();
    let lab_source = MacosPolicySource::with_backend(lab, lab_backend.clone());
    let (theme, _, _, managed) =
        load_with_user_file(cx, r#"{"theme":{"mode":"light"}}"#, &lab_source);
    assert_eq!(theme.mode, ThemeMode::Dark);
    assert_eq!(managed, [true, false, false]);
    let lab_queries = lab_backend.queried_app_ids();
    assert!(!lab_queries.is_empty());
    assert!(
        lab_queries.iter().all(|id| id == lab.identifier),
        "lab reader must query only {:?}, saw {lab_queries:?}",
        lab.identifier
    );
}

// ---------------------------------------------------------------------------
// Windows registry reader fakes
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
struct OpenCall {
    hive: RegistryHive,
    subkey: String,
    view: RegistryView,
}

#[derive(Clone)]
struct FakeRegistryKey {
    values: BTreeMap<String, Result<RegistryValue, RegistryError>>,
    max_bytes_seen: Arc<Mutex<Vec<usize>>>,
}

impl WindowsRegistryKey for FakeRegistryKey {
    fn read_value(
        &self,
        name: &str,
        max_bytes: usize,
    ) -> Result<Option<RegistryValue>, RegistryError> {
        self.max_bytes_seen
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(max_bytes);
        match self.values.get(name) {
            Some(Ok(value)) => Ok(Some(value.clone())),
            Some(Err(error)) => Err(*error),
            None => Ok(None),
        }
    }
}

type RegistryValues = BTreeMap<String, Result<RegistryValue, RegistryError>>;

#[derive(Clone, Default)]
struct FakeWindowsRegistry {
    keys: BTreeMap<String, Result<RegistryValues, RegistryError>>,
    open_calls: Arc<Mutex<Vec<OpenCall>>>,
    max_bytes_seen: Arc<Mutex<Vec<usize>>>,
}

impl FakeWindowsRegistry {
    fn set_key(
        &mut self,
        subkey: &str,
        values: impl IntoIterator<Item = (&'static str, Result<RegistryValue, RegistryError>)>,
    ) {
        let map = values
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect();
        self.keys.insert(subkey.to_owned(), Ok(map));
    }

    fn set_key_error(&mut self, subkey: &str, error: RegistryError) {
        self.keys.insert(subkey.to_owned(), Err(error));
    }

    fn open_calls(&self) -> Vec<OpenCall> {
        self.open_calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn max_bytes_seen(&self) -> Vec<usize> {
        self.max_bytes_seen
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

impl WindowsRegistryBackend for FakeWindowsRegistry {
    fn open_key(
        &self,
        hive: RegistryHive,
        subkey: &str,
        view: RegistryView,
    ) -> Result<Box<dyn WindowsRegistryKey>, RegistryError> {
        self.open_calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(OpenCall {
                hive,
                subkey: subkey.to_owned(),
                view,
            });
        match self.keys.get(subkey) {
            Some(Ok(values)) => Ok(Box::new(FakeRegistryKey {
                values: values.clone(),
                max_bytes_seen: self.max_bytes_seen.clone(),
            })),
            Some(Err(error)) => Err(*error),
            None => Err(RegistryError::NotFound),
        }
    }
}

#[test]
fn windows_policy_subkey_derives_vendor_and_product_from_identifier() {
    assert_eq!(
        windows_policy_subkey("vn.risotech.yard").as_deref(),
        Some(r"SOFTWARE\Policies\vn.risotech\yard")
    );
    assert_eq!(
        windows_policy_subkey("com.example").as_deref(),
        Some(r"SOFTWARE\Policies\com\example")
    );
    assert_eq!(
        windows_policy_subkey("com.acme.division.suite.notes").as_deref(),
        Some(r"SOFTWARE\Policies\com.acme.division.suite\notes")
    );
    assert_eq!(
        windows_policy_subkey("com.Acme.Lab-Notes").as_deref(),
        Some(r"SOFTWARE\Policies\com.Acme\Lab-Notes")
    );
    // A one-part identifier has no `<vendor>\<product>` split and fails `is_identifier`.
    assert_eq!(windows_policy_subkey("yard"), None);
    assert_eq!(windows_policy_subkey(""), None);
    assert_eq!(windows_policy_subkey(".com.example"), None);
    assert_eq!(windows_policy_subkey("com.example."), None);
    assert_eq!(windows_policy_subkey("com..example"), None);
    assert_eq!(windows_policy_subkey(r"com.example\evil"), None);
}

#[gpui::test]
fn windows_reader_opens_hklm_64bit_view_and_reads_reg_sz_and_reg_dword(cx: &mut TestAppContext) {
    let user_json = r#"{
        "theme": { "mode": "light" },
        "network": { "proxy": "http://user.example.test:3128" },
        "updates": { "automatic": true }
    }"#;

    // 1. Standard 3-part identifier (`vn.risotech.yard` -> `SOFTWARE\Policies\vn.risotech\yard`).
    let mut registry = FakeWindowsRegistry::default();
    registry.set_key(
        r"SOFTWARE\Policies\vn.risotech\yard",
        [
            ("ThemeMode", Ok(RegistryValue::Sz("dark".into()))),
            (
                "ProxyUrl",
                Ok(RegistryValue::Sz("http://corp.example.test:8080".into())),
            ),
            ("AutomaticUpdates", Ok(RegistryValue::Dword(0))),
        ],
    );
    let source = WindowsPolicySource::with_backend(sample_yard_product(), registry.clone());
    assert_eq!(source.name(), "windows");

    let (theme, network, updates, managed) = load_with_user_file(cx, user_json, &source);
    assert_eq!(theme.mode, ThemeMode::Dark);
    assert_eq!(
        network.proxy.as_deref(),
        Some("http://corp.example.test:8080")
    );
    assert!(!updates.automatic);
    assert_eq!(managed, [true, true, true]);

    let calls = registry.open_calls();
    assert_eq!(
        calls,
        vec![OpenCall {
            hive: RegistryHive::Hklm,
            subkey: r"SOFTWARE\Policies\vn.risotech\yard".into(),
            view: RegistryView::Bit64,
        }]
    );
    let bounds = registry.max_bytes_seen();
    assert!(!bounds.is_empty());
    assert!(
        bounds.iter().all(|&limit| limit > 0 && limit <= 64 * 1024),
        "registry reads must pass a bounded max_bytes limit, saw {bounds:?}"
    );

    // 2. Many-part identifier and `REG_DWORD(1)` -> `true`.
    let many_part = Product {
        name: "Field Notes Pro",
        version: "2.0.0",
        identifier: "com.acme.division.suite.notes",
    };
    let mut many_registry = FakeWindowsRegistry::default();
    many_registry.set_key(
        r"SOFTWARE\Policies\com.acme.division.suite\notes",
        [("AutomaticUpdates", Ok(RegistryValue::Dword(1)))],
    );
    let source = WindowsPolicySource::with_backend(many_part, many_registry.clone());
    let (_, _, updates, managed) =
        load_with_user_file(cx, r#"{"updates": {"automatic": false}}"#, &source);
    assert!(updates.automatic);
    assert_eq!(managed, [false, false, true]);
    assert_eq!(
        many_registry.open_calls(),
        vec![OpenCall {
            hive: RegistryHive::Hklm,
            subkey: r"SOFTWARE\Policies\com.acme.division.suite\notes".into(),
            view: RegistryView::Bit64,
        }]
    );

    // 3. `REG_SZ` is read without environment-variable expansion.
    let mut literal_sz = FakeWindowsRegistry::default();
    literal_sz.set_key(
        r"SOFTWARE\Policies\vn.risotech\yard",
        [
            (
                "ProxyUrl",
                Ok(RegistryValue::Sz(
                    "http://%YARD_TEST_PROXY_HOST%:8080".into(),
                )),
            ),
            ("ThemeMode", Ok(RegistryValue::Sz("dark".into()))),
        ],
    );
    let source = WindowsPolicySource::with_backend(sample_yard_product(), literal_sz);
    let (theme, network, _, managed) = load_with_user_file(cx, user_json, &source);
    assert_eq!(theme.mode, ThemeMode::Dark);
    assert_eq!(
        network.proxy.as_deref(),
        Some("http://user.example.test:3128"),
        "REG_SZ with %VAR% must stay literal (unexpanded) and be refused as an invalid proxy"
    );
    assert_eq!(managed, [true, false, false]);
}

#[gpui::test]
fn windows_reader_refuses_expand_sz_non_bool_dword_other_types_and_oversized(
    cx: &mut TestAppContext,
) {
    let user_json = r#"{
        "theme": { "mode": "light" },
        "network": { "proxy": "http://user.example.test:3128" },
        "updates": { "automatic": true }
    }"#;

    // 1. REG_EXPAND_SZ is refused (not expanded), even when its text looks valid.
    let mut expand_sz = FakeWindowsRegistry::default();
    expand_sz.set_key(
        r"SOFTWARE\Policies\vn.risotech\yard",
        [
            ("ThemeMode", Ok(RegistryValue::ExpandSz("dark".into()))),
            (
                "ProxyUrl",
                Ok(RegistryValue::ExpandSz(
                    "http://corp.example.test:8080".into(),
                )),
            ),
            ("AutomaticUpdates", Ok(RegistryValue::Dword(0))),
        ],
    );
    let source = WindowsPolicySource::with_backend(sample_yard_product(), expand_sz);
    let (theme, network, updates, managed) = load_with_user_file(cx, user_json, &source);
    assert_eq!(theme.mode, ThemeMode::Light);
    assert_eq!(
        network.proxy.as_deref(),
        Some("http://user.example.test:3128")
    );
    assert!(!updates.automatic);
    assert_eq!(managed, [false, false, true]);

    // 2. REG_DWORD values other than 0 and 1 are refused.
    for invalid_dword in [2_u32, 42, u32::MAX] {
        let mut bad_dword = FakeWindowsRegistry::default();
        bad_dword.set_key(
            r"SOFTWARE\Policies\vn.risotech\yard",
            [
                ("ThemeMode", Ok(RegistryValue::Sz("dark".into()))),
                ("AutomaticUpdates", Ok(RegistryValue::Dword(invalid_dword))),
            ],
        );
        let source = WindowsPolicySource::with_backend(sample_yard_product(), bad_dword);
        let (theme, _, updates, managed) = load_with_user_file(cx, user_json, &source);
        assert_eq!(theme.mode, ThemeMode::Dark);
        assert!(
            updates.automatic,
            "REG_DWORD({invalid_dword}) must be refused"
        );
        assert_eq!(managed, [true, false, false]);
    }

    // 3. Other registry types (REG_BINARY, REG_MULTI_SZ, REG_QWORD, ...) and mismatched types
    // are refused without affecting valid siblings.
    let mut other_types = FakeWindowsRegistry::default();
    other_types.set_key(
        r"SOFTWARE\Policies\vn.risotech\yard",
        [
            ("ThemeMode", Ok(RegistryValue::Other)),
            ("ProxyUrl", Ok(RegistryValue::Dword(1))),
            ("AutomaticUpdates", Ok(RegistryValue::Sz("false".into()))),
        ],
    );
    let source = WindowsPolicySource::with_backend(sample_yard_product(), other_types);
    let (theme, network, updates, managed) = load_with_user_file(cx, user_json, &source);
    assert_eq!(theme.mode, ThemeMode::Light);
    assert_eq!(
        network.proxy.as_deref(),
        Some("http://user.example.test:3128")
    );
    assert!(updates.automatic);
    assert_eq!(managed, [false, false, false]);

    // 4. Oversized values (both backend `RegistryError::Oversized` and a string exceeding
    // the size bound, even when trimming whitespace would otherwise make the proxy valid)
    // are refused without affecting valid siblings.
    let mut oversized = FakeWindowsRegistry::default();
    oversized.set_key(
        r"SOFTWARE\Policies\vn.risotech\yard",
        [
            ("ThemeMode", Err(RegistryError::Oversized)),
            (
                "ProxyUrl",
                Ok(RegistryValue::Sz(format!(
                    "http://corp.example.test:8080{}",
                    " ".repeat(70 * 1024)
                ))),
            ),
            ("AutomaticUpdates", Ok(RegistryValue::Dword(0))),
        ],
    );
    let source = WindowsPolicySource::with_backend(sample_yard_product(), oversized);
    let (theme, network, updates, managed) = load_with_user_file(cx, user_json, &source);
    assert_eq!(theme.mode, ThemeMode::Light);
    assert_eq!(
        network.proxy.as_deref(),
        Some("http://user.example.test:3128")
    );
    assert!(!updates.automatic);
    assert_eq!(managed, [false, false, true]);
}

#[gpui::test]
fn windows_reader_handles_missing_unreadable_and_one_part_identifier(cx: &mut TestAppContext) {
    let user_json = r#"{"theme":{"mode":"light"},"updates":{"automatic":false}}"#;

    // Missing registry key -> Missing, ordinary settings kept.
    let missing_registry = FakeWindowsRegistry::default();
    let missing_source = WindowsPolicySource::with_backend(sample_yard_product(), missing_registry);
    assert_eq!(missing_source.read(), PolicyRead::Missing);
    let (theme, _, updates, managed) = load_with_user_file(cx, user_json, &missing_source);
    assert_eq!(theme.mode, ThemeMode::Light);
    assert!(!updates.automatic);
    assert_eq!(managed, [false, false, false]);

    // Unreadable registry key (AccessDenied) -> Unreadable, ordinary settings kept.
    let mut denied_registry = FakeWindowsRegistry::default();
    denied_registry.set_key_error(
        r"SOFTWARE\Policies\vn.risotech\yard",
        RegistryError::AccessDenied,
    );
    let denied_source = WindowsPolicySource::with_backend(sample_yard_product(), denied_registry);
    assert!(matches!(denied_source.read(), PolicyRead::Unreadable(_)));
    let (theme, _, updates, managed) = load_with_user_file(cx, user_json, &denied_source);
    assert_eq!(theme.mode, ThemeMode::Light);
    assert!(!updates.automatic);
    assert_eq!(managed, [false, false, false]);

    // One-part identifier -> refused as Unreadable without opening any registry key.
    let one_part = Product {
        name: "Single",
        version: "0.1.0",
        identifier: "single",
    };
    let registry = FakeWindowsRegistry::default();
    let one_part_source = WindowsPolicySource::with_backend(one_part, registry.clone());
    assert!(matches!(one_part_source.read(), PolicyRead::Unreadable(_)));
    assert!(
        registry.open_calls().is_empty(),
        "a one-part identifier must not open any registry key: {:?}",
        registry.open_calls()
    );
}

// ---------------------------------------------------------------------------
// Linux `/etc/<file name>/policies.json` reader (runs on all Unix via fake root)
// ---------------------------------------------------------------------------

#[cfg(unix)]
mod linux_reader_tests {
    use super::*;
    use std::{
        os::unix::fs::{PermissionsExt, symlink},
        process::Command,
        time::Instant,
    };

    fn set_mode(path: &Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    fn write_policy_tree(root: &Path, product: Product, content: &[u8]) -> (PathBuf, PathBuf) {
        let etc = root.join("etc");
        let dir = etc.join(product.file_name());
        fs::create_dir_all(&dir).unwrap();
        set_mode(&etc, 0o755);
        set_mode(&dir, 0o755);
        let file = dir.join("policies.json");
        fs::write(&file, content).unwrap();
        set_mode(&file, 0o644);
        (dir, file)
    }

    fn root_owned(product: Product, root: &Path) -> LinuxPolicySource {
        LinuxPolicySource::with_root_and_owner_check(product, root.to_path_buf(), |_, _| 0)
    }

    #[gpui::test]
    fn linux_reader_reads_policies_object_from_product_file_name(cx: &mut TestAppContext) {
        let temp = TempDir::new();
        let product = lab_notes_product();
        assert_eq!(product.file_name(), "lab-notes-pro");

        let body = br#"{
            "policies": {
                "ThemeMode": "dark",
                "ProxyUrl": "http://linux-proxy.example.test:8080",
                "AutomaticUpdates": false
            }
        }"#;
        let (dir, file) = write_policy_tree(temp.path(), product, body);

        // `yard` does not see `lab-notes-pro`'s policies.
        let yard_source = root_owned(sample_yard_product(), temp.path());
        assert_eq!(yard_source.name(), "linux");
        assert_eq!(yard_source.read(), PolicyRead::Missing);

        // `Lab Notes Pro` reads `/etc/lab-notes-pro/policies.json`.
        let lab_source = root_owned(product, temp.path());
        assert_eq!(lab_source.name(), "linux");
        let user_json = r#"{
            "theme": { "mode": "light" },
            "network": { "proxy": "http://user.example.test:3128" },
            "updates": { "automatic": true }
        }"#;
        let (theme, network, updates, managed) = load_with_user_file(cx, user_json, &lab_source);
        assert_eq!(theme.mode, ThemeMode::Dark);
        assert_eq!(
            network.proxy.as_deref(),
            Some("http://linux-proxy.example.test:8080")
        );
        assert!(!updates.automatic);
        assert_eq!(managed, [true, true, true]);

        // Restrictive root-only and group-read modes (0750/0640, 0700/0600) are also accepted.
        for (dir_mode, file_mode) in [(0o750, 0o640), (0o700, 0o600)] {
            set_mode(&dir, dir_mode);
            set_mode(&file, file_mode);
            assert!(
                matches!(lab_source.read(), PolicyRead::Loaded(_)),
                "modes dir={dir_mode:#o} file={file_mode:#o} must be accepted"
            );
        }

        // Empty `"policies": {}` is valid and locks nothing.
        set_mode(&dir, 0o755);
        set_mode(&file, 0o644);
        fs::write(&file, br#"{"policies":{}}"#).unwrap();
        let (theme, network, updates, managed) = load_with_user_file(cx, user_json, &lab_source);
        assert_eq!(theme.mode, ThemeMode::Light);
        assert_eq!(
            network.proxy.as_deref(),
            Some("http://user.example.test:3128")
        );
        assert!(updates.automatic);
        assert_eq!(managed, [false, false, false]);
    }

    #[gpui::test]
    fn linux_reader_handles_missing_folder_or_file(cx: &mut TestAppContext) {
        let temp = TempDir::new();
        let product = sample_yard_product();
        let user_json = r#"{"theme":{"mode":"light"}}"#;

        // Neither `/etc` nor `/etc/yard` exists.
        let source = root_owned(product, temp.path());
        assert_eq!(source.read(), PolicyRead::Missing);
        let (theme, _, _, managed) = load_with_user_file(cx, user_json, &source);
        assert_eq!(theme.mode, ThemeMode::Light);
        assert_eq!(managed, [false, false, false]);

        // `/etc/yard` exists (root-owned, 0755) without `policies.json`.
        let etc = temp.path().join("etc");
        let dir = etc.join(product.file_name());
        fs::create_dir_all(&dir).unwrap();
        set_mode(&etc, 0o755);
        set_mode(&dir, 0o755);
        assert_eq!(source.read(), PolicyRead::Missing);
    }

    #[gpui::test]
    fn linux_reader_refuses_non_root_owner_of_file_or_folder(cx: &mut TestAppContext) {
        let temp = TempDir::new();
        let product = sample_yard_product();
        write_policy_tree(
            temp.path(),
            product,
            br#"{"policies":{"ThemeMode":"dark"}}"#,
        );
        let user_json = r#"{"theme":{"mode":"light"}}"#;

        // File not owned by root.
        let bad_file_owner = LinuxPolicySource::with_root_and_owner_check(
            product,
            temp.path().to_path_buf(),
            |target, _| match target {
                LinuxPolicyTarget::PolicyFile => 1000,
                LinuxPolicyTarget::EtcDir | LinuxPolicyTarget::ProductDir => 0,
            },
        );
        assert!(matches!(bad_file_owner.read(), PolicyRead::Unreadable(_)));
        let (theme, _, _, managed) = load_with_user_file(cx, user_json, &bad_file_owner);
        assert_eq!(theme.mode, ThemeMode::Light);
        assert_eq!(managed, [false, false, false]);

        // Product folder not owned by root.
        let bad_dir_owner = LinuxPolicySource::with_root_and_owner_check(
            product,
            temp.path().to_path_buf(),
            |target, _| match target {
                LinuxPolicyTarget::ProductDir => 1000,
                LinuxPolicyTarget::EtcDir | LinuxPolicyTarget::PolicyFile => 0,
            },
        );
        assert!(matches!(bad_dir_owner.read(), PolicyRead::Unreadable(_)));
        let (theme, _, _, managed) = load_with_user_file(cx, user_json, &bad_dir_owner);
        assert_eq!(theme.mode, ThemeMode::Light);
        assert_eq!(managed, [false, false, false]);
    }

    #[gpui::test]
    fn linux_reader_refuses_group_or_other_writable_file_or_folder(cx: &mut TestAppContext) {
        let temp = TempDir::new();
        let product = sample_yard_product();
        let (dir, file) = write_policy_tree(
            temp.path(),
            product,
            br#"{"policies":{"ThemeMode":"dark"}}"#,
        );
        let source = root_owned(product, temp.path());
        let user_json = r#"{"theme":{"mode":"light"}}"#;

        // File writable by group or others.
        for bad_file_mode in [0o664, 0o646, 0o666, 0o620] {
            set_mode(&dir, 0o755);
            set_mode(&file, bad_file_mode);
            assert!(
                matches!(source.read(), PolicyRead::Unreadable(_)),
                "file mode {bad_file_mode:#o} must be refused"
            );
            let (theme, _, _, managed) = load_with_user_file(cx, user_json, &source);
            assert_eq!(theme.mode, ThemeMode::Light);
            assert_eq!(managed, [false, false, false]);
        }

        // Folder writable by group or others.
        for bad_dir_mode in [0o775, 0o757, 0o777, 0o720] {
            set_mode(&file, 0o644);
            set_mode(&dir, bad_dir_mode);
            assert!(
                matches!(source.read(), PolicyRead::Unreadable(_)),
                "dir mode {bad_dir_mode:#o} must be refused"
            );
            let (theme, _, _, managed) = load_with_user_file(cx, user_json, &source);
            assert_eq!(theme.mode, ThemeMode::Light);
            assert_eq!(managed, [false, false, false]);
        }
        // Restore writable dir mode before TempDir drop.
        set_mode(&dir, 0o755);
    }

    #[gpui::test]
    fn linux_reader_refuses_symlink_file_or_folder(cx: &mut TestAppContext) {
        let product = sample_yard_product();
        let user_json = r#"{"theme":{"mode":"light"}}"#;

        // 1. Policy file is a symlink to a real file.
        {
            let temp = TempDir::new();
            let etc = temp.path().join("etc");
            let dir = etc.join(product.file_name());
            fs::create_dir_all(&dir).unwrap();
            set_mode(&etc, 0o755);
            set_mode(&dir, 0o755);

            let real_file = temp.path().join("real-policies.json");
            fs::write(&real_file, br#"{"policies":{"ThemeMode":"dark"}}"#).unwrap();
            set_mode(&real_file, 0o644);
            symlink(&real_file, dir.join("policies.json")).unwrap();

            let source = root_owned(product, temp.path());
            assert!(
                matches!(source.read(), PolicyRead::Unreadable(_)),
                "symlink policy file must be refused"
            );
            let (theme, _, _, managed) = load_with_user_file(cx, user_json, &source);
            assert_eq!(theme.mode, ThemeMode::Light);
            assert_eq!(managed, [false, false, false]);
        }

        // 2. Policy folder `/etc/<file name>` is a symlink to a real directory.
        {
            let temp = TempDir::new();
            let etc = temp.path().join("etc");
            let real_dir = temp.path().join("real-yard-dir");
            fs::create_dir_all(&etc).unwrap();
            fs::create_dir_all(&real_dir).unwrap();
            set_mode(&etc, 0o755);
            set_mode(&real_dir, 0o755);

            let real_file = real_dir.join("policies.json");
            fs::write(&real_file, br#"{"policies":{"ThemeMode":"dark"}}"#).unwrap();
            set_mode(&real_file, 0o644);
            symlink(&real_dir, etc.join(product.file_name())).unwrap();

            let source = root_owned(product, temp.path());
            assert!(
                matches!(source.read(), PolicyRead::Unreadable(_)),
                "symlink policy folder must be refused"
            );
            let (theme, _, _, managed) = load_with_user_file(cx, user_json, &source);
            assert_eq!(theme.mode, ThemeMode::Light);
            assert_eq!(managed, [false, false, false]);
        }
    }

    #[gpui::test]
    fn linux_reader_refuses_fifo_without_blocking_and_other_non_regular_files(
        cx: &mut TestAppContext,
    ) {
        let product = sample_yard_product();
        let user_json = r#"{"theme":{"mode":"light"}}"#;

        // 1. Real FIFO with no writer must be refused immediately (O_NONBLOCK) without hanging.
        {
            let temp = TempDir::new();
            let etc = temp.path().join("etc");
            let dir = etc.join(product.file_name());
            fs::create_dir_all(&dir).unwrap();
            set_mode(&etc, 0o755);
            set_mode(&dir, 0o755);

            let fifo = dir.join("policies.json");
            let status = Command::new("mkfifo")
                .arg(&fifo)
                .status()
                .expect("run mkfifo");
            assert!(status.success(), "mkfifo must create test FIFO");
            set_mode(&fifo, 0o644);

            let source = root_owned(product, temp.path());
            let started = Instant::now();
            let read = source.read();
            assert!(
                started.elapsed().as_secs() < 2,
                "reading a FIFO must not block"
            );
            assert!(
                matches!(read, PolicyRead::Unreadable(_)),
                "FIFO must be refused as Unreadable, got {read:?}"
            );
            let (theme, _, _, managed) = load_with_user_file(cx, user_json, &source);
            assert_eq!(theme.mode, ThemeMode::Light);
            assert_eq!(managed, [false, false, false]);
        }

        // 2. Directory at `policies.json` (another non-regular file).
        {
            let temp = TempDir::new();
            let etc = temp.path().join("etc");
            let dir = etc.join(product.file_name());
            let non_regular = dir.join("policies.json");
            fs::create_dir_all(&non_regular).unwrap();
            set_mode(&etc, 0o755);
            set_mode(&dir, 0o755);
            set_mode(&non_regular, 0o755);

            let source = root_owned(product, temp.path());
            assert!(
                matches!(source.read(), PolicyRead::Unreadable(_)),
                "directory at policies.json must be refused"
            );
            let (theme, _, _, managed) = load_with_user_file(cx, user_json, &source);
            assert_eq!(theme.mode, ThemeMode::Light);
            assert_eq!(managed, [false, false, false]);
        }
    }

    #[gpui::test]
    fn linux_reader_refuses_oversized_invalid_json_and_wrong_shape(cx: &mut TestAppContext) {
        let temp = TempDir::new();
        let product = sample_yard_product();
        let user_json = r#"{"theme":{"mode":"light"}}"#;

        const {
            assert!(MAX_POLICY_FILE_BYTES > 0 && MAX_POLICY_FILE_BYTES <= 1024 * 1024);
        }

        // 1a. Valid JSON at exact MAX_POLICY_FILE_BYTES boundary is accepted.
        let prefix = r#"{"policies":{"ThemeMode":"dark"}}"#;
        let mut at_limit = String::with_capacity(MAX_POLICY_FILE_BYTES);
        at_limit.push_str(prefix);
        for _ in 0..(MAX_POLICY_FILE_BYTES - prefix.len()) {
            at_limit.push(' ');
        }
        assert_eq!(at_limit.len(), MAX_POLICY_FILE_BYTES);
        let (_, file) = write_policy_tree(temp.path(), product, at_limit.as_bytes());
        let source = root_owned(product, temp.path());
        let (theme, _, _, managed) = load_with_user_file(cx, user_json, &source);
        assert_eq!(theme.mode, ThemeMode::Dark);
        assert_eq!(managed, [true, false, false]);

        // 1b. Valid JSON larger than MAX_POLICY_FILE_BYTES is refused.
        let mut oversized = at_limit;
        oversized.push(' ');
        assert_eq!(oversized.len(), MAX_POLICY_FILE_BYTES + 1);
        fs::write(&file, oversized.as_bytes()).unwrap();
        set_mode(&file, 0o644);
        assert!(
            matches!(source.read(), PolicyRead::Unreadable(_)),
            "file over MAX_POLICY_FILE_BYTES must be refused"
        );
        let (theme, _, _, managed) = load_with_user_file(cx, user_json, &source);
        assert_eq!(theme.mode, ThemeMode::Light);
        assert_eq!(managed, [false, false, false]);

        // 2. Invalid JSON and wrong shapes are refused while ordinary settings stay intact.
        let bad_payloads: &[(&str, &[u8])] = &[
            ("truncated JSON", br#"{"policies":{"ThemeMode":"#),
            ("non-UTF-8 bytes", &[0xff, 0xfe, 0x00]),
            (
                "flat object without policies wrapper",
                br#"{"ThemeMode":"dark"}"#,
            ),
            ("empty root object", br#"{}"#),
            ("root array", br#"[]"#),
            ("root string", br#""dark""#),
            ("root null", br#"null"#),
            ("root boolean", br#"true"#),
            ("root number", br#"42"#),
            ("policies is array", br#"{"policies":[]}"#),
            ("policies is null", br#"{"policies":null}"#),
            ("policies is string", br#"{"policies":"dark"}"#),
            ("policies is boolean", br#"{"policies":true}"#),
        ];
        for (label, payload) in bad_payloads {
            fs::write(&file, payload).unwrap();
            set_mode(&file, 0o644);
            let read = source.read();
            assert!(
                matches!(read, PolicyRead::Unreadable(_)),
                "Linux reader must refuse {label}, got {read:?}"
            );
            let (theme, _, _, managed) = load_with_user_file(cx, user_json, &source);
            assert_eq!(theme.mode, ThemeMode::Light, "failed on {label}");
            assert_eq!(managed, [false, false, false], "failed on {label}");
        }

        // 3. Empty derived file_name is refused cleanly.
        let empty_name_product = Product {
            name: "!!!",
            version: "0.1.0",
            identifier: "vn.risotech.yard",
        };
        assert!(empty_name_product.file_name().is_empty());
        let empty_name_source = root_owned(empty_name_product, temp.path());
        assert!(matches!(
            empty_name_source.read(),
            PolicyRead::Unreadable(_)
        ));
    }
}

// ---------------------------------------------------------------------------
// `NoPolicySource` and ignored real-system-source smoke tests
// ---------------------------------------------------------------------------

#[test]
fn no_policy_source_reports_none_and_missing() {
    let source = NoPolicySource;
    assert_eq!(source.name(), "none");
    assert_eq!(source.read(), PolicyRead::Missing);
}

#[cfg(target_os = "macos")]
#[ignore = "reads real macOS CFPreferences on the macOS system runner"]
#[test]
fn real_macos_policy_source_reads_without_failing() {
    let source = system_policy_source(sample_yard_product());
    assert_eq!(source.name(), "macos");
    let read = source.read();
    assert!(
        !matches!(read, PolicyRead::Unreadable(_)),
        "real macOS policy read must not fail: {read:?}"
    );
}

#[cfg(target_os = "windows")]
#[ignore = "reads real Windows HKLM registry on the Windows system runner"]
#[test]
fn real_windows_policy_source_reads_without_failing() {
    let source = system_policy_source(sample_yard_product());
    assert_eq!(source.name(), "windows");
    let read = source.read();
    assert!(
        !matches!(read, PolicyRead::Unreadable(_)),
        "real Windows policy read must not fail: {read:?}"
    );
}

#[cfg(target_os = "linux")]
#[ignore = "reads real Linux /etc/<file name>/policies.json on the Linux system runner"]
#[test]
fn real_linux_policy_source_reads_without_failing() {
    let source = system_policy_source(sample_yard_product());
    assert_eq!(source.name(), "linux");
    let read = source.read();
    assert!(
        !matches!(read, PolicyRead::Unreadable(_)),
        "real Linux policy read must not fail: {read:?}"
    );
}
