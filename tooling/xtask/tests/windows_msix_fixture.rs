#![cfg(feature = "dev")]
//! Acceptance tests for `windows-msix` part D (YARD #38): the packaging
//! fixture at `examples/windows_msix_fixture/product.toml`.

#[allow(dead_code)]
mod support;

use std::collections::BTreeSet;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use support::{FakeRunner, tempdir};
use xtask::{
    Interrupt, MsixPreview, MsixProfile, WindowsArgs, WindowsFormat, WindowsHost, msix_manifest,
    preview_msix,
};

const NS_FOUNDATION: &str = "http://schemas.microsoft.com/appx/manifest/foundation/windows10";
const NS_UAP: &str = "http://schemas.microsoft.com/appx/manifest/uap/windows10";
const NS_UAP3: &str = "http://schemas.microsoft.com/appx/manifest/uap/windows10/3";
const NS_UAP10: &str = "http://schemas.microsoft.com/appx/manifest/uap/windows10/10";
const NS_RESCAP: &str =
    "http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities";

fn fixture_dir() -> PathBuf {
    xtask::repository().join("examples/windows_msix_fixture")
}

fn fixture_path() -> PathBuf {
    fixture_dir().join("product.toml")
}

fn read_fixture() -> (PathBuf, yard_build_config::BuildConfig) {
    let path = fixture_path();
    let product = yard_build_config::read(&path)
        .unwrap_or_else(|error| panic!("could not read fixture {}: {error}", path.display()));
    (path, product)
}

fn parse_version_quad(version: &str) -> Option<(u16, u16, u16, u16)> {
    let parts: Vec<&str> = version.split('.').collect();
    if parts.len() != 4 {
        return None;
    }
    Some((
        parts[0].parse().ok()?,
        parts[1].parse().ok()?,
        parts[2].parse().ok()?,
        parts[3].parse().ok()?,
    ))
}

fn child_ns<'a, 'input>(
    node: roxmltree::Node<'a, 'input>,
    ns: &str,
    local: &str,
) -> Option<roxmltree::Node<'a, 'input>> {
    node.children().find(|child| {
        child.is_element()
            && child.tag_name().namespace() == Some(ns)
            && child.tag_name().name() == local
    })
}

fn child_any_ns<'a, 'input>(
    node: roxmltree::Node<'a, 'input>,
    namespaces: &[&str],
    local: &str,
) -> Option<roxmltree::Node<'a, 'input>> {
    node.children().find(|child| {
        child.is_element()
            && child
                .tag_name()
                .namespace()
                .is_some_and(|ns| namespaces.contains(&ns))
            && child.tag_name().name() == local
    })
}

fn extension_parameters<'a>(
    ext: roxmltree::Node<'a, 'a>,
    child: roxmltree::Node<'a, 'a>,
) -> Option<&'a str> {
    ext.attribute((NS_UAP10, "Parameters"))
        .or_else(|| child.attribute("Parameters"))
}

fn find_xmllint() -> Option<PathBuf> {
    static XMLLINT: OnceLock<Option<PathBuf>> = OnceLock::new();
    XMLLINT
        .get_or_init(|| {
            let preferred = Path::new("/usr/bin/xmllint");
            if preferred.is_file() {
                return Some(preferred.to_path_buf());
            }
            let status = Command::new("xmllint").arg("--version").output().ok()?;
            status.status.success().then(|| PathBuf::from("xmllint"))
        })
        .clone()
}

