#![cfg(feature = "dev")]
//! Acceptance tests for `os-permissions` part B (YARD #37): writing macOS
//! bundle files (`Info.plist`, `Contents/Resources/<lang>.lproj/InfoPlist.strings`)
//! and the generated Hardened Runtime entitlements plist outside the bundle.
//!
//! Tested exclusively through existing public APIs (`xtask::info_plist`,
//! `xtask::lay_out`, `xtask::bundle_macos`, and `yard_build_config::read`);
//! no new public seam is required.

#[allow(dead_code)]
mod support;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use support::{
    FakeRunner, Plist, Recorded, assert_only_metadata, parse_plist, tempdir, under_test,
};
use xtask::{Captured, Interrupt, MacosArgs, Runner, Secrets, bundle_macos, info_plist, lay_out};
use yard_build_config::MacosResource;

const IDENTITY: &str = "Developer ID Application: YARD Test (YARDTEST01)";

/// Tricky base text covering Vietnamese, punctuation, double quotes,
/// backslashes, `&`, `<`, `>`, and a newline.
const TRICKY_BASE_CAMERA: &str =
    "Chụp ảnh & quay phim: \"A < B > C\" \\ (thử nghiệm — 100%; ok!)\nDòng thứ hai.";

/// Tricky localized text covering Vietnamese, punctuation, double quotes,
/// backslashes, `&`, `<`, `>`, and a newline.
const TRICKY_VI_CAMERA: &str =
    "Chụp ảnh để đính kèm: \"máy ảnh & <ống kính>\" \\ thư mục — tốt!\nNhấn Cho phép.";

const TRICKY_EN_GB_CAMERA: &str =
    "Capture colour \"photos\" & <clips> \\ folder (UK; 100%).\nSecond line.";

const BASE_MIC: &str = "Record audio for \"notes\" & <clips> \\ path.\nLine two.";

fn options(config: &Path, out: &Path) -> MacosArgs {
    MacosArgs {
        config: Some(config.to_owned()),
        out: Some(out.to_owned()),
        ..MacosArgs::default()
    }
}

/// Writes `<folder>/product.toml` with the `plain` product identity, its icon,
/// and `extra` appended.
fn write_config(folder: &Path, extra: &str) -> PathBuf {
    std::fs::copy(
        under_test("plain").with_file_name("icon.png"),
        folder.join("icon.png"),
    )
    .unwrap();
    let path = folder.join("product.toml");
    let mut text = String::from(
        "name = \"Lab\"\n\
         version = \"0.1.0\"\n\
         identifier = \"test.yard.lab\"\n\
         url_scheme = \"yardlab\"\n\
         icon = \"icon.png\"\n",
    );
    text.push_str(extra);
    std::fs::write(&path, text).unwrap();
    path
}

fn toml_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn lproj_dirs(app: &Path) -> Vec<String> {
    let mut dirs: Vec<String> = std::fs::read_dir(app.join("Contents/Resources"))
        .unwrap()
        .map(|entry| entry.unwrap())
        .filter(|entry| {
            entry.file_type().unwrap().is_dir()
                && entry.file_name().to_string_lossy().ends_with(".lproj")
        })
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    dirs.sort();
    dirs
}

fn walk_files(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut stack = vec![root.to_owned()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                stack.push(path);
            } else {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

fn flag_value<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.windows(2)
        .find(|pair| pair[0] == flag)
        .map(|pair| pair[1].as_str())
}

fn has_flag(args: &[String], flag: &str) -> bool {
    let prefix = format!("{flag}=");
    args.iter()
        .any(|arg| arg == flag || arg.starts_with(&prefix))
}

fn plutil_lint_paths(command: &Recorded) -> Vec<PathBuf> {
    if command.program != "plutil" || command.args.first().map(String::as_str) != Some("-lint") {
        return Vec::new();
    }
    command.args[1..]
        .iter()
        .filter(|arg| !arg.starts_with('-'))
        .map(PathBuf::from)
        .collect()
}

/// Parses a UTF-8 `.strings` file with one `"Key" = "value";` entry per
/// non-empty line, verifying that `"` and `\` are escaped and newlines are
/// kept as `\n` (never raw line breaks inside a value).
fn parse_strings_file(text: &str) -> BTreeMap<String, String> {
    assert!(
        !text.starts_with('\u{feff}'),
        "InfoPlist.strings should be UTF-8 without a BOM"
    );
    let mut map = BTreeMap::new();
    for (line_no, raw_line) in text.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let (key, rest) = parse_quoted_strings_token(line, line_no + 1);
        let rest = rest.trim_start();
        let rest = rest
            .strip_prefix('=')
            .unwrap_or_else(|| panic!("line {}: expected '=' in {line:?}", line_no + 1))
            .trim_start();
        let (value, rest) = parse_quoted_strings_token(rest, line_no + 1);
        assert_eq!(
            rest.trim(),
            ";",
            "line {}: expected trailing ';' in {line:?}",
            line_no + 1
        );
        assert!(
            map.insert(key.clone(), value).is_none(),
            "line {}: duplicate key {key:?}",
            line_no + 1
        );
    }
    map
}

fn parse_quoted_strings_token(input: &str, line_no: usize) -> (String, &str) {
    let rest = input
        .strip_prefix('"')
        .unwrap_or_else(|| panic!("line {line_no}: expected opening quote in {input:?}"));
    let mut out = String::new();
    let mut chars = rest.char_indices();
    while let Some((idx, ch)) = chars.next() {
        match ch {
            '"' => return (out, &rest[idx + 1..]),
            '\\' => {
                let (_, escaped) = chars
                    .next()
                    .unwrap_or_else(|| panic!("line {line_no}: dangling backslash in {input:?}"));
                match escaped {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    other => panic!("line {line_no}: unexpected escape \\{other} in {input:?}"),
                }
            }
            c => out.push(c),
        }
    }
    panic!("line {line_no}: unterminated quoted string in {input:?}");
}

type ObservedCodesign = (usize, Recorded, Option<(PathBuf, String)>);

#[derive(Default)]
struct ObservedBundleRun {
    command_count: usize,
    lints: Vec<(usize, PathBuf, String)>,
    codesigns: Vec<ObservedCodesign>,
}

