#![cfg(feature = "dev")]
//! Acceptance tests for `os-permissions` part C (YARD #37): the packaging
//! fixture at `examples/os_permissions_fixture/product.toml`.
//!
//! All tests in this binary share `SERIAL` so the tracing-capture check in the
//! CLI test never races with another test hitting the same callsites without a
//! subscriber.

#[allow(dead_code)]
mod support;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use support::{FakeRunner, Plist, Recorded, parse_plist, tempdir};
use xtask::{Interrupt, MacosArgs, Secrets, bundle_macos};
use yard_build_config::MacosResource;

#[cfg(target_os = "macos")]
use std::process::Command;
#[cfg(target_os = "macos")]
use xtask::lay_out;

const CAMERA_KEY: &str = "NSCameraUsageDescription";
const MIC_KEY: &str = "NSMicrophoneUsageDescription";

static SERIAL: Mutex<()> = Mutex::new(());

fn fixture_path() -> PathBuf {
    xtask::repository().join("examples/os_permissions_fixture/product.toml")
}

fn read_fixture() -> (PathBuf, yard_build_config::BuildConfig) {
    let path = fixture_path();
    let product = yard_build_config::read(&path)
        .unwrap_or_else(|error| panic!("could not read fixture {}: {error}", path.display()));
    (path, product)
}

fn is_vietnamese_diacritic_char(ch: char) -> bool {
    const EXTRA_VIETNAMESE: &str = "ÀÁÂÃÈÉÊÌÍÒÓÔÕÙÚÝàáâãèéêìíòóôõùúýĂăĐđĨĩŨũƠơƯư";
    matches!(ch, '\u{1EA0}'..='\u{1EF9}') || EXTRA_VIETNAMESE.contains(ch)
}

fn is_vietnamese_combining_mark(ch: char) -> bool {
    matches!(
        ch,
        '\u{0300}'
            | '\u{0301}'
            | '\u{0302}'
            | '\u{0303}'
            | '\u{0306}'
            | '\u{0309}'
            | '\u{031B}'
            | '\u{0323}'
    )
}

fn has_vietnamese_diacritic(text: &str) -> bool {
    let mut prev_latin = false;
    for ch in text.chars() {
        if is_vietnamese_diacritic_char(ch) {
            return true;
        }
        if prev_latin && is_vietnamese_combining_mark(ch) {
            return true;
        }
        prev_latin = ch.is_ascii_alphabetic() || is_vietnamese_diacritic_char(ch);
    }
    false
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
        let rest = rest
            .trim_start()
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
    lints: Vec<(usize, PathBuf)>,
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
            state.lints.push((index, path));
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
fn fixture_reads_with_yard_identity_and_expected_macos_permissions() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());

    let (fixture, product) = read_fixture();
    assert!(
        !fixture.with_file_name("Cargo.toml").exists(),
        "examples/os_permissions_fixture must not be a Cargo crate"
    );

    // Identity matches app/yard/product.toml and the icon resolves to an existing file.
    let yard_path = xtask::repository().join("app/yard/product.toml");
    let yard = yard_build_config::read(&yard_path)
        .unwrap_or_else(|error| panic!("could not read {}: {error}", yard_path.display()));
    assert_eq!(product.name, yard.name);
    assert_eq!(product.version, yard.version);
    assert_eq!(product.identifier, yard.identifier);
    assert_eq!(product.url_scheme, yard.url_scheme);
    assert!(
        product.icon.is_file(),
        "fixture icon path must resolve to an existing file: {}",
        product.icon.display()
    );

    // Unsigned (ad hoc) packaging with generated resource entitlements.
    assert!(
        product.macos.signing.is_none(),
        "fixture must bundle unsigned (ad hoc)"
    );
    assert!(
        product.macos.entitlements.is_none(),
        "fixture must not declare custom [release.macos].entitlements"
    );

    // [permissions.macos]: development region, base usage descriptions, vi localization, resources.
    assert_eq!(
        product.permissions.development_region.as_deref(),
        Some("en")
    );

    let base_keys: Vec<&str> = product
        .permissions
        .usage_descriptions
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(base_keys, [CAMERA_KEY, MIC_KEY]);
    let en_camera = &product.permissions.usage_descriptions[CAMERA_KEY];
    let en_mic = &product.permissions.usage_descriptions[MIC_KEY];
    assert!(!en_camera.trim().is_empty());
    assert!(!en_mic.trim().is_empty());

    let loc_langs: Vec<&str> = product
        .permissions
        .localizations
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(loc_langs, ["vi"]);
    let vi = &product.permissions.localizations["vi"];
    let vi_keys: Vec<&str> = vi.keys().map(String::as_str).collect();
    assert_eq!(vi_keys, [CAMERA_KEY, MIC_KEY]);

    for (key, base_text) in [(CAMERA_KEY, en_camera), (MIC_KEY, en_mic)] {
        let text = &vi[key];
        assert!(!text.trim().is_empty(), "vi {key} must be non-empty");
        assert!(
            has_vietnamese_diacritic(text),
            "vi {key} must contain Vietnamese letters with diacritics: {text:?}"
        );
        assert_ne!(
            text, base_text,
            "vi {key} should be localized rather than identical to the English base text"
        );
    }

    assert_eq!(
        product.permissions.resource_access.len(),
        2,
        "expected camera and audio_input resources: {:?}",
        product.permissions.resource_access
    );
    assert!(
        product
            .permissions
            .resource_access
            .contains(&MacosResource::Camera),
        "expected camera in resource_access: {:?}",
        product.permissions.resource_access
    );
    assert!(
        product
            .permissions
            .resource_access
            .contains(&MacosResource::AudioInput),
        "expected audio_input in resource_access: {:?}",
        product.permissions.resource_access
    );
    let mut entitlements: Vec<&str> = product
        .permissions
        .resource_access
        .iter()
        .map(|resource| resource.entitlement())
        .collect();
    entitlements.sort();
    assert_eq!(
        entitlements,
        [
            "com.apple.security.device.audio-input",
            "com.apple.security.device.camera",
        ]
    );
}