fn assert_well_formed_xml(xml: &str) {
    roxmltree::Document::parse(xml).expect("manifest must be well-formed XML");
    let Some(xmllint) = find_xmllint() else {
        return;
    };
    let mut child = Command::new(xmllint)
        .args(["--noout", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("xmllint should run");
    if let Err(err) = child.stdin.take().unwrap().write_all(xml.as_bytes()) {
        assert_eq!(
            err.kind(),
            std::io::ErrorKind::BrokenPipe,
            "writing manifest to xmllint stdin failed: {err}"
        );
    }
    let out = child.wait_with_output().expect("xmllint should finish");
    assert!(
        out.status.success(),
        "xmllint --noout rejected manifest as not well-formed:\n{}\n--- manifest ---\n{xml}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn schema_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/msix-schemas")
}

fn validate_with_xmllint(xmllint: &Path, xml_path: &Path) -> std::process::Output {
    let schema = schema_dir().join("AppxManifestSchema.xsd");
    Command::new(xmllint)
        .args(["--noout", "--schema"])
        .arg(&schema)
        .arg(xml_path)
        .output()
        .expect("xmllint should run")
}

fn resolve_manifest_asset(out: &Path, rel: &str) -> PathBuf {
    rel.split(['\\', '/']).fold(out.to_path_buf(), |acc, part| {
        assert!(
            !part.is_empty() && part != "." && part != "..",
            "logo path must be clean and relative: {rel:?}"
        );
        acc.join(part)
    })
}

fn assert_png_dimensions(path: &Path, expected_size: (u32, u32)) {
    let bytes = std::fs::read(path)
        .unwrap_or_else(|err| panic!("expected logo PNG at {}: {err}", path.display()));
    let decoded = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
        .unwrap_or_else(|err| panic!("logo at {} is not a valid PNG: {err}", path.display()));
    assert_eq!(
        (decoded.width(), decoded.height()),
        expected_size,
        "unexpected decoded dimensions for {}",
        path.display()
    );
}

fn rustc_env<'a>(lines: &'a [String], key: &str) -> Option<&'a str> {
    let prefix = format!("cargo:rustc-env={key}=");
    lines.iter().find_map(|line| line.strip_prefix(&prefix))
}

#[test]
fn fixture_folder_is_not_a_crate_and_workspace_excludes_it() {
    let dir = fixture_dir();
    assert!(dir.is_dir(), "fixture folder must exist: {}", dir.display());
    assert!(
        !dir.join("Cargo.toml").exists(),
        "examples/windows_msix_fixture must not contain a Cargo.toml"
    );

    let root_manifest_path = xtask::repository().join("Cargo.toml");
    let root_manifest_text = std::fs::read_to_string(&root_manifest_path)
        .unwrap_or_else(|err| panic!("could not read {}: {err}", root_manifest_path.display()));
    let root_manifest: toml::Table = toml::from_str(&root_manifest_text)
        .unwrap_or_else(|err| panic!("could not parse {}: {err}", root_manifest_path.display()));
    let exclude = root_manifest
        .get("workspace")
        .and_then(toml::Value::as_table)
        .and_then(|workspace| workspace.get("exclude"))
        .and_then(toml::Value::as_array)
        .expect("root Cargo.toml must declare workspace.exclude");
    let excluded: Vec<&str> = exclude.iter().filter_map(toml::Value::as_str).collect();
    assert!(
        excluded.contains(&"examples/windows_msix_fixture"),
        "root Cargo.toml workspace.exclude must include \"examples/windows_msix_fixture\": {excluded:?}"
    );
}

