//! Acceptance tests for `[permissions.macos]` in `product.toml`
//! (os-permissions part A): reading, validating, and mapping Hardened Runtime
//! resource entitlements.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use yard_build_config::{MacosPermissions, MacosResource};

/// Every Apple `NS*UsageDescription` key accepted under
/// `[permissions.macos.usage_descriptions]`.
const ALLOWED_USAGE_DESCRIPTIONS: &[&str] = &[
    "NSCameraUsageDescription",
    "NSMicrophoneUsageDescription",
    "NSLocationUsageDescription",
    "NSContactsUsageDescription",
    "NSCalendarsFullAccessUsageDescription",
    "NSCalendarsWriteOnlyAccessUsageDescription",
    "NSCalendarsUsageDescription",
    "NSPhotoLibraryUsageDescription",
    "NSPhotoLibraryAddUsageDescription",
    "NSBluetoothAlwaysUsageDescription",
    "NSLocalNetworkUsageDescription",
    "NSScreenCaptureUsageDescription",
    "NSAudioCaptureUsageDescription",
    "NSAppleEventsUsageDescription",
    "NSSpeechRecognitionUsageDescription",
    "NSMotionUsageDescription",
];

const ICON_BYTES: &[u8] = include_bytes!("configs/plain/icon.png");