fn install_observer(runner: &mut FakeRunner) -> Arc<Mutex<ObservedBundleRun>> {
    let observed = Arc::new(Mutex::new(ObservedBundleRun::default()));
    let hook_state = observed.clone();
    runner.on_command = Some(Box::new(move |command| {
        let mut state = hook_state.lock().unwrap();
        let index = state.command_count;
        state.command_count += 1;

        for path in plutil_lint_paths(command) {
            assert!(
                path.is_file(),
                "plutil -lint target must exist on disk when linted: {}",
                path.display()
            );
            let contents = std::fs::read_to_string(&path).unwrap_or_else(|error| {
                panic!(
                    "plutil -lint target must be readable UTF-8 ({}): {error}",
                    path.display()
                )
            });
            state.lints.push((index, path, contents));
        }

        if command.program == "codesign" {
            let entitlements = flag_value(&command.args, "--entitlements").map(|raw| {
                let path = PathBuf::from(raw);
                assert!(
                    path.is_file(),
                    "codesign --entitlements target must exist on disk when signing: {}",
                    path.display()
                );
                let contents = std::fs::read_to_string(&path).unwrap_or_else(|error| {
                    panic!(
                        "codesign --entitlements file must be readable UTF-8 ({}): {error}",
                        path.display()
                    )
                });
                (path, contents)
            });
            state.codesigns.push((index, command.clone(), entitlements));
        }
    }));
    observed
}

#[test]
fn info_plist_without_permissions_is_byte_identical_to_baseline() {
    let product = yard_build_config::read(&under_test("plain")).unwrap();
    let actual = info_plist(&product, &[]);
    let expected = include_str!("configs/no_file_types/Info.plist").replace("\r\n", "\n");
    assert_eq!(actual.as_bytes(), expected.as_bytes());
    assert!(!actual.contains("CFBundleDevelopmentRegion"));
    assert!(!actual.contains("UsageDescription"));
}

#[test]
fn info_plist_writes_development_region_and_xml_escaped_usage_descriptions() {
    let temp = tempdir();
    let config = write_config(
        temp.path(),
        &format!(
            "\n[permissions.macos]\n\
             development_region = \"en\"\n\
             \n\
             [permissions.macos.usage_descriptions]\n\
             NSCameraUsageDescription = {}\n\
             NSMicrophoneUsageDescription = {}\n\
             NSLocalNetworkUsageDescription = \"Discover devices on the local network.\"\n",
            toml_string(TRICKY_BASE_CAMERA),
            toml_string(BASE_MIC),
        ),
    );
    let product = yard_build_config::read(&config).unwrap();
    let raw = info_plist(&product, &[]);

    assert!(
        raw.contains("<key>CFBundleDevelopmentRegion</key><string>en</string>"),
        "expected CFBundleDevelopmentRegion entry in Info.plist:\n{raw}"
    );
    assert!(
        raw.contains("<key>NSCameraUsageDescription</key><string>")
            && raw.contains("&amp;")
            && raw.contains("&lt;")
            && raw.contains("&gt;"),
        "expected XML-escaped NSCameraUsageDescription in Info.plist:\n{raw}"
    );

    let parsed = parse_plist(&raw);
    assert_eq!(
        parsed.get("CFBundleDevelopmentRegion"),
        Some(&Plist::string("en"))
    );
    assert_eq!(
        parsed.get("NSCameraUsageDescription"),
        Some(&Plist::string(TRICKY_BASE_CAMERA))
    );
    assert_eq!(
        parsed.get("NSMicrophoneUsageDescription"),
        Some(&Plist::string(BASE_MIC))
    );
    assert_eq!(
        parsed.get("NSLocalNetworkUsageDescription"),
        Some(&Plist::string("Discover devices on the local network."))
    );

    // Without development_region: only usage descriptions appear.
    let no_region_dir = tempdir();
    let no_region_cfg = write_config(
        no_region_dir.path(),
        "\n[permissions.macos.usage_descriptions]\n\
         NSCameraUsageDescription = \"Take photos & <videos>.\"\n",
    );
    let no_region_product = yard_build_config::read(&no_region_cfg).unwrap();
    let no_region_raw = info_plist(&no_region_product, &[]);
    let no_region_plist = parse_plist(&no_region_raw);
    assert_eq!(
        no_region_plist.get("CFBundleDevelopmentRegion"),
        None,
        "CFBundleDevelopmentRegion must be omitted when unset"
    );
    assert_eq!(
        no_region_plist.get("NSCameraUsageDescription"),
        Some(&Plist::string("Take photos & <videos>."))
    );

    // With development_region only and no usage_descriptions: region is written.
    let region_only_dir = tempdir();
    let region_only_cfg = write_config(
        region_only_dir.path(),
        "\n[permissions.macos]\ndevelopment_region = \"vi\"\n",
    );
    let region_only_product = yard_build_config::read(&region_only_cfg).unwrap();
    let region_only_plist = parse_plist(&info_plist(&region_only_product, &[]));
    assert_eq!(
        region_only_plist.get("CFBundleDevelopmentRegion"),
        Some(&Plist::string("vi"))
    );
}