#[test]
fn fixture_reads_with_yard_identity_file_type_update_url_and_msix_profile() {
    let (_fixture, product) = read_fixture();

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

    // One [[file_types]] entry with a name, at least one extension, and a MIME type.
    assert_eq!(
        product.file_types.len(),
        1,
        "fixture must declare exactly one [[file_types]] entry: {:?}",
        product.file_types
    );
    let file_type = &product.file_types[0];
    assert!(
        !file_type.name.trim().is_empty(),
        "fixture file_types[0].name must be non-empty"
    );
    assert!(
        !file_type.extensions.is_empty(),
        "fixture file_types[0].extensions must be non-empty"
    );
    assert!(
        file_type.mime_type.contains('/'),
        "fixture file_types[0].mime_type must be a MIME type: {:?}",
        file_type.mime_type
    );

    // An https:// example update feed so MSIX builds can demonstrate emptying it.
    let update_url = product
        .update_url
        .as_deref()
        .expect("fixture must declare an update_url");
    assert!(
        update_url.starts_with("https://"),
        "fixture update_url must use https://: {update_url:?}"
    );

    // [release.windows.msix] with a test identity, CN= test publisher, display name,
    // and a non-zero major version with zero revision so both store and sideload accept it.
    let msix = product
        .windows
        .msix
        .as_ref()
        .expect("fixture must declare [release.windows.msix]");
    assert!(!msix.identity_name.trim().is_empty());
    assert!(
        msix.publisher
            .split(", ")
            .any(|part| part.starts_with("CN=")),
        "fixture [release.windows.msix].publisher must include a CN= field: {:?}",
        msix.publisher
    );
    let publisher_lower = msix.publisher.to_ascii_lowercase();
    assert!(
        ["test", "example", "fixture", "sample", "dev", "local"]
            .iter()
            .any(|marker| publisher_lower.contains(marker)),
        "fixture [release.windows.msix].publisher must clearly be a test value: {:?}",
        msix.publisher
    );
    assert!(!msix.publisher_display_name.trim().is_empty());

    let msix_version = msix
        .version
        .as_deref()
        .expect("fixture must set [release.windows.msix].version so both profiles accept it");
    let (major, _minor, _build, revision) = parse_version_quad(msix_version)
        .unwrap_or_else(|| panic!("invalid MSIX version quad: {msix_version:?}"));
    assert!(
        major > 0,
        "fixture [release.windows.msix].version must have a non-zero major: {msix_version:?}"
    );
    assert_eq!(
        revision, 0,
        "fixture [release.windows.msix].version must have a zero revision for Store: {msix_version:?}"
    );
}