/// A folder of its own under the system's temporary folder, removed when it
/// drops.
struct TempDir(PathBuf);
impl TempDir {
    fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn tempdir() -> TempDir {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let path = std::env::temp_dir().join(format!(
        "yard_build_config-permissions-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    TempDir(path)
}

/// Writes a valid minimal `product.toml` followed by `extra` and a valid
/// `icon.png` in a temporary folder.
fn config_with(extra: &str) -> (TempDir, PathBuf) {
    let folder = tempdir();
    let path = folder.path().join("product.toml");
    std::fs::write(
        &path,
        format!(
            "name = \"sample\"\n\
             version = \"1.0\"\n\
             identifier = \"com.example.sample\"\n\
             url_scheme = \"sample\"\n\
             icon = \"icon.png\"\n\
             {extra}"
        ),
    )
    .unwrap();
    std::fs::write(folder.path().join("icon.png"), ICON_BYTES).unwrap();
    (folder, path)
}

/// A config under test in `tests/configs/`.
fn under_test(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/configs")
        .join(name)
        .join("product.toml")
}

/// The yard application's folder.
fn yard() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app/yard")
}

/// Asserts that reading fails naming the file and the exact field `key` in
/// backticks.
fn refused((_folder, path): (TempDir, PathBuf), key: &str) -> String {
    refused_naming((_folder, path), &[key])
}

/// Asserts that reading fails naming the file and at least one of `keys` in
/// backticks.
fn refused_naming((_folder, path): (TempDir, PathBuf), keys: &[&str]) -> String {
    let error = yard_build_config::read(&path).unwrap_err().to_string();
    assert!(
        error.contains(&path.display().to_string()),
        "error should name the config file {path:?}: {error}"
    );
    assert!(
        keys.iter().any(|key| error.contains(&format!("`{key}`"))),
        "error should name one of {keys:?} in backticks: {error}"
    );
    error
}

#[test]
fn absent_permissions_section_gives_default_and_leaves_everything_else_unchanged() {
    let (_folder, path) = config_with("");
    let config = yard_build_config::read(&path).unwrap();
    assert_eq!(config.permissions, MacosPermissions::default());
    assert_eq!(config.permissions.development_region, None);
    assert!(config.permissions.usage_descriptions.is_empty());
    assert!(config.permissions.localizations.is_empty());
    assert!(config.permissions.resource_access.is_empty());
    assert_eq!(config.name, "sample");
    assert_eq!(config.version, "1.0");
    assert_eq!(config.identifier, "com.example.sample");
    assert_eq!(config.url_scheme, "sample");

    for name in ["plain", "spaced", "other", "signed", "file-types"] {
        let parsed = yard_build_config::read(&under_test(name)).unwrap();
        assert_eq!(parsed.permissions, MacosPermissions::default(), "{name}");
    }
    let yard_config = yard_build_config::read(&yard().join("product.toml")).unwrap();
    assert_eq!(yard_config.permissions, MacosPermissions::default());

    for empty in ["[permissions]\n", "[permissions.macos]\n"] {
        let (_folder, path) = config_with(empty);
        let parsed = yard_build_config::read(&path).unwrap();
        assert_eq!(parsed.permissions, MacosPermissions::default(), "{empty:?}");
    }
}

#[test]
fn every_allowed_usage_description_key_is_accepted_without_a_resource() {
    let mut section = String::from("[permissions.macos.usage_descriptions]\n");
    let mut expected = BTreeMap::new();
    for (index, &key) in ALLOWED_USAGE_DESCRIPTIONS.iter().enumerate() {
        let text = format!("Allow access for feature {index}.");
        section.push_str(&format!("{key} = {text:?}\n"));
        expected.insert(key.to_owned(), text);
    }

    let (_folder, path) = config_with(&section);
    let config = yard_build_config::read(&path).unwrap();
    assert_eq!(config.permissions.development_region, None);
    assert_eq!(config.permissions.usage_descriptions, expected);
    assert!(config.permissions.localizations.is_empty());
    assert!(config.permissions.resource_access.is_empty());
}

#[test]
fn a_description_alone_without_a_resource_is_allowed_even_with_custom_entitlements() {
    let (_folder, path) = config_with(
        "[permissions.macos.usage_descriptions]\n\
         NSLocalNetworkUsageDescription = \"Discover devices on your local network.\"\n\
         NSScreenCaptureUsageDescription = \"Share a window during a call.\"\n",
    );
    let config = yard_build_config::read(&path).unwrap();
    assert_eq!(config.permissions.usage_descriptions.len(), 2);
    assert!(config.permissions.resource_access.is_empty());

    let (folder, path) = config_with(
        "[release.macos]\n\
         entitlements = \"app.entitlements\"\n\
         [permissions.macos.usage_descriptions]\n\
         NSCameraUsageDescription = \"Capture photos.\"\n",
    );
    std::fs::write(folder.path().join("app.entitlements"), "<plist/>").unwrap();
    let config = yard_build_config::read(&path).unwrap();
    assert_eq!(
        config
            .permissions
            .usage_descriptions
            .get("NSCameraUsageDescription")
            .map(String::as_str),
        Some("Capture photos.")
    );
    assert!(config.permissions.resource_access.is_empty());
    assert!(config.macos.entitlements.is_some());
}

#[test]
fn macos_resource_entitlements_match_hardened_runtime_keys() {
    let cases = [
        (MacosResource::Camera, "com.apple.security.device.camera"),
        (
            MacosResource::AudioInput,
            "com.apple.security.device.audio-input",
        ),
        (
            MacosResource::Location,
            "com.apple.security.personal-information.location",
        ),
        (
            MacosResource::Contacts,
            "com.apple.security.personal-information.addressbook",
        ),
        (
            MacosResource::Calendars,
            "com.apple.security.personal-information.calendars",
        ),
        (
            MacosResource::PhotosLibrary,
            "com.apple.security.personal-information.photos-library",
        ),
        (
            MacosResource::AppleEvents,
            "com.apple.security.automation.apple-events",
        ),
    ];
    for (resource, expected) in cases {
        assert_eq!(resource.entitlement(), expected);
    }
}

#[test]
fn resource_access_preserves_declared_order_and_accepts_all_seven_resources() {
    let (_folder, path) = config_with(
        "[permissions.macos]\n\
         resource_access = [\n\
           \"apple_events\",\n\
           \"camera\",\n\
           \"photos_library\",\n\
           \"audio_input\",\n\
           \"calendars\",\n\
           \"location\",\n\
           \"contacts\",\n\
         ]\n\
         [permissions.macos.usage_descriptions]\n\
         NSCameraUsageDescription = \"Camera access.\"\n\
         NSMicrophoneUsageDescription = \"Microphone access.\"\n\
         NSLocationUsageDescription = \"Location access.\"\n\
         NSContactsUsageDescription = \"Contacts access.\"\n\
         NSCalendarsFullAccessUsageDescription = \"Calendars access.\"\n\
         NSPhotoLibraryUsageDescription = \"Photos access.\"\n\
         NSAppleEventsUsageDescription = \"Apple Events access.\"\n",
    );
    let config = yard_build_config::read(&path).unwrap();
    assert_eq!(
        config.permissions.resource_access,
        [
            MacosResource::AppleEvents,
            MacosResource::Camera,
            MacosResource::PhotosLibrary,
            MacosResource::AudioInput,
            MacosResource::Calendars,
            MacosResource::Location,
            MacosResource::Contacts,
        ]
    );
}

#[test]
fn calendars_and_photos_resources_accept_each_of_their_usage_description_keys() {
    for calendar_key in [
        "NSCalendarsFullAccessUsageDescription",
        "NSCalendarsWriteOnlyAccessUsageDescription",
        "NSCalendarsUsageDescription",
    ] {
        let (_folder, path) = config_with(&format!(
            "[permissions.macos]\n\
             resource_access = [\"calendars\"]\n\
             [permissions.macos.usage_descriptions]\n\
             {calendar_key} = \"Manage your schedule.\"\n"
        ));
        let config = yard_build_config::read(&path).unwrap();
        assert_eq!(
            config.permissions.resource_access,
            [MacosResource::Calendars],
            "{calendar_key}"
        );
    }

    for photos_key in [
        "NSPhotoLibraryUsageDescription",
        "NSPhotoLibraryAddUsageDescription",
    ] {
        let (_folder, path) = config_with(&format!(
            "[permissions.macos]\n\
             resource_access = [\"photos_library\"]\n\
             [permissions.macos.usage_descriptions]\n\
             {photos_key} = \"Save exported images.\"\n"
        ));
        let config = yard_build_config::read(&path).unwrap();
        assert_eq!(
            config.permissions.resource_access,
            [MacosResource::PhotosLibrary],
            "{photos_key}"
        );
    }
}

#[test]
fn localizations_accept_safe_language_ids_partial_tables_and_exact_localized_text() {
    let base_text = "Capture \"photos\" & 'notes' (path: C:\\Captures).\nUsed only when requested.";
    let vi_text = "Chụp \"ảnh\" để đính kèm vào 'ghi chú' (C:\\Ảnh & Video).\nDùng cho tài liệu — không chia sẻ.";
    let en_gb_text = "Capture photos to attach to your notes.";
    let zh_text = "使用麥克風錄製語音備忘錄。";

    let (_folder, path) = config_with(
        "[permissions.macos]\n\
         development_region = \"en\"\n\
         resource_access = [\"camera\"]\n\
         \n\
         [permissions.macos.usage_descriptions]\n\
         NSCameraUsageDescription = \"Capture \\\"photos\\\" & 'notes' (path: C:\\\\Captures).\\nUsed only when requested.\"\n\
         NSMicrophoneUsageDescription = \"Record voice memos.\"\n\
         \n\
         [permissions.macos.localizations.vi]\n\
         NSCameraUsageDescription = \"Chụp \\\"ảnh\\\" để đính kèm vào 'ghi chú' (C:\\\\Ảnh & Video).\\nDùng cho tài liệu — không chia sẻ.\"\n\
         \n\
         [permissions.macos.localizations.\"en-GB\"]\n\
         NSCameraUsageDescription = \"Capture photos to attach to your notes.\"\n\
         \n\
         [permissions.macos.localizations.\"zh-Hant-TW\"]\n\
         NSMicrophoneUsageDescription = \"使用麥克風錄製語音備忘錄。\"\n",
    );
    let config = yard_build_config::read(&path).unwrap();
    assert_eq!(config.permissions.development_region.as_deref(), Some("en"));
    assert_eq!(
        config.permissions.usage_descriptions["NSCameraUsageDescription"],
        base_text
    );
    assert_eq!(config.permissions.localizations.len(), 3);
    assert_eq!(
        config.permissions.localizations["vi"]["NSCameraUsageDescription"],
        vi_text
    );
    assert_eq!(
        config.permissions.localizations["en-GB"]["NSCameraUsageDescription"],
        en_gb_text
    );
    assert_eq!(
        config.permissions.localizations["zh-Hant-TW"]["NSMicrophoneUsageDescription"],
        zh_text
    );
}

#[test]
fn unknown_keys_in_permissions_tables_are_refused() {
    refused(config_with("permissions = 3\n"), "permissions");
    refused(
        config_with("[permissions]\ncolour = 1\n"),
        "permissions.colour",
    );
    refused(
        config_with("[permissions]\nmacos = 3\n"),
        "permissions.macos",
    );
    refused(
        config_with("[permissions.macos]\ncolour = \"red\"\n"),
        "permissions.macos.colour",
    );
    refused(
        config_with(
            "[permissions.macos.usage_descriptions]\n\
             NSUnknownUsageDescription = \"Reason.\"\n",
        ),
        "permissions.macos.usage_descriptions.NSUnknownUsageDescription",
    );
    // macOS uses NSLocationUsageDescription, not iOS's WhenInUse key.
    refused(
        config_with(
            "[permissions.macos.usage_descriptions]\n\
             NSLocationWhenInUseUsageDescription = \"Reason.\"\n",
        ),
        "permissions.macos.usage_descriptions.NSLocationWhenInUseUsageDescription",
    );
}

#[test]
fn non_string_and_wrong_type_values_are_refused() {
    for (section, key) in [
        (
            "[permissions.macos]\ndevelopment_region = 42\n",
            "permissions.macos.development_region",
        ),
        (
            "[permissions.macos]\nusage_descriptions = \"camera\"\n",
            "permissions.macos.usage_descriptions",
        ),
        (
            "[permissions.macos.usage_descriptions]\nNSCameraUsageDescription = 42\n",
            "permissions.macos.usage_descriptions.NSCameraUsageDescription",
        ),
        (
            "[permissions.macos.usage_descriptions]\nNSCameraUsageDescription = true\n",
            "permissions.macos.usage_descriptions.NSCameraUsageDescription",
        ),
        (
            "[permissions.macos.usage_descriptions]\nNSCameraUsageDescription = [\"a\"]\n",
            "permissions.macos.usage_descriptions.NSCameraUsageDescription",
        ),
        (
            "[permissions.macos]\ndevelopment_region = \"en\"\nlocalizations = \"vi\"\n",
            "permissions.macos.localizations",
        ),
        (
            "[permissions.macos]\ndevelopment_region = \"en\"\n\
             [permissions.macos.usage_descriptions]\nNSCameraUsageDescription = \"Take photos.\"\n\
             [permissions.macos.localizations]\nvi = \"Chụp ảnh.\"\n",
            "permissions.macos.localizations.vi",
        ),
        (
            "[permissions.macos]\ndevelopment_region = \"en\"\n\
             [permissions.macos.usage_descriptions]\nNSCameraUsageDescription = \"Take photos.\"\n\
             [permissions.macos.localizations.vi]\nNSCameraUsageDescription = 123\n",
            "permissions.macos.localizations.vi.NSCameraUsageDescription",
        ),
        (
            "[permissions.macos]\nresource_access = \"camera\"\n",
            "permissions.macos.resource_access",
        ),
    ] {
        refused(config_with(section), key);
    }

    refused_naming(
        config_with("[permissions.macos]\nresource_access = [123]\n"),
        &[
            "permissions.macos.resource_access",
            "permissions.macos.resource_access[0]",
        ],
    );
}

#[test]
fn empty_and_blank_text_is_refused() {
    for value in ["\"\"", "\"   \"", "\"\\t\\n \""] {
        refused(
            config_with(&format!(
                "[permissions.macos]\ndevelopment_region = {value}\n"
            )),
            "permissions.macos.development_region",
        );
        refused(
            config_with(&format!(
                "[permissions.macos.usage_descriptions]\n\
                 NSCameraUsageDescription = {value}\n"
            )),
            "permissions.macos.usage_descriptions.NSCameraUsageDescription",
        );
        refused(
            config_with(&format!(
                "[permissions.macos]\ndevelopment_region = \"en\"\n\
                 [permissions.macos.usage_descriptions]\n\
                 NSCameraUsageDescription = \"Take photos.\"\n\
                 [permissions.macos.localizations.vi]\n\
                 NSCameraUsageDescription = {value}\n"
            )),
            "permissions.macos.localizations.vi.NSCameraUsageDescription",
        );
    }
}

#[test]
fn text_with_characters_xml_cannot_hold_is_refused() {
    for escaped in [
        "\\u0000", "\\u0001", "\\u000B", "\\u000C", "\\u001F", "\\uFFFE", "\\uFFFF",
    ] {
        refused(
            config_with(&format!(
                "[permissions.macos.usage_descriptions]\n\
                 NSCameraUsageDescription = \"Take {escaped} photos.\"\n"
            )),
            "permissions.macos.usage_descriptions.NSCameraUsageDescription",
        );
        refused(
            config_with(&format!(
                "[permissions.macos]\ndevelopment_region = \"en\"\n\
                 [permissions.macos.usage_descriptions]\n\
                 NSCameraUsageDescription = \"Take photos.\"\n\
                 [permissions.macos.localizations.vi]\n\
                 NSCameraUsageDescription = \"Chụp {escaped} ảnh.\"\n"
            )),
            "permissions.macos.localizations.vi.NSCameraUsageDescription",
        );
        refused(
            config_with(&format!(
                "[permissions.macos]\ndevelopment_region = \"en{escaped}\"\n"
            )),
            "permissions.macos.development_region",
        );
    }
}

#[test]
fn unsafe_localization_language_ids_are_refused() {
    for lang in ["../vi", "vi/x", "", "vi vn", "vi\\x", "..", "."] {
        let toml_key = format!("{lang:?}");
        let dotted = format!("permissions.macos.localizations.{lang}");
        refused_naming(
            config_with(&format!(
                "[permissions.macos]\ndevelopment_region = \"en\"\n\
                 [permissions.macos.usage_descriptions]\n\
                 NSCameraUsageDescription = \"Take photos.\"\n\
                 [permissions.macos.localizations.{toml_key}]\n\
                 NSCameraUsageDescription = \"Chụp ảnh.\"\n"
            )),
            &["permissions.macos.localizations", dotted.as_str()],
        );
    }
}

#[test]
fn localization_without_development_region_is_refused() {
    refused_naming(
        config_with(
            "[permissions.macos.usage_descriptions]\n\
             NSCameraUsageDescription = \"Take photos.\"\n\
             [permissions.macos.localizations.vi]\n\
             NSCameraUsageDescription = \"Chụp ảnh.\"\n",
        ),
        &[
            "permissions.macos.development_region",
            "permissions.macos.localizations",
        ],
    );
}

#[test]
fn localized_key_not_declared_in_base_table_is_refused() {
    refused(
        config_with(
            "[permissions.macos]\n\
             development_region = \"en\"\n\
             [permissions.macos.usage_descriptions]\n\
             NSCameraUsageDescription = \"Take photos.\"\n\
             [permissions.macos.localizations.vi]\n\
             NSMicrophoneUsageDescription = \"Ghi âm.\"\n",
        ),
        "permissions.macos.localizations.vi.NSMicrophoneUsageDescription",
    );
    refused(
        config_with(
            "[permissions.macos]\n\
             development_region = \"en\"\n\
             [permissions.macos.localizations.vi]\n\
             NSCameraUsageDescription = \"Chụp ảnh.\"\n",
        ),
        "permissions.macos.localizations.vi.NSCameraUsageDescription",
    );
    refused(
        config_with(
            "[permissions.macos]\n\
             development_region = \"en\"\n\
             [permissions.macos.usage_descriptions]\n\
             NSCameraUsageDescription = \"Take photos.\"\n\
             [permissions.macos.localizations.vi]\n\
             NSUnknownUsageDescription = \"X.\"\n",
        ),
        "permissions.macos.localizations.vi.NSUnknownUsageDescription",
    );
}

#[test]
fn unknown_or_duplicate_resources_are_refused() {
    for unknown in ["bluetooth", "microphone", "Camera", ""] {
        refused_naming(
            config_with(&format!(
                "[permissions.macos]\n\
                 resource_access = [{unknown:?}]\n\
                 [permissions.macos.usage_descriptions]\n\
                 NSCameraUsageDescription = \"Take photos.\"\n"
            )),
            &[
                "permissions.macos.resource_access",
                "permissions.macos.resource_access[0]",
            ],
        );
    }

    for dup in [
        "[\"camera\", \"camera\"]",
        "[\"camera\", \"audio_input\", \"camera\"]",
    ] {
        refused_naming(
            config_with(&format!(
                "[permissions.macos]\n\
                 resource_access = {dup}\n\
                 [permissions.macos.usage_descriptions]\n\
                 NSCameraUsageDescription = \"Take photos.\"\n\
                 NSMicrophoneUsageDescription = \"Record audio.\"\n"
            )),
            &[
                "permissions.macos.resource_access",
                "permissions.macos.resource_access[1]",
                "permissions.macos.resource_access[2]",
            ],
        );
    }
}

#[test]
fn resource_without_matching_usage_description_is_refused() {
    for (resource, expected_key) in [
        ("camera", "NSCameraUsageDescription"),
        ("audio_input", "NSMicrophoneUsageDescription"),
        ("location", "NSLocationUsageDescription"),
        ("contacts", "NSContactsUsageDescription"),
        ("calendars", "NSCalendarsFullAccessUsageDescription"),
        ("photos_library", "NSPhotoLibraryUsageDescription"),
        ("apple_events", "NSAppleEventsUsageDescription"),
    ] {
        let dotted = format!("permissions.macos.usage_descriptions.{expected_key}");
        refused_naming(
            config_with(&format!(
                "[permissions.macos]\n\
                 resource_access = [{resource:?}]\n\
                 [permissions.macos.usage_descriptions]\n\
                 NSBluetoothAlwaysUsageDescription = \"Connect accessories.\"\n"
            )),
            &[
                "permissions.macos.resource_access",
                "permissions.macos.usage_descriptions",
                dotted.as_str(),
                expected_key,
            ],
        );
    }
}

#[test]
fn resource_access_together_with_custom_entitlements_file_is_refused() {
    let (folder, path) = config_with(
        "[release.macos]\n\
         entitlements = \"app.entitlements\"\n\
         [permissions.macos]\n\
         resource_access = [\"camera\"]\n\
         [permissions.macos.usage_descriptions]\n\
         NSCameraUsageDescription = \"Take photos.\"\n",
    );
    std::fs::write(folder.path().join("app.entitlements"), "<plist/>").unwrap();
    refused_naming(
        (folder, path),
        &[
            "permissions.macos.resource_access",
            "release.macos.entitlements",
        ],
    );
}