#[test]
fn cli_bundles_fixture_unsigned_with_permissions_entitlements_and_quiet_logs() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());

    let (fixture, product) = read_fixture();
    let temp = tempdir();
    let out = temp.path().join("out");
    let mut runner = FakeRunner::new(temp.path());
    let observed = install_observer(&mut runner);

    let (bundled, span_names, fields) = yard_log_capture::capture_logs(|trace| {
        let bundled = bundle_macos(
            &MacosArgs {
                package: Some("yard".into()),
                config: Some(fixture.clone()),
                out: Some(out.clone()),
                ..MacosArgs::default()
            },
            &Secrets::default(),
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap();
        let groups = trace.groups();
        let names = groups
            .iter()
            .map(|group| group.name.clone())
            .collect::<Vec<_>>();
        let fields = groups
            .into_iter()
            .flat_map(|group| std::iter::once(("group".into(), group.name)).chain(group.fields))
            .chain(trace.lines().into_iter().flat_map(|line| {
                std::iter::once(("message".into(), line.message)).chain(line.fields)
            }))
            .chain(
                trace
                    .records()
                    .into_iter()
                    .map(|record| ("diagnostic".into(), record.message)),
            )
            .collect::<Vec<(String, String)>>();
        (bundled, names, fields)
    });

    // `cargo build` built `yard` with `PRODUCT_CONFIG` pointing at the fixture.
    let build = runner
        .commands
        .iter()
        .find(|cmd| cmd.program == "cargo" && cmd.args.first().map(String::as_str) == Some("build"))
        .expect("expected cargo build command");
    assert_eq!(flag_value(&build.args, "-p"), Some("yard"));
    let product_config_env = build
        .envs
        .iter()
        .find(|(key, _)| key == "PRODUCT_CONFIG")
        .and_then(|(_, value)| value.as_deref())
        .expect("PRODUCT_CONFIG must be passed to cargo build");
    assert_eq!(
        Path::new(product_config_env).canonicalize().unwrap(),
        fixture.canonicalize().unwrap()
    );

    assert_eq!(bundled.app, out.join("yard.app"));
    assert_eq!(entries(&out), ["yard.app", "yard.app.dSYM"]);

    // Published Info.plist holds CFBundleDevelopmentRegion and both base usage descriptions.
    let info_plist =
        parse_plist(&std::fs::read_to_string(bundled.app.join("Contents/Info.plist")).unwrap());
    assert_eq!(
        info_plist.get("CFBundleName"),
        Some(&Plist::string(&product.name))
    );
    assert_eq!(
        info_plist.get("CFBundleIdentifier"),
        Some(&Plist::string(&product.identifier))
    );
    assert_eq!(
        info_plist.get("CFBundleShortVersionString"),
        Some(&Plist::string(&product.version))
    );
    assert_eq!(
        info_plist.get("CFBundleDevelopmentRegion"),
        Some(&Plist::string("en"))
    );
    assert_eq!(
        info_plist.get(CAMERA_KEY),
        Some(&Plist::string(
            &product.permissions.usage_descriptions[CAMERA_KEY]
        ))
    );
    assert_eq!(
        info_plist.get(MIC_KEY),
        Some(&Plist::string(
            &product.permissions.usage_descriptions[MIC_KEY]
        ))
    );

    // Published vi.lproj/InfoPlist.strings holds both localized keys, and no extra plist exists inside the app.
    assert_eq!(lproj_dirs(&bundled.app), ["vi.lproj"]);
    let vi_strings_text = std::fs::read_to_string(
        bundled
            .app
            .join("Contents/Resources/vi.lproj/InfoPlist.strings"),
    )
    .expect("vi.lproj/InfoPlist.strings must be valid UTF-8");
    let vi_parsed = parse_strings_file(&vi_strings_text);
    assert_eq!(vi_parsed, product.permissions.localizations["vi"]);

    let published_plists: Vec<PathBuf> = walk_files(&bundled.app)
        .into_iter()
        .filter(|path| path.extension().is_some_and(|ext| ext == "plist"))
        .collect();
    assert_eq!(published_plists, [bundled.app.join("Contents/Info.plist")]);

    // Generated entitlements reached ad hoc codesign, lived outside the bundle in staging,
    // were linted with plutil before signing, and were removed afterwards.
    let observed = observed.lock().unwrap();
    assert!(
        !observed.codesigns.is_empty(),
        "expected codesign commands for unsigned ad hoc bundle"
    );
    let first_codesign_index = observed.codesigns[0].0;

    let staged_info = observed
        .lints
        .iter()
        .find(|(_, path)| path.ends_with("yard.app/Contents/Info.plist"))
        .map(|(_, path)| path.clone())
        .expect("plutil -lint must run on Contents/Info.plist");
    let staged_app = staged_info.parent().unwrap().parent().unwrap().to_owned();
    let staging_dir = staged_app.parent().unwrap().to_owned();

    let signing_calls: Vec<_> = observed
        .codesigns
        .iter()
        .filter(|(_, cmd, _)| !cmd.args.iter().any(|arg| arg == "--verify"))
        .collect();
    assert_eq!(
        signing_calls.len(),
        1,
        "ad hoc production bundle signs the app once: {signing_calls:?}"
    );
    assert_eq!(flag_value(&signing_calls[0].1.args, "--sign"), Some("-"));
    assert_eq!(
        signing_calls[0].1.args.last().map(String::as_str),
        Some(staged_app.to_string_lossy().as_ref())
    );

    let (ent_path, ent_text) = signing_calls[0]
        .2
        .clone()
        .expect("ad hoc codesign must receive --entitlements for resource_access");
    assert!(
        !ent_path.starts_with(&staged_app),
        "generated entitlements must live outside the .app bundle: {}",
        ent_path.display()
    );
    assert!(
        ent_path.starts_with(&staging_dir),
        "generated entitlements must live inside staging {}: {}",
        staging_dir.display(),
        ent_path.display()
    );

    let ent_plist = parse_plist(&ent_text);
    let Plist::Dict(ent_entries) = &ent_plist else {
        panic!("entitlements plist root must be a dict: {ent_plist:?}");
    };
    assert_eq!(
        ent_entries.len(),
        2,
        "expected exactly two entitlements: {ent_entries:?}"
    );
    assert_eq!(
        ent_plist.get("com.apple.security.device.camera"),
        Some(&Plist::Bool(true))
    );
    assert_eq!(
        ent_plist.get("com.apple.security.device.audio-input"),
        Some(&Plist::Bool(true))
    );

    for expected in [
        staged_app.join("Contents/Info.plist"),
        staged_app.join("Contents/Resources/vi.lproj/InfoPlist.strings"),
        ent_path.clone(),
    ] {
        let lint = observed
            .lints
            .iter()
            .find(|(_, path)| path == &expected)
            .unwrap_or_else(|| panic!("expected plutil -lint on {}", expected.display()));
        assert!(
            lint.0 < first_codesign_index,
            "plutil -lint on {} must precede codesign",
            expected.display()
        );
    }

    assert!(!staging_dir.exists(), "staging folder must be removed");
    assert!(
        !ent_path.exists(),
        "generated entitlements file must be removed"
    );

    // Bundle logs captured the expected lifecycle groups and never leaked the fixture's texts.
    assert!(
        span_names.iter().any(|name| name == "build-config-read")
            && span_names.iter().any(|name| name == "bundle-macos"),
        "expected build-config-read and bundle-macos spans to be captured: {span_names:?}"
    );
    let sensitive_texts: Vec<&str> = product
        .permissions
        .usage_descriptions
        .values()
        .chain(product.permissions.localizations["vi"].values())
        .map(String::as_str)
        .collect();
    for (key, value) in fields.iter() {
        for secret in &sensitive_texts {
            assert!(
                !key.contains(secret) && !value.contains(secret),
                "bundle log leaked fixture description {secret:?} in {key:?}={value:?}"
            );
        }
        for forbidden in [
            "InfoPlist.strings",
            "Info.plist",
            ".lproj",
            "entitlements.plist",
        ] {
            assert!(
                !key.contains(forbidden) && !value.contains(forbidden),
                "bundle log leaked internal path token {forbidden:?} in {key:?}={value:?}"
            );
        }
    }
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

#[cfg(target_os = "macos")]
#[test]
fn macos_real_lay_out_plutil_and_bundle_lookup_round_trip_fixture() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());

    let (_fixture, product) = read_fixture();
    let en_camera = &product.permissions.usage_descriptions[CAMERA_KEY];
    let en_mic = &product.permissions.usage_descriptions[MIC_KEY];
    let vi = &product.permissions.localizations["vi"];
    let vi_camera = &vi[CAMERA_KEY];
    let vi_mic = &vi[MIC_KEY];

    let temp = tempdir();
    let binary = temp.path().join("yard-bin");
    std::fs::write(&binary, b"bin").unwrap();
    let stage = temp.path().join("stage");
    std::fs::create_dir_all(&stage).unwrap();

    let app = lay_out(&product, &MacosArgs::default(), &binary, &stage, None).unwrap();

    // 1. Real plutil -lint and -extract on Info.plist.
    let info_plist_path = app.join("Contents/Info.plist");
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
    assert_eq!(&extract_raw(CAMERA_KEY), en_camera);
    assert_eq!(&extract_raw(MIC_KEY), en_mic);

    // 2. Real plutil -lint and -convert json on vi.lproj/InfoPlist.strings.
    let vi_strings_path = app.join("Contents/Resources/vi.lproj/InfoPlist.strings");
    run_checked(Command::new("plutil").arg("-lint").arg(&vi_strings_path));
    let vi_json: serde_json::Value = serde_json::from_str(&run_checked(
        Command::new("plutil")
            .args(["-convert", "json", "-o", "-"])
            .arg(&vi_strings_path),
    ))
    .unwrap();
    assert_eq!(
        vi_json,
        serde_json::json!({
            CAMERA_KEY: vi_camera,
            MIC_KEY: vi_mic,
        })
    );

    // 3. Real Foundation NSBundle lookup in separate processes with process-local
    //    `-AppleLanguages` so both Vietnamese and English texts round-trip.
    let jxa = r#"