#[test]
fn fixture_manifest_generates_validates_and_carries_protocol_and_file_type() {
    let (_fixture, product) = read_fixture();
    let msix = product
        .windows
        .msix
        .as_ref()
        .expect("fixture must declare [release.windows.msix]");
    let expected_version = msix
        .version
        .as_deref()
        .expect("fixture must declare [release.windows.msix].version");
    let file_type = &product.file_types[0];

    let schema = schema_dir().join("AppxManifestSchema.xsd");
    assert!(
        schema.is_file(),
        "pinned MSIX schema must exist at {}",
        schema.display()
    );
    let xmllint = find_xmllint();
    if xmllint.is_none() {
        eprintln!(
            "skipping MSIX schema validation for windows_msix_fixture: xmllint is not installed on this host"
        );
    }

    let temp = tempdir();

    for (label, profile) in [
        ("store", MsixProfile::Store),
        ("sideload", MsixProfile::Sideload),
    ] {
        let xml = msix_manifest(&product, profile)
            .unwrap_or_else(|err| panic!("{label}: msix_manifest failed: {err}"));
        assert!(
            xml.trim_start()
                .to_ascii_lowercase()
                .starts_with("<?xml version=\"1.0\" encoding=\"utf-8\"?>"),
            "{label}: manifest must start with UTF-8 XML declaration: {xml}"
        );
        assert_well_formed_xml(&xml);

        if let Some(xmllint) = &xmllint {
            let xml_path = temp.path().join(format!("fixture-{label}.xml"));
            std::fs::write(&xml_path, &xml).unwrap();
            let out = validate_with_xmllint(xmllint, &xml_path);
            assert!(
                out.status.success(),
                "{label}: xmllint rejected fixture manifest:\n{}\n--- manifest ---\n{xml}",
                String::from_utf8_lossy(&out.stderr)
            );
        }

        let doc = roxmltree::Document::parse(&xml).expect("manifest must be well-formed XML");
        let root = doc.root_element();
        assert_eq!(root.tag_name().namespace(), Some(NS_FOUNDATION));
        assert_eq!(root.tag_name().name(), "Package");

        let identity = child_ns(root, NS_FOUNDATION, "Identity").expect("Identity element");
        assert_eq!(
            identity.attribute("Name"),
            Some(msix.identity_name.as_str())
        );
        assert_eq!(
            identity.attribute("Publisher"),
            Some(msix.publisher.as_str())
        );
        assert_eq!(identity.attribute("Version"), Some(expected_version));
        assert_eq!(identity.attribute("ProcessorArchitecture"), Some("x64"));

        let properties = child_ns(root, NS_FOUNDATION, "Properties").expect("Properties element");
        assert_eq!(
            child_ns(properties, NS_FOUNDATION, "DisplayName").and_then(|n| n.text()),
            Some(product.name.as_str())
        );
        assert_eq!(
            child_ns(properties, NS_FOUNDATION, "PublisherDisplayName").and_then(|n| n.text()),
            Some(msix.publisher_display_name.as_str())
        );

        let apps = child_ns(root, NS_FOUNDATION, "Applications").expect("Applications element");
        let app = child_ns(apps, NS_FOUNDATION, "Application").expect("Application element");
        assert_eq!(
            app.attribute("Executable"),
            Some(format!("{}.exe", product.name).as_str())
        );
        assert_eq!(
            app.attribute("EntryPoint"),
            Some("Windows.FullTrustApplication")
        );
        assert_eq!(
            app.attribute((NS_UAP10, "RuntimeBehavior")),
            Some("packagedClassicApp")
        );
        assert_eq!(app.attribute((NS_UAP10, "TrustLevel")), Some("mediumIL"));

        let extensions = child_ns(app, NS_FOUNDATION, "Extensions").expect("Extensions element");

        // Protocol extension carries the fixture's URL scheme and passes "%1".
        let proto_exts: Vec<_> = extensions
            .children()
            .filter(|n| {
                n.is_element()
                    && matches!(n.tag_name().namespace(), Some(NS_UAP) | Some(NS_UAP3))
                    && n.tag_name().name() == "Extension"
                    && n.attribute("Category") == Some("windows.protocol")
            })
            .collect();
        assert_eq!(
            proto_exts.len(),
            1,
            "{label}: expected exactly one windows.protocol extension"
        );
        let proto = child_any_ns(proto_exts[0], &[NS_UAP, NS_UAP3], "Protocol")
            .expect("Protocol child inside windows.protocol extension");
        assert_eq!(proto.attribute("Name"), Some(product.url_scheme.as_str()));
        assert_eq!(
            extension_parameters(proto_exts[0], proto),
            Some("\"%1\""),
            "{label}: protocol extension must pass \"%1\""
        );

        // File type association carries the fixture's [[file_types]] entry and passes "%1".
        let fta_exts: Vec<_> = extensions
            .children()
            .filter(|n| {
                n.is_element()
                    && matches!(n.tag_name().namespace(), Some(NS_UAP) | Some(NS_UAP3))
                    && n.tag_name().name() == "Extension"
                    && n.attribute("Category") == Some("windows.fileTypeAssociation")
            })
            .collect();
        assert_eq!(
            fta_exts.len(),
            1,
            "{label}: expected exactly one windows.fileTypeAssociation extension"
        );
        let fta = child_any_ns(fta_exts[0], &[NS_UAP, NS_UAP3], "FileTypeAssociation")
            .expect("FileTypeAssociation child inside windows.fileTypeAssociation extension");
        assert_eq!(
            extension_parameters(fta_exts[0], fta),
            Some("\"%1\""),
            "{label}: fileTypeAssociation must pass \"%1\""
        );
        assert_eq!(
            child_ns(fta, NS_UAP, "DisplayName").and_then(|n| n.text()),
            Some(file_type.name.as_str())
        );
        let supported = child_ns(fta, NS_UAP, "SupportedFileTypes")
            .expect("uap:SupportedFileTypes inside FileTypeAssociation");
        let manifest_exts: Vec<&str> = supported
            .children()
            .filter(|n| {
                n.is_element()
                    && matches!(n.tag_name().namespace(), Some(NS_UAP) | Some(NS_UAP10))
                    && n.tag_name().name() == "FileType"
            })
            .map(|n| n.text().unwrap_or_default())
            .collect();
        let expected_exts: Vec<String> = file_type
            .extensions
            .iter()
            .map(|ext| format!(".{ext}"))
            .collect();
        assert_eq!(
            manifest_exts,
            expected_exts.iter().map(String::as_str).collect::<Vec<_>>(),
            "{label}: fileTypeAssociation extensions must match fixture"
        );

        let caps = child_ns(root, NS_FOUNDATION, "Capabilities").expect("Capabilities element");
        assert!(
            caps.children().any(|n| {
                n.is_element()
                    && n.tag_name().namespace() == Some(NS_RESCAP)
                    && n.tag_name().name() == "Capability"
                    && n.attribute("Name") == Some("runFullTrust")
            }),
            "{label}: Capabilities must include rescap:runFullTrust"
        );
    }
}