#[test]
fn lay_out_writes_utf8_infoplist_strings_with_escapes_and_skips_when_empty() {
    // 1. No localizations: no *.lproj directory, and no entitlements file inside the bundle.
    let no_loc_dir = tempdir();
    let binary = no_loc_dir.path().join("yard-bin");
    std::fs::write(&binary, b"bin").unwrap();
    let no_loc_cfg = write_config(
        no_loc_dir.path(),
        "\n[permissions.macos]\n\
         development_region = \"en\"\n\
         resource_access = [\"camera\"]\n\
         \n\
         [permissions.macos.usage_descriptions]\n\
         NSCameraUsageDescription = \"Capture photos.\"\n",
    );
    let product = yard_build_config::read(&no_loc_cfg).unwrap();
    let out_dir = no_loc_dir.path().join("stage");
    std::fs::create_dir_all(&out_dir).unwrap();
    let app = lay_out(&product, &MacosArgs::default(), &binary, &out_dir, None).unwrap();

    assert!(
        lproj_dirs(&app).is_empty(),
        "no .lproj directories should be written without localizations: {:?}",
        lproj_dirs(&app)
    );
    let plist_files: Vec<PathBuf> = walk_files(&app)
        .into_iter()
        .filter(|path| path.extension().is_some_and(|ext| ext == "plist"))
        .collect();
    assert_eq!(
        plist_files,
        [app.join("Contents/Info.plist")],
        "no entitlements plist may be written inside the .app bundle"
    );

    // 2. Multiple localizations (including partial and hyphenated language tags) with tricky text.
    let loc_dir = tempdir();
    let binary = loc_dir.path().join("yard-bin");
    std::fs::write(&binary, b"bin").unwrap();
    let zh_mic = "錄製音訊：\"麥克風\" & <設定> \\ 路徑\n第二行。";
    let loc_cfg = write_config(
        loc_dir.path(),
        &format!(
            "\n[permissions.macos]\n\
             development_region = \"en\"\n\
             \n\
             [permissions.macos.usage_descriptions]\n\
             NSCameraUsageDescription = {}\n\
             NSMicrophoneUsageDescription = {}\n\
             NSContactsUsageDescription = \"Read contacts to autocomplete recipients.\"\n\
             \n\
             [permissions.macos.localizations.vi]\n\
             NSCameraUsageDescription = {}\n\
             \n\
             [permissions.macos.localizations.\"en-GB\"]\n\
             NSCameraUsageDescription = {}\n\
             \n\
             [permissions.macos.localizations.\"zh-Hant-TW\"]\n\
             NSMicrophoneUsageDescription = {}\n",
            toml_string(TRICKY_BASE_CAMERA),
            toml_string(BASE_MIC),
            toml_string(TRICKY_VI_CAMERA),
            toml_string(TRICKY_EN_GB_CAMERA),
            toml_string(zh_mic),
        ),
    );
    let product = yard_build_config::read(&loc_cfg).unwrap();
    let out_dir = loc_dir.path().join("stage");
    std::fs::create_dir_all(&out_dir).unwrap();
    let app = lay_out(&product, &MacosArgs::default(), &binary, &out_dir, None).unwrap();

    assert_eq!(
        lproj_dirs(&app),
        ["en-GB.lproj", "vi.lproj", "zh-Hant-TW.lproj"],
        "only declared localizations create .lproj directories"
    );

    let vi_path = app.join("Contents/Resources/vi.lproj/InfoPlist.strings");
    let vi_raw = std::fs::read_to_string(&vi_path)
        .expect("Contents/Resources/vi.lproj/InfoPlist.strings must be valid UTF-8");
    assert_eq!(
        vi_raw
            .lines()
            .filter(|line| !line.trim().is_empty())
            .count(),
        1,
        "one line per key (newline must be escaped as \\n): {vi_raw:?}"
    );
    assert!(
        vi_raw.contains("\\\"") && vi_raw.contains("\\\\") && vi_raw.contains("\\n"),
        "quotes, backslashes, and newlines must be escaped in .strings: {vi_raw:?}"
    );
    assert!(
        vi_raw.contains('&')
            && vi_raw.contains('<')
            && !vi_raw.contains("&amp;")
            && !vi_raw.contains("&lt;"),
        ".strings must not XML-escape & or <: {vi_raw:?}"
    );

    for (lang, expected_entries) in &product.permissions.localizations {
        let strings_path = app
            .join("Contents/Resources")
            .join(format!("{lang}.lproj"))
            .join("InfoPlist.strings");
        let text = std::fs::read_to_string(&strings_path)
            .unwrap_or_else(|error| panic!("could not read {}: {error}", strings_path.display()));
        assert_eq!(
            text.lines().filter(|line| !line.trim().is_empty()).count(),
            expected_entries.len(),
            "{lang}: expected one line per localized key: {text:?}"
        );
        let parsed = parse_strings_file(&text);
        assert_eq!(
            &parsed, expected_entries,
            "{lang}: InfoPlist.strings entries must round-trip"
        );
    }

    // Partial localization leaves untranslated keys out of vi.lproj so Info.plist stays the fallback.
    let vi_parsed = parse_strings_file(&vi_raw);
    assert!(!vi_parsed.contains_key("NSMicrophoneUsageDescription"));
    assert!(!vi_parsed.contains_key("NSContactsUsageDescription"));

    let info_plist_parsed =
        parse_plist(&std::fs::read_to_string(app.join("Contents/Info.plist")).unwrap());
    assert_eq!(
        info_plist_parsed.get("CFBundleDevelopmentRegion"),
        Some(&Plist::string("en"))
    );
    assert_eq!(
        info_plist_parsed.get("NSCameraUsageDescription"),
        Some(&Plist::string(TRICKY_BASE_CAMERA))
    );
    assert_eq!(
        info_plist_parsed.get("NSMicrophoneUsageDescription"),
        Some(&Plist::string(BASE_MIC))
    );
}