ObjC.import("Foundation");
function run(argv) {
    var bundle = $.NSBundle.bundleWithPath(argv[0]);
    return JSON.stringify({
        dev: ObjC.unwrap(bundle.developmentLocalization),
        localizations: ObjC.deepUnwrap(bundle.localizations),
        preferred: ObjC.deepUnwrap(bundle.preferredLocalizations),
        camera: ObjC.unwrap(bundle.objectForInfoDictionaryKey("NSCameraUsageDescription")),
        mic: ObjC.unwrap(bundle.objectForInfoDictionaryKey("NSMicrophoneUsageDescription")),
    });
}
"#;
    let lookup_in = |language: &str| -> serde_json::Value {
        serde_json::from_str(&run_checked(
            Command::new("osascript")
                .args(["-l", "JavaScript", "-e", jxa, "--"])
                .arg(&app)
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
        .map(|value| value.as_str().unwrap().to_owned())
        .collect();
    found_langs.sort();
    assert_eq!(found_langs, ["en", "vi"]);
    assert_eq!(vi_lookup["preferred"][0], "vi");
    assert_eq!(vi_lookup["camera"], vi_camera.as_str());
    assert_eq!(vi_lookup["mic"], vi_mic.as_str());

    let en_lookup = lookup_in("en");
    assert_eq!(en_lookup["preferred"][0], "en");
    assert_eq!(en_lookup["camera"], en_camera.as_str());
    assert_eq!(en_lookup["mic"], en_mic.as_str());
}