#[test]
fn preview_msix_writes_fixture_manifest_and_three_logos_without_building() {
    let (fixture, product) = read_fixture();

    for (system, profile) in [
        ("macos", MsixProfile::Store),
        ("linux", MsixProfile::Sideload),
        ("windows", MsixProfile::Store),
    ] {
        let temp = tempdir();
        let out = temp.path().join("out");
        let mut runner = FakeRunner::new(temp.path());

        let preview: MsixPreview = preview_msix(
            &WindowsArgs {
                config: Some(fixture.clone()),
                out: Some(out.clone()),
                format: WindowsFormat::Msix,
                msix_profile: Some(profile),
                manifest_only: true,
                arch: Some("x64".into()),
                ..WindowsArgs::default()
            },
            &WindowsHost {
                system: system.into(),
                ..WindowsHost::default()
            },
            &Interrupt::default(),
            &mut runner,
        )
        .unwrap_or_else(|err| panic!("preview_msix should succeed on {system}/{profile:?}: {err}"));

        assert_eq!(preview.manifest, out.join("AppxManifest.xml"));
        assert_eq!(preview.assets, out.join("Assets"));
        assert!(preview.manifest.is_file());
        assert!(preview.assets.is_dir());

        assert!(
            !runner.commands.iter().any(|cmd| {
                cmd.program.eq_ignore_ascii_case("cargo")
                    && cmd.args.first().map(String::as_str) == Some("build")
            }),
            "{system}/{profile:?}: preview_msix must not run cargo build: {:?}",
            runner.commands
        );
        assert!(
            !runner.commands.iter().any(|cmd| {
                matches!(
                    cmd.program.to_ascii_lowercase().as_str(),
                    "iscc" | "tar" | "certutil" | "signtool" | "makeappx"
                )
            }),
            "{system}/{profile:?}: preview_msix must not invoke packaging tools: {:?}",
            runner.commands
        );

        let xml = std::fs::read_to_string(&preview.manifest)
            .expect("AppxManifest.xml must be readable UTF-8");
        assert_eq!(xml, msix_manifest(&product, profile).unwrap());

        let doc = roxmltree::Document::parse(&xml).expect("manifest must be well-formed XML");
        let root = doc.root_element();
        let props = child_ns(root, NS_FOUNDATION, "Properties").unwrap();
        let logo_50 = child_ns(props, NS_FOUNDATION, "Logo")
            .and_then(|n| n.text())
            .expect("Properties/Logo");
        let app = child_ns(
            child_ns(root, NS_FOUNDATION, "Applications").unwrap(),
            NS_FOUNDATION,
            "Application",
        )
        .unwrap();
        let visual = child_ns(app, NS_UAP, "VisualElements").unwrap();
        let logo_150 = visual
            .attribute("Square150x150Logo")
            .expect("Square150x150Logo");
        let logo_44 = visual
            .attribute("Square44x44Logo")
            .expect("Square44x44Logo");

        let distinct: BTreeSet<&str> = [logo_50, logo_150, logo_44].into_iter().collect();
        assert_eq!(
            distinct.len(),
            3,
            "50, 150, and 44 pixel logos must use distinct paths: {distinct:?}"
        );

        for (rel, expected_size) in [
            (logo_50, (50, 50)),
            (logo_150, (150, 150)),
            (logo_44, (44, 44)),
        ] {
            let path = resolve_manifest_asset(&out, rel);
            assert!(
                path.starts_with(&preview.assets),
                "logo {} must live inside {}",
                path.display(),
                preview.assets.display()
            );
            assert_png_dimensions(&path, expected_size);
        }

        let asset_count = std::fs::read_dir(&preview.assets).unwrap().count();
        assert_eq!(
            asset_count, 3,
            "Assets directory should contain only the three generated logos"
        );

        for entry in std::fs::read_dir(&out).unwrap() {
            let name = entry.unwrap().file_name().to_string_lossy().into_owned();
            assert!(
                !name.starts_with(".bundle-"),
                "staging directory left behind in --out: {name}"
            );
        }
    }
}