#[test]
fn cli_ad_hoc_bundles_permissions_lints_all_files_before_signing_and_cleans_staging() {
    for dev in [false, true] {
        let temp = tempdir();
        let out = temp.path().join("out");
        let config = write_config(
            temp.path(),
            &format!(
                "\n[permissions.macos]\n\
                 development_region = \"en\"\n\
                 resource_access = [\"camera\", \"audio_input\"]\n\
                 \n\
                 [permissions.macos.usage_descriptions]\n\
                 NSCameraUsageDescription = {}\n\
                 NSMicrophoneUsageDescription = {}\n\
                 \n\
                 [permissions.macos.localizations.vi]\n\
                 NSCameraUsageDescription = {}\n\
                 \n\
                 [permissions.macos.localizations.\"en-GB\"]\n\
                 NSCameraUsageDescription = {}\n",
                toml_string(TRICKY_BASE_CAMERA),
                toml_string(BASE_MIC),
                toml_string(TRICKY_VI_CAMERA),
                toml_string(TRICKY_EN_GB_CAMERA),
            ),
        );
        let mut runner = FakeRunner::new(temp.path());
        let observed = install_observer(&mut runner);
        let bundled = bundle_macos(
            &MacosArgs {
                dev,
                ..options(&config, &out)
            },
            &Secrets::default(),
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap();

        let observed = observed.lock().unwrap();
        assert!(
            !observed.codesigns.is_empty(),
            "dev={dev}: expected codesign commands"
        );
        let first_codesign_index = observed.codesigns[0].0;

        // Locate the staged bundle from the Info.plist lint.
        let staged_info = observed
            .lints
            .iter()
            .find(|(_, path, _)| path.ends_with("Lab.app/Contents/Info.plist"))
            .map(|(_, path, _)| path.clone())
            .expect("plutil -lint must run on Contents/Info.plist");
        let staged_app = staged_info.parent().unwrap().parent().unwrap().to_owned();
        let staging_dir = staged_app.parent().unwrap().to_owned();
        assert_eq!(
            staging_dir.parent(),
            Some(out.as_path()),
            "staging folder lives inside out"
        );

        // Extract the entitlements path passed to ad hoc signing.
        let signing_calls: Vec<_> = observed
            .codesigns
            .iter()
            .filter(|(_, cmd, _)| !cmd.args.iter().any(|arg| arg == "--verify"))
            .collect();
        if dev {
            assert_eq!(
                signing_calls.len(),
                2,
                "dev ad hoc signs binary then app: {:?}",
                signing_calls
            );
            assert_eq!(
                signing_calls[0].1.args.last().map(String::as_str),
                Some(
                    staged_app
                        .join("Contents/MacOS/Lab-bin")
                        .to_string_lossy()
                        .as_ref()
                )
            );
            assert_eq!(
                signing_calls[1].1.args.last().map(String::as_str),
                Some(staged_app.to_string_lossy().as_ref())
            );
        } else {
            assert_eq!(
                signing_calls.len(),
                1,
                "production ad hoc signs the app: {:?}",
                signing_calls
            );
            assert_eq!(
                signing_calls[0].1.args.last().map(String::as_str),
                Some(staged_app.to_string_lossy().as_ref())
            );
        }

        let (ent_path, ent_text) = signing_calls[0]
            .2
            .clone()
            .expect("ad hoc signing must pass --entitlements for resource_access");
        for (_, cmd, ent) in &signing_calls {
            let (seen_path, _) = ent.as_ref().unwrap_or_else(|| {
                panic!("dev={dev}: every signing codesign must pass --entitlements: {cmd:?}")
            });
            assert_eq!(
                seen_path, &ent_path,
                "dev={dev}: binary and app must use the same generated entitlements file"
            );
        }

        // Verify codesign --verify does NOT pass --entitlements.
        let verify_calls: Vec<_> = observed
            .codesigns
            .iter()
            .filter(|(_, cmd, _)| cmd.args.iter().any(|arg| arg == "--verify"))
            .collect();
        assert_eq!(verify_calls.len(), 1);
        assert!(verify_calls[0].2.is_none());

        // Generated entitlements live outside the .app bundle inside the staging folder.
        assert!(
            !ent_path.starts_with(&staged_app),
            "generated entitlements must be outside the .app bundle: {}",
            ent_path.display()
        );
        assert!(
            ent_path.starts_with(&staging_dir),
            "generated entitlements must live in the staging folder {}: {}",
            staging_dir.display(),
            ent_path.display()
        );

        // Entitlements plist contents.
        assert!(
            ent_text.contains("<key>com.apple.security.device.camera</key><true/>")
                && ent_text.contains("<key>com.apple.security.device.audio-input</key><true/>"),
            "expected <key>entitlement</key><true/> entries:\n{ent_text}"
        );
        let ent_plist = parse_plist(&ent_text);
        let Plist::Dict(ent_entries) = &ent_plist else {
            panic!("entitlements plist root must be a dict: {ent_plist:?}");
        };
        assert_eq!(
            ent_entries.len(),
            2,
            "only declared entitlements: {ent_entries:?}"
        );
        assert_eq!(
            ent_plist.get(MacosResource::Camera.entitlement()),
            Some(&Plist::Bool(true))
        );
        assert_eq!(
            ent_plist.get(MacosResource::AudioInput.entitlement()),
            Some(&Plist::Bool(true))
        );

        // Info.plist, each InfoPlist.strings, and entitlements are all linted before any codesign.
        let expected_lints = [
            staged_app.join("Contents/Info.plist"),
            staged_app.join("Contents/Resources/vi.lproj/InfoPlist.strings"),
            staged_app.join("Contents/Resources/en-GB.lproj/InfoPlist.strings"),
            ent_path.clone(),
        ];
        for expected in &expected_lints {
            let matching: Vec<_> = observed
                .lints
                .iter()
                .filter(|(_, path, _)| path == expected)
                .collect();
            assert!(
                !matching.is_empty(),
                "dev={dev}: expected plutil -lint on {}, saw {:?}",
                expected.display(),
                observed.lints.iter().map(|(_, p, _)| p).collect::<Vec<_>>()
            );
            for (lint_index, _, _) in matching {
                assert!(
                    *lint_index < first_codesign_index,
                    "dev={dev}: plutil -lint on {} (cmd #{lint_index}) must precede first codesign (cmd #{first_codesign_index})",
                    expected.display()
                );
            }
        }

        // Staging folder and entitlements file are gone after the run.
        assert!(!staging_dir.exists(), "staging folder must be removed");
        assert!(
            !ent_path.exists(),
            "generated entitlements file must be removed"
        );
        assert_eq!(
            entries(&out),
            ["Lab.app", "Lab.app.dSYM"],
            "only the published app and its dSYM remain"
        );
        assert_eq!(bundled.app, out.join("Lab.app"));

        // Published bundle holds Info.plist + .lproj files and no extra plist.
        let published_plists: Vec<PathBuf> = walk_files(&bundled.app)
            .into_iter()
            .filter(|path| path.extension().is_some_and(|ext| ext == "plist"))
            .collect();
        assert_eq!(published_plists, [bundled.app.join("Contents/Info.plist")]);
        assert_eq!(lproj_dirs(&bundled.app), ["en-GB.lproj", "vi.lproj"]);
    }
}

#[test]
fn cli_developer_id_signing_uses_generated_entitlements_for_binary_and_app() {
    let temp = tempdir();
    let out = temp.path().join("out");
    let dmg_line = if cfg!(unix) {
        "dmg = true\n"
    } else {
        "dmg = false\n"
    };
    let config = write_config(
        temp.path(),
        &format!(
            "\n[release.macos]\n\
             {dmg_line}\
             [release.macos.signing]\n\
             identity = \"{IDENTITY}\"\n\
             notarize = false\n\
             \n\
             [permissions.macos]\n\
             development_region = \"en\"\n\
             resource_access = [\n\
                 \"camera\",\n\
                 \"audio_input\",\n\
                 \"location\",\n\
                 \"contacts\",\n\
                 \"calendars\",\n\
                 \"photos_library\",\n\
                 \"apple_events\",\n\
             ]\n\
             \n\
             [permissions.macos.usage_descriptions]\n\
             NSCameraUsageDescription = \"Camera\"\n\
             NSMicrophoneUsageDescription = \"Microphone\"\n\
             NSLocationUsageDescription = \"Location\"\n\
             NSContactsUsageDescription = \"Contacts\"\n\
             NSCalendarsFullAccessUsageDescription = \"Calendars\"\n\
             NSPhotoLibraryUsageDescription = \"Photos\"\n\
             NSAppleEventsUsageDescription = \"Apple Events\"\n\
             \n\
             [permissions.macos.localizations.vi]\n\
             NSCameraUsageDescription = {}\n",
            toml_string(TRICKY_VI_CAMERA),
        ),
    );
    let mut runner = FakeRunner::new(temp.path());
    let observed = install_observer(&mut runner);
    let bundled = bundle_macos(
        &options(&config, &out),
        &Secrets::default(),
        &Interrupt::default(),
        &mut runner,
    )
    .unwrap();

    let observed = observed.lock().unwrap();
    let first_codesign_index = observed.codesigns[0].0;
    let staged_info = observed
        .lints
        .iter()
        .find(|(_, path, _)| path.ends_with("Lab.app/Contents/Info.plist"))
        .map(|(_, path, _)| path.clone())
        .expect("Info.plist must be linted");
    let staged_app = staged_info.parent().unwrap().parent().unwrap().to_owned();
    let staging_dir = staged_app.parent().unwrap().to_owned();
    let staged_bin = staged_app.join("Contents/MacOS/Lab");

    let binary_sign = observed
        .codesigns
        .iter()
        .find(|(_, cmd, _)| {
            !cmd.args.iter().any(|arg| arg == "--verify")
                && cmd.args.last().map(String::as_str)
                    == Some(staged_bin.to_string_lossy().as_ref())
        })
        .expect("Developer ID must sign the binary");
    let app_sign = observed
        .codesigns
        .iter()
        .find(|(_, cmd, _)| {
            !cmd.args.iter().any(|arg| arg == "--verify")
                && cmd.args.last().map(String::as_str)
                    == Some(staged_app.to_string_lossy().as_ref())
        })
        .expect("Developer ID must sign the app bundle");
    assert!(
        binary_sign.0 < app_sign.0,
        "binary must be signed before app"
    );

    let (bin_ent_path, ent_text) = binary_sign
        .2
        .clone()
        .expect("Developer ID binary signing must receive --entitlements");
    let (app_ent_path, _) = app_sign
        .2
        .clone()
        .expect("Developer ID app signing must receive --entitlements");
    assert_eq!(bin_ent_path, app_ent_path);
    assert_eq!(flag_value(&binary_sign.1.args, "--sign"), Some(IDENTITY));
    assert_eq!(flag_value(&app_sign.1.args, "--sign"), Some(IDENTITY));
    assert_eq!(
        flag_value(&binary_sign.1.args, "--options"),
        Some("runtime")
    );
    assert_eq!(flag_value(&app_sign.1.args, "--options"), Some("runtime"));

    // Outside bundle, inside staging, linted before signing.
    assert!(!bin_ent_path.starts_with(&staged_app));
    assert!(bin_ent_path.starts_with(&staging_dir));
    for expected in [
        staged_app.join("Contents/Info.plist"),
        staged_app.join("Contents/Resources/vi.lproj/InfoPlist.strings"),
        bin_ent_path.clone(),
    ] {
        let lint = observed
            .lints
            .iter()
            .find(|(_, path, _)| path == &expected)
            .unwrap_or_else(|| panic!("expected plutil -lint on {}", expected.display()));
        assert!(lint.0 < first_codesign_index);
    }

    // All 7 Hardened Runtime entitlements are present as <true/>.
    let ent_plist = parse_plist(&ent_text);
    let Plist::Dict(ent_entries) = &ent_plist else {
        panic!("entitlements root must be a dict: {ent_plist:?}");
    };
    let all_resources = [
        MacosResource::Camera,
        MacosResource::AudioInput,
        MacosResource::Location,
        MacosResource::Contacts,
        MacosResource::Calendars,
        MacosResource::PhotosLibrary,
        MacosResource::AppleEvents,
    ];
    assert_eq!(ent_entries.len(), all_resources.len());
    for resource in all_resources {
        let key = resource.entitlement();
        assert!(
            ent_text.contains(&format!("<key>{key}</key><true/>")),
            "missing <key>{key}</key><true/> in entitlements:\n{ent_text}"
        );
        assert_eq!(ent_plist.get(key), Some(&Plist::Bool(true)));
    }

    // On Unix with dmg = true, DMG signing must NOT carry --entitlements.
    #[cfg(unix)]
    {
        assert!(bundled.dmg.is_some());
        let dmg_sign = observed
            .codesigns
            .iter()
            .find(|(_, cmd, _)| cmd.args.last().is_some_and(|arg| arg.ends_with(".dmg")))
            .expect("Developer ID must sign the DMG");
        assert!(
            dmg_sign.2.is_none() && !has_flag(&dmg_sign.1.args, "--entitlements"),
            "DMG codesign must not pass --entitlements: {:?}",
            dmg_sign.1.args
        );
    }

    assert!(!staging_dir.exists(), "staging folder must be removed");
    assert!(
        !bin_ent_path.exists(),
        "generated entitlements file must be removed"
    );
    assert!(bundled.app.is_dir());
}

#[test]
fn cli_without_resource_access_writes_no_entitlements_and_passes_no_flag() {
    // Both ad hoc and Developer ID without resource_access pass no --entitlements and lint no extra file.
    for signing_section in [
        "",
        &format!("\n[release.macos.signing]\nidentity = \"{IDENTITY}\"\nnotarize = false\n"),
    ] {
        let temp = tempdir();
        let out = temp.path().join("out");
        let config = write_config(
            temp.path(),
            &format!(
                "{signing_section}\
                 \n[permissions.macos]\n\
                 development_region = \"en\"\n\
                 \n\
                 [permissions.macos.usage_descriptions]\n\
                 NSCameraUsageDescription = \"Take photos.\"\n\
                 NSLocalNetworkUsageDescription = \"Find devices.\"\n\
                 \n\
                 [permissions.macos.localizations.vi]\n\
                 NSCameraUsageDescription = \"Chụp ảnh.\"\n"
            ),
        );
        let mut runner = FakeRunner::new(temp.path());
        let observed = install_observer(&mut runner);
        bundle_macos(
            &options(&config, &out),
            &Secrets::default(),
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap();

        let observed = observed.lock().unwrap();
        let staged_info = observed
            .lints
            .iter()
            .find(|(_, path, _)| path.ends_with("Lab.app/Contents/Info.plist"))
            .map(|(_, path, _)| path.clone())
            .expect("Info.plist must be linted");
        let staged_app = staged_info.parent().unwrap().parent().unwrap().to_owned();
        let staging_dir = staged_app.parent().unwrap().to_owned();

        let mut linted: Vec<PathBuf> = observed.lints.iter().map(|(_, p, _)| p.clone()).collect();
        linted.sort();
        let mut expected = vec![
            staged_app.join("Contents/Info.plist"),
            staged_app.join("Contents/Resources/vi.lproj/InfoPlist.strings"),
        ];
        expected.sort();
        assert_eq!(
            linted, expected,
            "without resource_access, only Info.plist and InfoPlist.strings should be linted"
        );
        for (_, cmd, ent) in &observed.codesigns {
            assert!(
                ent.is_none() && !has_flag(&cmd.args, "--entitlements"),
                "without resource_access or custom entitlements, codesign must not pass --entitlements: {cmd:?}"
            );
        }
        assert!(!staging_dir.exists());
    }

    // Custom [release.macos].entitlements alongside usage_descriptions (no resource_access) still works.
    let temp = tempdir();
    let out = temp.path().join("out");
    let custom_entitlements = temp.path().join("custom.plist");
    std::fs::write(
        &custom_entitlements,
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
             <key>com.apple.security.cs.allow-jit</key><true/>\n\
         </dict>\n\
         </plist>\n",
    )
    .unwrap();
    let config = write_config(
        temp.path(),
        "\n[release.macos]\n\
         entitlements = \"custom.plist\"\n\
         \n\
         [permissions.macos.usage_descriptions]\n\
         NSLocalNetworkUsageDescription = \"Find devices.\"\n",
    );
    let mut runner = FakeRunner::new(temp.path());
    let observed = install_observer(&mut runner);
    bundle_macos(
        &options(&config, &out),
        &Secrets::default(),
        &Interrupt::default(),
        &mut runner,
    )
    .unwrap();
    let observed = observed.lock().unwrap();
    let signing_call = observed
        .codesigns
        .iter()
        .find(|(_, cmd, _)| !cmd.args.iter().any(|arg| arg == "--verify"))
        .unwrap();
    assert_eq!(
        signing_call
            .2
            .as_ref()
            .map(|(p, _)| p.canonicalize().unwrap()),
        Some(custom_entitlements.canonicalize().unwrap()),
        "custom [release.macos].entitlements must continue to be passed when resource_access is empty"
    );
}

#[test]
fn cli_bad_permissions_fixtures_stop_before_compiling() {
    let cases = [
        (
            "unknown_key",
            "\n[permissions.macos.usage_descriptions]\nNSNotARealUsageDescription = \"nope\"\n",
        ),
        (
            "undescribed_resource",
            "\n[permissions.macos]\nresource_access = [\"camera\"]\n",
        ),
        (
            "localization_without_development_region",
            "\n[permissions.macos.usage_descriptions]\n\
             NSCameraUsageDescription = \"Camera\"\n\
             [permissions.macos.localizations.vi]\n\
             NSCameraUsageDescription = \"Máy ảnh\"\n",
        ),
        (
            "localization_of_undeclared_key",
            "\n[permissions.macos]\n\
             development_region = \"en\"\n\
             [permissions.macos.usage_descriptions]\n\
             NSCameraUsageDescription = \"Camera\"\n\
             [permissions.macos.localizations.vi]\n\
             NSMicrophoneUsageDescription = \"Micrô\"\n",
        ),
        (
            "path_unsafe_language_id",
            "\n[permissions.macos]\n\
             development_region = \"en\"\n\
             [permissions.macos.usage_descriptions]\n\
             NSCameraUsageDescription = \"Camera\"\n\
             [permissions.macos.localizations.\"../evil\"]\n\
             NSCameraUsageDescription = \"Nope\"\n",
        ),
        (
            "xml_invalid_control_char",
            "\n[permissions.macos.usage_descriptions]\n\
             NSCameraUsageDescription = \"bad\\u0000text\"\n",
        ),
        (
            "both_entitlement_sources",
            "\n[release.macos]\n\
             entitlements = \"entitlements.plist\"\n\
             [permissions.macos]\n\
             resource_access = [\"camera\"]\n\
             [permissions.macos.usage_descriptions]\n\
             NSCameraUsageDescription = \"Camera\"\n",
        ),
    ];

    for (label, extra) in cases {
        let temp = tempdir();
        std::fs::write(
            temp.path().join("entitlements.plist"),
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict/></plist>\n",
        )
        .unwrap();
        let config = write_config(temp.path(), extra);
        let out = temp.path().join("out");
        let mut runner = FakeRunner::new(temp.path());
        let failure = bundle_macos(
            &options(&config, &out),
            &Secrets::default(),
            &Interrupt::default(),
            &mut runner,
        )
        .expect_err(&format!("{label}: bad permissions fixture must be refused"));
        assert_eq!(failure.step, "config", "{label}: {failure}");
        assert!(failure.is_refusal(), "{label}: {failure}");
        assert_only_metadata(&runner);
        assert!(
            !out.exists(),
            "{label}: no output folder should be created for a refused config"
        );
    }
}

/// Wraps `FakeRunner` and fails `plutil -lint` specifically when linting a
/// file outside the `.app` bundle (i.e. the generated entitlements plist).
struct FailOutsideBundleLintRunner {
    inner: FakeRunner,
    failed_outside_lint: bool,
}

impl Runner for FailOutsideBundleLintRunner {
    fn run(&mut self, command: &mut Command) -> Result<(), String> {
        let is_plutil = command.get_program() == "plutil";
        let args: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        if is_plutil
            && args.first().map(String::as_str) == Some("-lint")
            && args[1..]
                .iter()
                .filter(|arg| !arg.starts_with('-'))
                .any(|path| !path.contains(".app"))
        {
            self.failed_outside_lint = true;
            // Record it through inner then fail.
            self.inner.fail = Some("plutil");
            let result = self.inner.run(command);
            self.inner.fail = None;
            return result;
        }
        self.inner.run(command)
    }

    fn output(&mut self, command: &mut Command) -> Result<Vec<u8>, String> {
        self.inner.output(command)
    }

    fn report(&mut self, command: &mut Command) -> Result<(bool, Vec<u8>), String> {
        self.inner.report(command)
    }

    fn input(&mut self, command: &mut Command, input: &[u8]) -> Result<Vec<u8>, String> {
        self.inner.input(command, input)
    }

    fn capture(&mut self, command: &mut Command) -> Result<Captured, String> {
        self.inner.capture(command)
    }
}

#[test]
fn cli_lint_failure_stops_before_signing_and_cleans_staging() {
    let fixture = "\n[permissions.macos]\n\
                   development_region = \"en\"\n\
                   resource_access = [\"camera\"]\n\
                   \n\
                   [permissions.macos.usage_descriptions]\n\
                   NSCameraUsageDescription = \"Camera\"\n\
                   \n\
                   [permissions.macos.localizations.vi]\n\
                   NSCameraUsageDescription = \"Chụp ảnh\"\n";

    // Case 1: plutil -lint fails on InfoPlist.strings.
    let temp = tempdir();
    let out = temp.path().join("out");
    let config = write_config(temp.path(), fixture);
    let mut runner = FakeRunner::new(temp.path());
    runner.fail_containing = Some("InfoPlist.strings");
    let failure = bundle_macos(
        &options(&config, &out),
        &Secrets::default(),
        &Interrupt::default(),
        &mut runner,
    )
    .expect_err("a failing InfoPlist.strings lint must fail the bundle");
    assert!(!failure.is_refusal(), "{failure}");
    assert!(
        !runner.commands.iter().any(|cmd| cmd.program == "codesign"),
        "no codesign may run after InfoPlist.strings lint fails: {:?}",
        runner.programs()
    );
    assert!(
        entries(&out).is_empty(),
        "staging folder and app must not remain after lint failure: {:?}",
        entries(&out)
    );

    // Case 2: plutil -lint fails on the generated entitlements file outside the bundle.
    let temp = tempdir();
    let out = temp.path().join("out");
    let config = write_config(temp.path(), fixture);
    let mut runner = FailOutsideBundleLintRunner {
        inner: FakeRunner::new(temp.path()),
        failed_outside_lint: false,
    };
    let failure = bundle_macos(
        &options(&config, &out),
        &Secrets::default(),
        &Interrupt::default(),
        &mut runner,
    )
    .expect_err("a failing entitlements lint must fail the bundle");
    assert!(
        runner.failed_outside_lint,
        "expected plutil -lint to run on the generated entitlements file outside the bundle"
    );
    assert!(!failure.is_refusal(), "{failure}");
    assert!(
        !runner
            .inner
            .commands
            .iter()
            .any(|cmd| cmd.program == "codesign"),
        "no codesign may run after entitlements lint fails: {:?}",
        runner.inner.programs()
    );
    assert!(
        entries(&out).is_empty(),
        "staging folder and app must not remain after entitlements lint failure: {:?}",
        entries(&out)
    );
}

#[cfg(target_os = "macos")]
fn run_checked(command: &mut Command) -> String {
    let output = command.output().unwrap_or_else(|error| {
        panic!("could not run {command:?}: {error}");
    });
    assert!(
        output.status.success(),
        "{command:?} failed ({}):\nstdout: {}\nstderr: {}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// On macOS, verifies the generated `Info.plist`, `InfoPlist.strings`, and
/// entitlements plist with the real `/usr/bin/plutil`, and checks localized
/// lookup and base fallback with both `plutil -convert json` and Foundation's
/// `NSBundle` (via `osascript -l JavaScript`).
#[cfg(target_os = "macos")]
#[test]
fn macos_real_plutil_and_bundle_lookup_round_trip_permissions() {
    let temp = tempdir();
    let out = temp.path().join("out");
    let config = write_config(
        temp.path(),
        &format!(
            "\n[permissions.macos]\n\
             development_region = \"en\"\n\
             resource_access = [\"camera\", \"audio_input\"]\n\
             \n\
             [permissions.macos.usage_descriptions]\n\
             NSCameraUsageDescription = {}\n\
             NSMicrophoneUsageDescription = {}\n\
             \n\
             [permissions.macos.localizations.vi]\n\
             NSCameraUsageDescription = {}\n\
             \n\
             [permissions.macos.localizations.\"en-GB\"]\n\
             NSCameraUsageDescription = {}\n",
            toml_string(TRICKY_BASE_CAMERA),
            toml_string(BASE_MIC),
            toml_string(TRICKY_VI_CAMERA),
            toml_string(TRICKY_EN_GB_CAMERA),
        ),
    );

    let captured_entitlements: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let real_linted_count: Arc<Mutex<usize>> = Arc::new(Mutex::new(0));
    let ent_capture = captured_entitlements.clone();
    let lint_counter = real_linted_count.clone();

    let mut runner = FakeRunner::new(temp.path());
    runner.on_command = Some(Box::new(move |command| {
        for path in plutil_lint_paths(command) {
            // Run the REAL macOS plutil -lint on every staged file xtask asks to lint.
            run_checked(Command::new("plutil").arg("-lint").arg(&path));
            *lint_counter.lock().unwrap() += 1;
            if !path.to_string_lossy().contains(".app") {
                *ent_capture.lock().unwrap() = Some(std::fs::read_to_string(&path).unwrap());
            }
        }
    }));

    let bundled = bundle_macos(
        &options(&config, &out),
        &Secrets::default(),
        &Interrupt::default(),
        &mut runner,
    )
    .unwrap();

    assert_eq!(
        *real_linted_count.lock().unwrap(),
        4,
        "expected real plutil -lint on Info.plist, vi.lproj/InfoPlist.strings, en-GB.lproj/InfoPlist.strings, and entitlements"
    );

    // 1. Real plutil -lint and -extract on the published Info.plist.
    let info_plist_path = bundled.app.join("Contents/Info.plist");
    run_checked(Command::new("plutil").arg("-lint").arg(&info_plist_path));
    let extract_raw = |key: &str| -> String {
        let raw = run_checked(
            Command::new("plutil")
                .args(["-extract", key, "raw", "-o", "-"])
                .arg(&info_plist_path),
        );
        raw.strip_suffix('\n').unwrap_or(&raw).to_owned()
    };
    assert_eq!(extract_raw("CFBundleDevelopmentRegion"), "en");
    assert_eq!(extract_raw("NSCameraUsageDescription"), TRICKY_BASE_CAMERA);
    assert_eq!(extract_raw("NSMicrophoneUsageDescription"), BASE_MIC);

    // 2. Real plutil -lint and -convert json on each InfoPlist.strings.
    let vi_strings = bundled
        .app
        .join("Contents/Resources/vi.lproj/InfoPlist.strings");
    run_checked(Command::new("plutil").arg("-lint").arg(&vi_strings));
    let vi_json: serde_json::Value = serde_json::from_str(&run_checked(
        Command::new("plutil")
            .args(["-convert", "json", "-o", "-"])
            .arg(&vi_strings),
    ))
    .unwrap();
    assert_eq!(
        vi_json,
        serde_json::json!({ "NSCameraUsageDescription": TRICKY_VI_CAMERA })
    );
    assert!(
        vi_json.get("NSMicrophoneUsageDescription").is_none(),
        "untranslated key must fall back to Info.plist"
    );

    let en_gb_strings = bundled
        .app
        .join("Contents/Resources/en-GB.lproj/InfoPlist.strings");
    run_checked(Command::new("plutil").arg("-lint").arg(&en_gb_strings));
    let en_gb_json: serde_json::Value = serde_json::from_str(&run_checked(
        Command::new("plutil")
            .args(["-convert", "json", "-o", "-"])
            .arg(&en_gb_strings),
    ))
    .unwrap();
    assert_eq!(
        en_gb_json,
        serde_json::json!({ "NSCameraUsageDescription": TRICKY_EN_GB_CAMERA })
    );

    // 3. Real plutil -lint and -convert json on the generated entitlements plist.
    let ent_text = captured_entitlements
        .lock()
        .unwrap()
        .clone()
        .expect("generated entitlements plist must have been linted");
    let ent_copy = temp.path().join("captured-entitlements.plist");
    std::fs::write(&ent_copy, &ent_text).unwrap();
    run_checked(Command::new("plutil").arg("-lint").arg(&ent_copy));
    let ent_json: serde_json::Value = serde_json::from_str(&run_checked(
        Command::new("plutil")
            .args(["-convert", "json", "-o", "-"])
            .arg(&ent_copy),
    ))
    .unwrap();
    assert_eq!(
        ent_json,
        serde_json::json!({
            "com.apple.security.device.camera": true,
            "com.apple.security.device.audio-input": true,
        })
    );

    // 4. Real macOS NSBundle lookup in separate processes with process-local
    //    preferred languages (`-AppleLanguages` argument domain; never touching
    //    the user's global defaults) so Foundation itself picks the localization
    //    and falls back to the base Info.plist.
    let jxa = r#"
ObjC.import("Foundation");
function run(argv) {
    var bundle = $.NSBundle.bundleWithPath(argv[0]);
    var locDict = bundle.localizedInfoDictionary;
    var hasMicOverride = !locDict.isNil()
        && !locDict.objectForKey("NSMicrophoneUsageDescription").isNil();
    return JSON.stringify({
        dev: ObjC.unwrap(bundle.developmentLocalization),
        localizations: ObjC.deepUnwrap(bundle.localizations),
        preferred: ObjC.deepUnwrap(bundle.preferredLocalizations),
        camera: ObjC.unwrap(bundle.objectForInfoDictionaryKey("NSCameraUsageDescription")),
        mic: ObjC.unwrap(bundle.objectForInfoDictionaryKey("NSMicrophoneUsageDescription")),
        has_mic_override: hasMicOverride,
    });
}
"#;
    let lookup_in = |language: &str| -> serde_json::Value {
        serde_json::from_str(&run_checked(
            Command::new("osascript")
                .args(["-l", "JavaScript", "-e", jxa, "--"])
                .arg(&bundled.app)
                .args(["-AppleLanguages", &format!("({language})")]),
        ))
        .unwrap()
    };

    let vi_lookup = lookup_in("vi");
    assert_eq!(vi_lookup["dev"], "en");
    let mut found_langs: Vec<String> = vi_lookup["localizations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect();
    found_langs.sort();
    assert_eq!(found_langs, ["en", "en-GB", "vi"]);
    assert_eq!(vi_lookup["preferred"][0], "vi");
    assert_eq!(vi_lookup["camera"], TRICKY_VI_CAMERA);
    assert_eq!(vi_lookup["mic"], BASE_MIC);
    assert_eq!(vi_lookup["has_mic_override"], false);

    let en_lookup = lookup_in("en");
    assert_eq!(en_lookup["preferred"][0], "en");
    assert_eq!(en_lookup["camera"], TRICKY_BASE_CAMERA);
    assert_eq!(en_lookup["mic"], BASE_MIC);
    assert_eq!(en_lookup["has_mic_override"], false);

    let en_gb_lookup = lookup_in("en-GB");
    assert_eq!(en_gb_lookup["preferred"][0], "en-GB");
    assert_eq!(en_gb_lookup["camera"], TRICKY_EN_GB_CAMERA);
    assert_eq!(en_gb_lookup["mic"], BASE_MIC);
    assert_eq!(en_gb_lookup["has_mic_override"], false);
}