#[test]
fn directives_with_packaging_empties_fixture_update_url_for_msix_only() {
    let (fixture, product) = read_fixture();
    let expected_url = product
        .update_url
        .as_deref()
        .expect("fixture must declare an update_url");

    let msix_out = tempdir();
    let msix_lines = yard_build_config::build_script::directives_with_packaging(
        &fixture,
        "windows",
        msix_out.path(),
        Some("msix"),
    )
    .expect("directives_with_packaging(Some(\"msix\")) must succeed for fixture");

    assert_eq!(
        rustc_env(&msix_lines, "PRODUCT_UPDATE_URL"),
        Some(""),
        "MSIX packaging must emit an empty PRODUCT_UPDATE_URL: {msix_lines:?}"
    );
    assert_eq!(
        rustc_env(&msix_lines, "PRODUCT_PACKAGING"),
        Some("msix"),
        "MSIX packaging must emit PRODUCT_PACKAGING=msix: {msix_lines:?}"
    );
    assert!(
        msix_lines.iter().all(|line| !line.contains(expected_url)),
        "fixture update_url must not appear in MSIX build directives: {msix_lines:?}"
    );
    assert_eq!(
        rustc_env(&msix_lines, "PRODUCT_NAME"),
        Some(product.name.as_str())
    );
    assert_eq!(
        rustc_env(&msix_lines, "PRODUCT_VERSION"),
        Some(product.version.as_str())
    );
    assert_eq!(
        rustc_env(&msix_lines, "PRODUCT_IDENTIFIER"),
        Some(product.identifier.as_str())
    );
    assert_eq!(
        rustc_env(&msix_lines, "PRODUCT_URL_SCHEME"),
        Some(product.url_scheme.as_str())
    );

    let plain_out = tempdir();
    let plain_lines = yard_build_config::build_script::directives_with_packaging(
        &fixture,
        "windows",
        plain_out.path(),
        None,
    )
    .expect("directives_with_packaging(None) must succeed for fixture");

    assert_eq!(
        rustc_env(&plain_lines, "PRODUCT_UPDATE_URL"),
        Some(expected_url),
        "unpackaged build must emit the fixture's PRODUCT_UPDATE_URL: {plain_lines:?}"
    );
    assert_eq!(
        rustc_env(&plain_lines, "PRODUCT_PACKAGING"),
        Some(""),
        "unpackaged build must emit empty PRODUCT_PACKAGING: {plain_lines:?}"
    );
}
